use std::net::IpAddr;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::constants::{DEFAULT_DATABASE_HOST, DEFAULT_DATABASE_PORT};
use crate::dump_name::extract_dump_group;
use crate::error::AppError;

/// A PostgreSQL database that dumps can be restored into. The password is never
/// stored here; it lives in the macOS Keychain under `id` (see `credentials`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DatabaseTarget {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub database: String,
    /// Dumps named `<dump_group>_…` suggest this target, e.g. `prod`.
    pub dump_group: String,
    pub is_password_saved: bool,
    /// Ask for Touch ID (or the Mac password) before the saved password is used.
    #[serde(rename = "require_touch_id")]
    pub should_require_touch_id: bool,
    /// What happens to existing data before the dump is restored.
    pub restore_mode: RestoreMode,
    /// Where this database's backups are listed from.
    pub dump_source: DumpSource,
    /// Given once and kept, so a database is always recognised by the same colour.
    pub color: Option<TargetColor>,
}

/// Tells local databases apart. Remote ones all share a reserved colour instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TargetColor {
    Purple,
    Teal,
    Yellow,
    Blue,
}

impl TargetColor {
    /// The order in which new databases get their colour.
    pub const ALL: [Self; 4] = [Self::Purple, Self::Teal, Self::Yellow, Self::Blue];

    fn css_class(self) -> &'static str {
        match self {
            Self::Purple => "color-purple",
            Self::Teal => "color-teal",
            Self::Yellow => "color-yellow",
            Self::Blue => "color-blue",
        }
    }
}

/// How a restore treats the data already in the database.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RestoreMode {
    /// pg_restore --clean replaces each object in the dump. Objects that exist only
    /// locally can block it and leave a mix of old and new data.
    ReplaceObjects,
    /// DROP SCHEMA ... CASCADE for the dump's schemas (one transaction), then restore.
    /// The default: an exact copy of those schemas without needing CREATEDB.
    #[default]
    DropSchemas,
    /// Drop and create the whole database, then restore. Needs CREATEDB.
    RecreateDatabase,
}

impl RestoreMode {
    pub const ALL: [Self; 3] = [
        Self::DropSchemas,
        Self::RecreateDatabase,
        Self::ReplaceObjects,
    ];

    /// The `RESTORE_MODE` value understood by `scripts/restore-postgres.sh`.
    pub fn script_value(self) -> &'static str {
        match self {
            Self::ReplaceObjects => "clean",
            Self::DropSchemas => "drop-schemas",
            Self::RecreateDatabase => "recreate",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ReplaceObjects => "Replace objects",
            Self::DropSchemas => "Drop the dump's schemas",
            Self::RecreateDatabase => "Recreate the database",
        }
    }

    /// One line for the database page.
    pub fn summary(self) -> &'static str {
        match self {
            Self::ReplaceObjects => "A restore replaces only what is in the dump.",
            Self::DropSchemas => "A restore drops the dump's schemas first.",
            Self::RecreateDatabase => "A restore recreates the whole database first.",
        }
    }

    /// What a restore destroys, shown before every restore.
    pub fn describe_data_loss(self, database: &str) -> String {
        match self {
            Self::DropSchemas => format!(
                "Every schema in the dump is dropped from {database} first, including tables that \
                 exist only there. In the public schema, tables that aren't in the dump may \
                 stay. This can't be undone."
            ),
            Self::RecreateDatabase => format!(
                "The whole {database} database is dropped and created again, including data that \
                 isn't in the dump. This can't be undone."
            ),
            Self::ReplaceObjects => format!(
                "Everything in {database} that is also in the dump is replaced. This can't be undone."
            ),
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::DropSchemas => "Gives an exact copy of those schemas. Right for most databases.",
            Self::RecreateDatabase => {
                "Drops the whole database first. Your user needs permission to create databases."
            }
            Self::ReplaceObjects => {
                "Keeps anything not in the dump. Can leave a mix of old and new data."
            }
        }
    }
}

/// An S3 location holding a database's dumps.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct DumpSource {
    pub profile: String,
    pub bucket: String,
    pub folder_prefix: String,
    /// Optional: only dumps whose key contains this text (e.g. `prod_`).
    pub name_filter: String,
}

impl DumpSource {
    pub fn is_configured(&self) -> bool {
        !self.profile.trim().is_empty() && !self.bucket.trim().is_empty()
    }

    pub fn s3_location(&self) -> String {
        format!("s3://{}/{}", self.bucket.trim(), self.folder_prefix.trim())
    }
}

impl Default for DatabaseTarget {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            host: DEFAULT_DATABASE_HOST.to_string(),
            port: DEFAULT_DATABASE_PORT,
            user: String::new(),
            database: String::new(),
            dump_group: String::new(),
            is_password_saved: false,
            // Also the value for targets saved before this option existed (serde default).
            should_require_touch_id: true,
            restore_mode: RestoreMode::default(),
            dump_source: DumpSource::default(),
            color: None,
        }
    }
}

impl DatabaseTarget {
    pub fn new_draft() -> Self {
        Self {
            id: generate_target_id(),
            ..Self::default()
        }
    }

    /// `postgres@localhost:5432/app_db`
    pub fn connection_label(&self) -> String {
        format!(
            "{}@{}:{}/{}",
            self.user, self.host, self.port, self.database
        )
    }

    /// True unless the host is clearly this Mac. A tunnel on `localhost` looks local:
    /// the app only knows the host that was entered.
    pub fn is_remote(&self) -> bool {
        !is_this_mac(&self.host)
    }

    pub fn color_class(&self) -> &'static str {
        if self.is_remote() {
            return "color-remote";
        }
        self.color.map_or("color-none", TargetColor::css_class)
    }

    /// Replacing data on another machine needs the database's name typed out.
    pub fn is_replacement_confirmed(&self, typed_name: &str) -> bool {
        !self.is_remote() || typed_name.trim() == self.database
    }

    pub fn trimmed(self) -> Self {
        Self {
            name: self.name.trim().to_string(),
            host: self.host.trim().to_string(),
            user: self.user.trim().to_string(),
            database: self.database.trim().to_string(),
            dump_group: self.dump_group.trim().to_string(),
            ..self
        }
    }

    pub fn validate(&self) -> Result<(), AppError> {
        let required_fields = [
            ("a name", &self.name),
            ("the host", &self.host),
            ("the user", &self.user),
            ("the database name", &self.database),
        ];
        for (description, value) in required_fields {
            if value.is_empty() {
                return Err(AppError::InvalidTarget(format!("Enter {description}.")));
            }
        }
        if self.port == 0 {
            return Err(AppError::InvalidTarget("Enter a valid port.".to_string()));
        }
        Ok(())
    }
}

fn is_this_mac(host: &str) -> bool {
    let host = host.trim().to_lowercase();
    // PostgreSQL treats a host starting with "/" as a Unix socket folder.
    if host.starts_with('/') || host == DEFAULT_DATABASE_HOST || host.ends_with(".localhost") {
        return true;
    }
    host.trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
        .is_ok_and(|address| address.is_loopback())
}

/// Replaces the target with the same id, or adds it at the end.
pub fn upsert_target(targets: &mut Vec<DatabaseTarget>, target: DatabaseTarget) {
    match targets.iter_mut().find(|existing| existing.id == target.id) {
        Some(existing) => *existing = target,
        None => targets.push(target),
    }
}

/// Gives every local database without a colour the least used one, in `TargetColor` order.
pub fn assign_missing_colors(targets: &mut [DatabaseTarget]) {
    for index in 0..targets.len() {
        if targets[index].is_remote() || targets[index].color.is_some() {
            continue;
        }
        let count_uses = |color: &TargetColor| {
            targets
                .iter()
                .filter(|target| !target.is_remote() && target.color == Some(*color))
                .count()
        };
        // `min_by_key` returns the first of several equally used colours.
        targets[index].color = TargetColor::ALL.into_iter().min_by_key(count_uses);
    }
}

/// The target whose dump prefix matches the dump's file name, if any. A local one wins, so
/// a remote database is never the default while there is a local copy.
pub fn suggest_target<'a>(
    targets: &'a [DatabaseTarget],
    dump_file_name: &str,
) -> Option<&'a DatabaseTarget> {
    let group = extract_dump_group(dump_file_name)?;
    targets
        .iter()
        .filter(|target| {
            !target.dump_group.is_empty() && target.dump_group.eq_ignore_ascii_case(group)
        })
        .min_by_key(|target| target.is_remote())
}

fn generate_target_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since_epoch| since_epoch.as_nanos())
        .unwrap_or(0);
    format!("target-{nanos:x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(name: &str, dump_group: &str) -> DatabaseTarget {
        DatabaseTarget {
            id: name.to_string(),
            name: name.to_string(),
            user: "app_user".to_string(),
            database: format!("{name}_db"),
            dump_group: dump_group.to_string(),
            ..DatabaseTarget::default()
        }
    }

    #[test]
    fn suggest_target_matches_dump_prefix_ignoring_case() {
        let targets = vec![target("production", "prod"), target("staging", "STG")];
        let suggested = suggest_target(&targets, "stg_2026-11-20.dump").map(|t| t.name.as_str());
        assert_eq!(suggested, Some("staging"));
        assert_eq!(suggest_target(&targets, "other_2026.dump"), None);
        assert_eq!(suggest_target(&targets, "2026-11-02.dump"), None);
    }

    #[test]
    fn suggest_target_ignores_targets_without_group() {
        let targets = vec![target("anything", "")];
        assert_eq!(suggest_target(&targets, "prod_2026.dump"), None);
    }

    #[test]
    fn validate_names_the_first_missing_field() {
        let mut draft = target("production", "prod");
        assert_eq!(draft.validate(), Ok(()));

        draft.user = String::new();
        assert_eq!(
            draft.validate(),
            Err(AppError::InvalidTarget("Enter the user.".to_string()))
        );
    }

    #[test]
    fn connection_label_shows_where_data_goes() {
        let production = target("production", "prod");
        assert_eq!(
            production.connection_label(),
            "app_user@localhost:5432/production_db"
        );
    }

    #[test]
    fn only_hosts_on_this_mac_are_local() {
        let is_remote = |host: &str| {
            DatabaseTarget {
                host: host.to_string(),
                ..DatabaseTarget::default()
            }
            .is_remote()
        };
        for local_host in [
            "localhost",
            "LOCALHOST",
            "db.localhost",
            "127.0.0.1",
            "127.1.2.3",
            "::1",
            "[::1]",
            "/tmp",
        ] {
            assert!(!is_remote(local_host), "{local_host}");
        }
        for remote_host in [
            "203.0.113.7",
            "db.example.com",
            "localhost.example.com",
            "127.0.0.1.example.com",
            "0.0.0.0",
            "192.168.1.5",
            "localhost,db.example.com",
        ] {
            assert!(is_remote(remote_host), "{remote_host}");
        }
    }

    #[test]
    fn replacing_a_remote_database_needs_its_exact_name() {
        let local = target("production", "prod");
        assert!(local.is_replacement_confirmed(""));

        let remote = DatabaseTarget {
            host: "db.example.com".to_string(),
            ..local
        };
        assert!(!remote.is_replacement_confirmed(""));
        assert!(!remote.is_replacement_confirmed("production"));
        assert!(!remote.is_replacement_confirmed("PRODUCTION_DB"));
        assert!(remote.is_replacement_confirmed(" production_db "));
    }

    #[test]
    fn upsert_replaces_same_id_and_appends_new() {
        let mut targets = vec![target("production", "prod")];

        let mut renamed = target("production", "prod");
        renamed.name = "Production (local)".to_string();
        upsert_target(&mut targets, renamed);
        upsert_target(&mut targets, target("staging", "stg"));

        let names: Vec<&str> = targets.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["Production (local)", "staging"]);
    }

    #[test]
    fn dump_source_needs_profile_and_bucket() {
        let mut source = DumpSource::default();
        assert!(!source.is_configured());

        source.profile = "default".to_string();
        source.bucket = " my-backups ".to_string();
        source.folder_prefix = "prod/".to_string();
        assert!(source.is_configured());
        assert_eq!(source.s3_location(), "s3://my-backups/prod/");
    }

    #[test]
    fn restore_mode_is_saved_by_name() {
        let target = DatabaseTarget {
            restore_mode: RestoreMode::RecreateDatabase,
            ..DatabaseTarget::default()
        };
        let json = serde_json::to_string(&target).unwrap();
        assert!(json.contains(r#""restore_mode":"recreate-database""#));
        assert_eq!(RestoreMode::DropSchemas.script_value(), "drop-schemas");
    }

    #[test]
    fn new_drafts_get_distinct_ids() {
        assert_ne!(DatabaseTarget::new_draft().id, "");
    }

    fn remote_target(id: &str, dump_group: &str) -> DatabaseTarget {
        DatabaseTarget {
            host: "db.example.com".to_string(),
            ..target(id, dump_group)
        }
    }

    #[test]
    fn local_databases_get_the_next_color_and_keep_it() {
        let mut targets = vec![
            target("a", ""),
            remote_target("r", ""),
            target("b", ""),
            target("c", ""),
            target("d", ""),
            target("e", ""),
        ];
        assign_missing_colors(&mut targets);
        let colors: Vec<_> = targets.iter().map(|target| target.color).collect();
        assert_eq!(
            colors,
            vec![
                Some(TargetColor::Purple),
                None,
                Some(TargetColor::Teal),
                Some(TargetColor::Yellow),
                Some(TargetColor::Blue),
                Some(TargetColor::Purple),
            ]
        );

        targets.remove(0);
        let before = targets.clone();
        assign_missing_colors(&mut targets);
        assert_eq!(targets, before);
    }

    #[test]
    fn remote_databases_never_show_a_local_color() {
        let mut remote = remote_target("r", "");
        remote.color = Some(TargetColor::Teal);
        assert_eq!(remote.color_class(), "color-remote");
        assert_eq!(target("a", "").color_class(), "color-none");
    }

    #[test]
    fn targets_saved_before_colors_existed_still_load() {
        let older: DatabaseTarget = serde_json::from_str(r#"{ "id": "x" }"#).unwrap();
        assert_eq!(older.color, None);
    }

    #[test]
    fn a_local_database_is_suggested_before_a_remote_one() {
        let targets = vec![remote_target("live", "prod"), target("copy", "prod")];
        let suggested = suggest_target(&targets, "prod_2026.dump").unwrap();
        assert_eq!(suggested.id, "copy");
        let suggested = suggest_target(&targets[..1], "prod_2026.dump").unwrap();
        assert_eq!(suggested.id, "live");
    }

    #[test]
    fn data_loss_names_the_database_and_fits_the_mode() {
        let loss = |mode: RestoreMode| mode.describe_data_loss("app_db");
        assert!(loss(RestoreMode::DropSchemas).starts_with("Every schema in the dump is dropped"));
        assert!(loss(RestoreMode::RecreateDatabase).contains("dropped and created again"));
        assert!(loss(RestoreMode::ReplaceObjects).contains("also in the dump is replaced"));
        for mode in RestoreMode::ALL {
            assert!(loss(mode).contains("app_db"));
        }
    }

    #[test]
    fn dropping_schemas_does_not_promise_to_clear_the_public_schema() {
        // pg_dump leaves the built-in public schema out of a dump's list of schemas.
        let loss = RestoreMode::DropSchemas.describe_data_loss("app_db");
        assert!(loss.contains("In the public schema"));
        assert!(
            !RestoreMode::RecreateDatabase
                .describe_data_loss("app_db")
                .contains("public")
        );
    }
}
