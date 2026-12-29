//! How each AWS profile signs in, and whether that still works. Keys are never kept.

use std::{env, fs};

use aws_sdk_s3::primitives::{DateTime, DateTimeFormat};
use serde::Deserialize;
use sha1::{Digest, Sha1};

use crate::aws::profiles::{AwsFileKind, has_profile_setting, read_aws_file, read_profile_setting};
use crate::aws::s3::load_profile_config;
use crate::constants::SSO_CACHE_FOLDER;
use crate::error::AppError;
use crate::format::read_current_epoch_secs;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignInKind {
    AccessKey,
    Sso {
        /// The SSO session (or start URL) that names the login's cache file.
        cache_name: String,
    },
    Role,
    Command,
    Unknown,
}

impl SignInKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::AccessKey => "Access key",
            Self::Sso { .. } => "SSO",
            Self::Role => "Role",
            Self::Command => "Command",
            Self::Unknown => "Not set up",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignInStatus {
    Ready,
    SignedIn,
    LoginExpired,
    NotChecked,
}

impl SignInStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "Ready",
            Self::SignedIn => "Signed in",
            Self::LoginExpired => "Login expired",
            Self::NotChecked => "Not checked",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CachedLogin {
    Valid,
    /// Expired, but the AWS SDK can renew it without a new login.
    Renewable,
    Expired,
}

/// Only what is needed to tell whether a login still works; tokens are not kept.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CacheFile {
    expires_at: String,
    #[serde(default)]
    refresh_token: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    registration_expires_at: Option<String>,
}

pub fn read_sign_in(profile: &str) -> SignInKind {
    let read = |kind| read_aws_file(kind).ok().flatten().unwrap_or_default();
    detect_sign_in(
        profile,
        &read(AwsFileKind::Config),
        &read(AwsFileKind::Credentials),
    )
}

/// Checks a profile without ever starting a login.
pub async fn check_sign_in(profile: &str, kind: &SignInKind) -> SignInStatus {
    let cache_name = match kind {
        SignInKind::AccessKey => return SignInStatus::Ready,
        SignInKind::Sso { cache_name } => cache_name,
        SignInKind::Role | SignInKind::Command | SignInKind::Unknown => {
            return SignInStatus::NotChecked;
        }
    };
    match find_cached_login(cache_name) {
        CachedLogin::Valid => SignInStatus::SignedIn,
        CachedLogin::Expired => SignInStatus::LoginExpired,
        // Being offline and being refused look alike here, so a failure proves nothing.
        CachedLogin::Renewable => match load_profile_config(profile).await {
            Ok(_) => SignInStatus::SignedIn,
            Err(_) => SignInStatus::NotChecked,
        },
    }
}

/// What to run when a failed request can be fixed by signing in again.
pub fn suggest_sign_in_command(error: &AppError) -> Option<String> {
    let AppError::CredentialsUnavailable { profile, .. } = error else {
        return None;
    };
    let SignInKind::Sso { cache_name } = read_sign_in(profile) else {
        return None;
    };
    // A login that is still valid points to another cause, such as being offline.
    (find_cached_login(&cache_name) != CachedLogin::Valid).then(|| build_sign_in_command(profile))
}

fn find_cached_login(cache_name: &str) -> CachedLogin {
    let cache_contents = env::home_dir()
        .map(|home| {
            home.join(SSO_CACHE_FOLDER)
                .join(build_cache_file_name(cache_name))
        })
        .and_then(|path| fs::read_to_string(path).ok());
    read_cached_login(cache_contents.as_deref(), read_current_epoch_secs())
}

pub fn build_sign_in_command(profile: &str) -> String {
    let is_plain = profile
        .chars()
        .all(|letter| letter.is_ascii_alphanumeric() || "-_.@".contains(letter));
    if is_plain {
        return format!("aws sso login --profile {profile}");
    }
    format!(
        "aws sso login --profile '{}'",
        profile.replace('\'', r"'\''")
    )
}

fn detect_sign_in(profile: &str, config: &str, credentials: &str) -> SignInKind {
    let setting = |name| read_profile_setting(config, AwsFileKind::Config, profile, name);
    let has_setting = |name| has_profile_setting(config, AwsFileKind::Config, profile, name);
    let has_credential =
        |name| has_profile_setting(credentials, AwsFileKind::Credentials, profile, name);

    if has_setting("role_arn") || has_credential("role_arn") {
        return SignInKind::Role;
    }
    if let Some(cache_name) = setting("sso_session").or_else(|| setting("sso_start_url")) {
        return SignInKind::Sso { cache_name };
    }
    if has_setting("aws_access_key_id") || has_credential("aws_access_key_id") {
        return SignInKind::AccessKey;
    }
    if has_setting("credential_process") || has_credential("credential_process") {
        return SignInKind::Command;
    }
    SignInKind::Unknown
}

fn read_cached_login(cache_contents: Option<&str>, now_epoch_secs: i64) -> CachedLogin {
    let Some(cache) = cache_contents.and_then(|text| serde_json::from_str::<CacheFile>(text).ok())
    else {
        return CachedLogin::Expired;
    };
    let is_in_future = |timestamp: &str| {
        DateTime::from_str(timestamp, DateTimeFormat::DateTime)
            .is_ok_and(|time| time.secs() > now_epoch_secs)
    };
    if is_in_future(&cache.expires_at) {
        return CachedLogin::Valid;
    }
    let can_renew = cache.refresh_token.is_some()
        && cache
            .registration_expires_at
            .as_deref()
            .is_some_and(is_in_future);
    if can_renew {
        return CachedLogin::Renewable;
    }
    CachedLogin::Expired
}

/// The AWS CLI names each cache file after the SHA-1 of the session name or start URL.
fn build_cache_file_name(cache_name: &str) -> String {
    let digest = Sha1::digest(cache_name.as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{hex}.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = "\
[default]
region = eu-west-1
[profile reporting-sso]
sso_session = company
[profile old-sso]
sso_start_url = https://example.awsapps.com/start
[profile admin]
role_arn = arn:aws:iam::000000000000:role/admin
source_profile = default
[profile tool]
credential_process = /usr/local/bin/get-keys
[profile empty]
region = eu-west-1
[sso-session company]
sso_start_url = https://example.awsapps.com/start
";
    const CREDENTIALS: &str = "[default]\naws_access_key_id = AKIDEXAMPLE\n";
    const NOW: i64 = 1_763_611_396; // 2025-11-20T04:03:16Z

    #[test]
    fn sign_in_type_comes_from_the_profile_settings() {
        let sign_in = |profile| detect_sign_in(profile, CONFIG, CREDENTIALS);
        assert_eq!(sign_in("default"), SignInKind::AccessKey);
        assert_eq!(
            sign_in("reporting-sso"),
            SignInKind::Sso {
                cache_name: "company".to_string()
            }
        );
        assert_eq!(
            sign_in("old-sso"),
            SignInKind::Sso {
                cache_name: "https://example.awsapps.com/start".to_string()
            }
        );
        assert_eq!(sign_in("admin"), SignInKind::Role);
        assert_eq!(sign_in("tool"), SignInKind::Command);
        assert_eq!(sign_in("empty"), SignInKind::Unknown);
    }

    #[test]
    fn nothing_kept_about_a_profile_contains_its_key() {
        let kept = format!("{:?}", detect_sign_in("default", CONFIG, CREDENTIALS));
        assert!(!kept.contains("AKID"));
    }

    #[test]
    fn cached_login_is_valid_until_it_expires() {
        let login = |json: &str| read_cached_login(Some(json), NOW);
        assert_eq!(
            login(r#"{"expiresAt":"2025-11-20T05:00:00Z"}"#),
            CachedLogin::Valid
        );
        assert_eq!(
            login(r#"{"expiresAt":"2025-11-20T04:00:00Z"}"#),
            CachedLogin::Expired
        );
        assert_eq!(login("not json"), CachedLogin::Expired);
        assert_eq!(read_cached_login(None, NOW), CachedLogin::Expired);
    }

    #[test]
    fn an_expired_login_may_still_renew_itself() {
        let json = r#"{"expiresAt":"2025-11-20T04:00:00Z","refreshToken":"x","registrationExpiresAt":"2026-01-01T00:00:00Z"}"#;
        assert_eq!(read_cached_login(Some(json), NOW), CachedLogin::Renewable);
        let json = r#"{"expiresAt":"2025-11-20T04:00:00Z","refreshToken":"x","registrationExpiresAt":"2025-01-01T00:00:00Z"}"#;
        assert_eq!(read_cached_login(Some(json), NOW), CachedLogin::Expired);
    }

    #[test]
    fn sso_cache_files_are_named_by_sha1() {
        assert_eq!(
            build_cache_file_name("abc"),
            "a9993e364706816aba3e25717850c26c9cd0d89d.json"
        );
    }

    #[test]
    fn sign_in_command_quotes_unusual_profile_names() {
        assert_eq!(
            build_sign_in_command("reporting-sso"),
            "aws sso login --profile reporting-sso"
        );
        assert_eq!(
            build_sign_in_command("my team's"),
            r"aws sso login --profile 'my team'\''s'"
        );
    }
}
