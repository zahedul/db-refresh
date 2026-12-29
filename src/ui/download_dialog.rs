use dioxus::prelude::*;

use crate::aws::download::DownloadRequest;
use crate::aws::s3::DumpFile;
use crate::database::target::DatabaseTarget;
use crate::dump_name::{add_group_prefix, validate_download_name};
use crate::format::format_size;
use crate::local_files::display_local_path;
use crate::ui::app_context::use_app_context;
use crate::ui::download_folder::choose_download_folder;
use crate::ui::downloads::start_download;
use crate::ui::modal::{Field, Modal};
use crate::ui::plain_text_input::PlainTextInput;
use crate::ui::state::is_file_listed;

/// A one-click file name, e.g. "Staging" (prefix `stg`) -> `stg_2026-11-20T040016.dump`.
#[derive(Clone, Debug, PartialEq)]
struct NameSuggestion {
    label: String,
    file_name: String,
}

/// Asks for the local file name before downloading `file`.
#[component]
pub fn DownloadDialog(file: DumpFile, profile: String, bucket: String) -> Element {
    let app = use_app_context();
    let s3_file_name = file.file_name().to_string();
    let typed_name = use_signal(|| s3_file_name.clone());

    let validated_name = validate_download_name(&typed_name());
    let destination = validated_name
        .as_deref()
        .ok()
        .map(|name| app.settings.read().download_path_for(name));
    let is_in_use = destination
        .as_ref()
        .is_some_and(|path| is_file_listed(&app.files_in_use.read(), path));
    let is_replacing_file = destination.as_ref().is_some_and(|path| path.exists());
    let suggestions = suggest_file_names(&app.settings.read().database_targets, &s3_file_name);
    let folder = display_local_path(&app.settings.read().download_folder());
    let location = format!("s3://{bucket}/{}", file.key);

    let start = move |_| {
        let Ok(file_name) = validate_download_name(&typed_name()) else {
            return;
        };
        let request = DownloadRequest {
            profile: profile.clone(),
            bucket: bucket.clone(),
            key: file.key.clone(),
            destination: app.settings.peek().download_path_for(&file_name),
        };
        if start_download(app, request, file_name) {
            app.close_dialog();
        }
    };

    rsx! {
        Modal {
            title: "Download this dump?",
            should_focus_on_mount: false,
            on_close: move |_| app.close_dialog(),
            on_submit: start,
            footer: rsx! {
                button { r#type: "button", class: "button", onclick: move |_| app.close_dialog(), "Cancel" }
                button {
                    r#type: "submit",
                    class: "button accented",
                    disabled: validated_name.is_err() || is_in_use,
                    "Download"
                }
            },

            dl { class: "plan-summary",
                dt { "Dump" }
                dd { class: "mono", "{location}" }
                dt { "Size" }
                dd { "{format_size(file.size_bytes)}" }
                dt { "Folder" }
                dd {
                    span { class: "mono", "{folder} " }
                    button { r#type: "button", class: "link", onclick: move |_| choose_download_folder(app), "Change…" }
                }
            }
            Field { label: "Save as",
                PlainTextInput { value: typed_name, placeholder: "{s3_file_name}", should_focus_on_mount: true }
            }
            if !suggestions.is_empty() {
                div { class: "field",
                    span { "Or use a database's prefix, so Browse S3 can suggest that database" }
                    div { class: "button-group wrap",
                        NameButton { label: "Original name", file_name: s3_file_name.clone(), typed_name }
                        for suggestion in suggestions {
                            NameButton {
                                key: "{suggestion.file_name}",
                                label: suggestion.label.clone(),
                                file_name: suggestion.file_name.clone(),
                                typed_name,
                            }
                        }
                    }
                }
            }
            match &validated_name {
                Err(message) => rsx! { p { class: "message failed", role: "alert", "{message}" } },
                Ok(_) if is_in_use => rsx! {
                    p { class: "message warning", "This file is being downloaded or restored right now. Use another name." }
                },
                Ok(name) if is_replacing_file => rsx! {
                    p { class: "message warning", "{name} already exists in this folder and will be replaced." }
                },
                Ok(_) => rsx! {},
            }
        }
    }
}

#[component]
fn NameButton(label: String, file_name: String, typed_name: Signal<String>) -> Element {
    rsx! {
        button {
            r#type: "button",
            class: "button",
            "aria-pressed": typed_name.read().trim() == file_name,
            title: "{file_name}",
            onclick: move |_| typed_name.set(file_name.clone()),
            "{label}"
        }
    }
}

/// One suggestion per distinct dump prefix among the saved databases.
fn suggest_file_names(targets: &[DatabaseTarget], s3_file_name: &str) -> Vec<NameSuggestion> {
    let mut suggestions: Vec<NameSuggestion> = Vec::new();
    for target in targets
        .iter()
        .filter(|target| !target.dump_group.is_empty())
    {
        let file_name = add_group_prefix(&target.dump_group, s3_file_name);
        if file_name == s3_file_name || suggestions.iter().any(|s| s.file_name == file_name) {
            continue;
        }
        suggestions.push(NameSuggestion {
            label: format!("{} ({}_)", target.name, target.dump_group),
            file_name,
        });
    }
    suggestions
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(name: &str, dump_group: &str) -> DatabaseTarget {
        DatabaseTarget {
            id: name.to_string(),
            name: name.to_string(),
            dump_group: dump_group.to_string(),
            ..DatabaseTarget::default()
        }
    }

    #[test]
    fn suggestions_come_from_distinct_dump_prefixes() {
        let targets = vec![
            target("Production", "prod"),
            target("Production copy", "prod"),
            target("Staging", "stg"),
            target("No prefix", ""),
        ];

        let suggestions = suggest_file_names(&targets, "2026-11-20.dump");

        let names: Vec<&str> = suggestions.iter().map(|s| s.file_name.as_str()).collect();
        assert_eq!(names, vec!["prod_2026-11-20.dump", "stg_2026-11-20.dump"]);
        assert_eq!(suggestions[0].label, "Production (prod_)");
    }

    #[test]
    fn no_suggestion_when_name_already_has_the_prefix() {
        let suggestions = suggest_file_names(&[target("Production", "prod")], "prod_2026.dump");
        assert!(suggestions.is_empty());
    }
}
