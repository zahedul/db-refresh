use std::path::Path;

use dioxus::prelude::*;
use futures_util::future::join_all;

use crate::aws::profiles::list_profile_names;
use crate::aws::sign_in::{
    SignInKind, SignInStatus, build_sign_in_command, check_sign_in, read_sign_in,
};
use crate::constants::{INSTALL_TOOLS_COMMAND, PG_RESTORE_TOOL, PSQL_TOOL};
use crate::format::{format_count, format_size};
use crate::local_files::{LocalDump, display_local_path, list_local_dumps};
use crate::ui::app_context::use_app_context;
use crate::ui::download_folder::choose_download_folder;
use crate::ui::notices::{CheckToolsButton, CopyButton};

#[component]
pub fn SettingsPage() -> Element {
    rsx! {
        header { class: "panel compact",
            h1 { "Settings" }
            p {
                "These apply to every database. Connection and backup settings are under Edit on each database's page."
            }
        }
        DownloadFolderSection {}
        ToolsSection {}
        ProfilesSection {}
        section { class: "card", "aria-labelledby": "data-title",
            h2 { id: "data-title", "Where your data is kept" }
            dl { class: "facts",
                dt { "Passwords" }
                dd { "macOS Keychain, encrypted. Never in the settings file." }
                dt { "Everything else" }
                dd { class: "mono", "~/Library/Application Support/decant/settings.json" }
            }
        }
    }
}

#[component]
fn DownloadFolderSection() -> Element {
    let app = use_app_context();
    let (folder, is_custom) = {
        let settings = app.settings.read();
        (
            settings.download_folder(),
            settings.custom_download_folder.is_some(),
        )
    };
    let usage = describe_folder_use(&list_local_dumps(&folder));
    let use_default_folder = move |_| {
        let mut settings = app.settings;
        settings.with_mut(|settings| settings.custom_download_folder = None);
    };

    rsx! {
        section { class: "card", "aria-labelledby": "folder-title",
            div { class: "card-row",
                div { class: "card-text",
                    h2 { id: "folder-title", "Download folder" }
                    div {
                        span { class: "mono", "{display_local_path(&folder)} " }
                        span { class: "secondary-text", "{usage}" }
                    }
                }
                if is_custom {
                    button { r#type: "button", class: "button", onclick: use_default_folder, "Use ~/Downloads" }
                }
                button {
                    r#type: "button",
                    class: "button accented",
                    onclick: move |_| choose_download_folder(app),
                    "Change…"
                }
            }
        }
    }
}

/// `"3 dumps, 3.9 GB"`
fn describe_folder_use(dumps: &[LocalDump]) -> String {
    let total_bytes = dumps.iter().map(|dump| dump.size_bytes).sum();
    let noun = if dumps.len() == 1 { "dump" } else { "dumps" };
    format!(
        "{} {noun}, {}",
        format_count(dumps.len()),
        format_size(total_bytes)
    )
}

#[component]
fn ToolsSection() -> Element {
    let tools = (use_app_context().tools)();
    let folders: Vec<String> = tools
        .folders()
        .into_iter()
        .map(|folder: &Path| display_local_path(folder))
        .collect();

    rsx! {
        section { class: "card", "aria-labelledby": "tools-section-title",
            div { class: "card-row",
                div { class: "card-text",
                    h2 { id: "tools-section-title", "PostgreSQL tools" }
                    if !tools.is_complete() {
                        p { class: "secondary-text", "Not all found on this Mac. Decant needs both to restore a backup." }
                    }
                    for folder in folders {
                        div { key: "{folder}", class: "mono", "{folder}" }
                    }
                }
                ToolStatus { name: PG_RESTORE_TOOL, is_installed: tools.pg_restore.is_some() }
                ToolStatus { name: PSQL_TOOL, is_installed: tools.psql.is_some() }
                CheckToolsButton { is_accented: true }
            }
            if !tools.is_complete() {
                div { class: "card-row",
                    div { class: "command mono", "{INSTALL_TOOLS_COMMAND}" }
                    CopyButton { text: INSTALL_TOOLS_COMMAND, label: "Copy command" }
                }
            }
        }
    }
}

#[component]
fn ToolStatus(name: String, is_installed: bool) -> Element {
    if is_installed {
        return rsx! { span { class: "pill good", "{name} installed" } };
    }
    rsx! { span { class: "pill warning", "{name} missing" } }
}

#[derive(Clone, Debug, PartialEq)]
struct ProfileStatus {
    name: String,
    kind: SignInKind,
    status: SignInStatus,
}

async fn check_profiles() -> Result<Vec<ProfileStatus>, String> {
    let names =
        list_profile_names().map_err(|error| format!("Could not read AWS profiles: {error}"))?;
    let checks = names.into_iter().map(|name| async move {
        let kind = read_sign_in(&name);
        let status = check_sign_in(&name, &kind).await;
        ProfileStatus { name, kind, status }
    });
    Ok(join_all(checks).await)
}

#[component]
fn ProfilesSection() -> Element {
    let mut profiles = use_resource(check_profiles);
    let is_checking = !profiles.finished();

    rsx! {
        section { class: "card", "aria-labelledby": "profiles-title",
            div { class: "card-row",
                div { class: "card-text",
                    h2 { id: "profiles-title", "AWS profiles" }
                    p { class: "secondary-text", "Read from ~/.aws/config. Decant never stores AWS keys." }
                }
                button {
                    r#type: "button",
                    class: "button accented",
                    disabled: is_checking,
                    onclick: move |_| profiles.restart(),
                    if is_checking { "Checking…" } else { "Check again" }
                }
            }
            match &*profiles.read() {
                None => rsx! {},
                Some(Err(message)) => rsx! { p { class: "message failed", "{message}" } },
                Some(Ok(profiles)) if profiles.is_empty() => rsx! {
                    p { class: "secondary-text", "No profiles yet. Run aws configure sso in Terminal to add one." }
                },
                Some(Ok(profiles)) => rsx! { ProfileTable { profiles: profiles.clone() } },
            }
        }
    }
}

#[component]
fn ProfileTable(profiles: Vec<ProfileStatus>) -> Element {
    rsx! {
        div { class: "table-scroll",
            table { class: "table profiles",
                thead {
                    tr {
                        th { scope: "col", "Profile" }
                        th { scope: "col", "Sign-in" }
                        th { scope: "col", "Status" }
                        th { scope: "col", span { class: "visually-hidden", "Actions" } }
                    }
                }
                tbody {
                    for profile in profiles {
                        tr { key: "{profile.name}",
                            th { scope: "row", class: "mono file", "{profile.name}" }
                            td { "{profile.kind.label()}" }
                            td { span { class: "pill {pick_status_tone(profile.status)}", "{profile.status.label()}" } }
                            td {
                                div { class: "row-actions",
                                    if profile.status == SignInStatus::LoginExpired {
                                        CopyButton {
                                            text: build_sign_in_command(&profile.name),
                                            label: "Copy sign-in command",
                                            is_accented: true,
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn pick_status_tone(status: SignInStatus) -> &'static str {
    match status {
        SignInStatus::Ready | SignInStatus::SignedIn => "good",
        SignInStatus::LoginExpired => "warning",
        SignInStatus::NotChecked => "neutral",
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn folder_use_adds_up_the_dumps() {
        let dump = LocalDump {
            path: PathBuf::from("/dumps/prod.dump"),
            file_name: "prod.dump".to_string(),
            size_bytes: 1_300_000_000,
            modified_epoch_secs: None,
        };
        assert_eq!(describe_folder_use(&[]), "0 dumps, 0 B");
        assert_eq!(
            describe_folder_use(std::slice::from_ref(&dump)),
            "1 dump, 1.3 GB"
        );
        assert_eq!(
            describe_folder_use(&[dump.clone(), dump]),
            "2 dumps, 2.6 GB"
        );
    }
}
