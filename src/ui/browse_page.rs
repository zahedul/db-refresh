use std::collections::BTreeSet;

use dioxus::core::spawn_forever;
use dioxus::prelude::*;

use crate::aws::profiles::{choose_profile, list_profile_names};
use crate::aws::s3::{DumpFile, SearchRequest, SearchResult, search_dump_files};
use crate::database::target::{DatabaseTarget, suggest_target};
use crate::format::format_count;
use crate::settings::Settings;
use crate::ui::app_context::{AppContext, AppDialog, choose_shown_target, use_app_context};
use crate::ui::database_page::IncompleteSearchNote;
use crate::ui::dump_table::{DumpRow, DumpTable, LoadingRows};
use crate::ui::folder_browser::FolderBrowser;
use crate::ui::modal::Field;
use crate::ui::notices::S3ErrorNotice;
use crate::ui::plain_text_input::PlainTextInput;
use crate::ui::restore::dump_plan::{DumpChoice, S3Dump};
use crate::ui::state::SearchState;

/// What was typed and found, kept while other pages are open.
#[derive(Clone, Copy, PartialEq)]
pub struct BrowseState {
    pub profile: Signal<String>,
    pub bucket: Signal<String>,
    pub folder_prefix: Signal<String>,
    pub name_filter: Signal<String>,
    pub search: Signal<SearchState>,
    pub shown_group: Signal<Option<String>>,
}

impl BrowseState {
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            profile: Signal::new(settings.profile.clone().unwrap_or_default()),
            bucket: Signal::new(settings.bucket.clone()),
            folder_prefix: Signal::new(settings.folder_prefix.clone()),
            name_filter: Signal::new(String::new()),
            search: Signal::new(SearchState::Idle),
            shown_group: Signal::new(None),
        }
    }
}

#[component]
pub fn BrowsePage() -> Element {
    let app = use_app_context();
    let browse = app.browse;
    let is_searching = browse.search.read().is_searching();
    let has_bucket = !browse.bucket.read().trim().is_empty();
    let mut folder_prefix = browse.folder_prefix;

    rsx! {
        header { class: "panel",
            h1 { "Browse S3" }
            div { class: "browse-form", role: "search",
                Field { label: "AWS profile",
                    ProfileSelect { value: browse.profile }
                }
                Field { label: "Bucket",
                    PlainTextInput {
                        value: browse.bucket,
                        placeholder: "my-backups",
                        // A folder of the previous bucket means nothing in this one.
                        on_edit: move |_| folder_prefix.set(String::new()),
                        on_enter: move |_| start_search(app),
                    }
                }
                div { class: "field",
                    span { "Folder" }
                    // `key` is honoured only in a list. Without it the folder list of the
                    // previous bucket would stay.
                    for location in [format!("{}|{}", browse.profile, browse.bucket)] {
                        FolderBrowser {
                            key: "{location}",
                            profile: (browse.profile)(),
                            bucket: (browse.bucket)(),
                            prefix: folder_prefix,
                        }
                    }
                }
                Field { label: "Name contains",
                    PlainTextInput {
                        value: browse.name_filter,
                        placeholder: "Optional",
                        on_enter: move |_| start_search(app),
                    }
                }
                button {
                    r#type: "button",
                    class: "button main",
                    disabled: is_searching || !has_bucket,
                    onclick: move |_| start_search(app),
                    if is_searching { "Searching…" } else { "Search" }
                }
            }
        }
        match browse.search.read().clone() {
            SearchState::Idle => rsx! {
                p { class: "empty", "Choose a bucket and folder, then click Search." }
            },
            SearchState::Searching => rsx! { LoadingRows {} },
            SearchState::Failed(error) => rsx! {
                S3ErrorNotice { error, on_retry: move |_| start_search(app) }
            },
            SearchState::Found(result) => rsx! { BrowseResults { result } },
        }
    }
}

/// Lists the profiles in `~/.aws`, read again each time the control appears.
#[component]
pub fn ProfileSelect(value: Signal<String>) -> Element {
    let names = use_hook(list_profile_names_with_message);
    use_hook(|| {
        let names = names.as_deref().unwrap_or_default();
        let current = value.peek().clone();
        // A saved profile that is gone stays selected, so the error can name it.
        if current.is_empty() {
            value.set(choose_profile(names, None).unwrap_or_default());
        }
    });
    let mut options = match &names {
        Ok(names) => names.clone(),
        Err(message) => return rsx! { span { class: "secondary-text", "{message}" } },
    };
    let selected = value();
    if !selected.is_empty() && !options.contains(&selected) {
        options.insert(0, selected.clone());
    }

    rsx! {
        select { onchange: move |event| value.set(event.value()),
            if options.is_empty() {
                option { value: "", "None in ~/.aws/config" }
            }
            for name in options {
                option { key: "{name}", value: "{name}", selected: name == selected, "{name}" }
            }
        }
    }
}

fn list_profile_names_with_message() -> Result<Vec<String>, String> {
    list_profile_names().map_err(|error| format!("Could not read AWS profiles: {error}"))
}

fn start_search(app: AppContext) {
    let mut browse = app.browse;
    if browse.search.peek().is_searching() {
        return;
    }
    let request = SearchRequest {
        profile: browse.profile.peek().clone(),
        bucket: browse.bucket.peek().trim().to_lowercase(),
        prefix: browse.folder_prefix.peek().clone(),
        name_filter: browse.name_filter.peek().clone(),
    };
    let mut settings = app.settings;
    settings.with_mut(|settings| {
        settings.profile = Some(request.profile.clone()).filter(|profile| !profile.is_empty());
        settings.bucket = request.bucket.clone();
        settings.folder_prefix = request.prefix.clone();
    });
    browse.shown_group.set(None);
    browse.search.set(SearchState::Searching);
    // Tied to the app: opening another page must not leave the search unfinished.
    spawn_forever(async move {
        let outcome = search_dump_files(request).await;
        browse.search.set(SearchState::from(outcome));
    });
}

#[component]
fn BrowseResults(result: SearchResult) -> Element {
    let app = use_app_context();
    let mut shown_group = app.browse.shown_group;
    if result.dump_files.is_empty() {
        return rsx! {
            IncompleteSearchNote { is_shown: result.is_truncated }
            p { class: "empty", "No dumps match this search." }
        };
    }

    let groups: BTreeSet<&str> = result
        .dump_files
        .iter()
        .filter_map(DumpFile::group)
        .collect();
    let active_group = shown_group();
    let rows = build_browse_rows(&app.settings.read(), &result, active_group.as_deref());
    let table_key = format!(
        "{}|{}|{}",
        result.request.s3_location(),
        result.request.name_filter,
        active_group.clone().unwrap_or_default()
    );

    rsx! {
        IncompleteSearchNote { is_shown: result.is_truncated }
        div { class: "toolbar",
            div { class: "button-group wrap", role: "group", "aria-label": "Filter by dump prefix",
                button {
                    r#type: "button",
                    class: "button",
                    "aria-pressed": active_group.is_none(),
                    onclick: move |_| shown_group.set(None),
                    "All"
                }
                for group in groups.into_iter().map(str::to_string) {
                    button {
                        key: "{group}",
                        r#type: "button",
                        class: "button",
                        "aria-pressed": active_group.as_ref() == Some(&group),
                        onclick: {
                            let group = group.clone();
                            move |_| shown_group.set(Some(group.clone()))
                        },
                        "{group}"
                    }
                }
            }
            div { class: "spacer" }
            span { class: "secondary-text",
                "{format_count(rows.len())} in "
                span { class: "mono", "{result.request.s3_location()}" }
            }
        }
        for table_key in [table_key] {
            DumpTable {
                key: "{table_key}",
                rows: rows.clone(),
                restore_label: "Restore into…",
                on_restore: move |dump| open_restore_into(app, dump),
                on_download: move |dump| open_download(app, dump),
            }
        }
    }
}

fn build_browse_rows(
    settings: &Settings,
    result: &SearchResult,
    shown_group: Option<&str>,
) -> Vec<DumpRow> {
    result
        .dump_files
        .iter()
        .filter(|file| shown_group.is_none() || file.group() == shown_group)
        .map(|file| {
            let color_class = suggest_target(&settings.database_targets, file.file_name())
                .map_or("color-none", |target| target.color_class());
            let label = file
                .key
                .strip_prefix(&result.request.prefix)
                .unwrap_or(&file.key)
                .to_string();
            let dump = S3Dump {
                profile: result.request.profile.clone(),
                bucket: result.request.bucket.clone(),
                file: file.clone(),
            };
            DumpRow::for_s3(settings, dump, label, "", color_class)
        })
        .collect()
}

fn open_restore_into(app: AppContext, dump: DumpChoice) {
    let target = {
        let settings = app.settings.peek();
        let file_name = match &dump {
            DumpChoice::S3(dump) => dump.file.file_name(),
            DumpChoice::Local(dump) => dump.file_name.as_str(),
            DumpChoice::Newest => "",
        };
        suggest_target(&settings.database_targets, file_name)
            .or_else(|| choose_shown_target(&settings.database_targets, None))
            .cloned()
    };
    let Some(target) = target else {
        // Nothing to restore into yet, so the first step is adding a database.
        app.open_dialog(AppDialog::TargetForm {
            draft: DatabaseTarget::new_draft(),
            is_new: true,
        });
        return;
    };
    app.open_dialog(AppDialog::Restore {
        dump,
        target,
        can_choose_target: true,
    });
}

fn open_download(app: AppContext, dump: DumpChoice) {
    let DumpChoice::S3(dump) = dump else {
        return;
    };
    app.open_dialog(AppDialog::Download {
        dump: dump.file,
        profile: dump.profile,
        bucket: dump.bucket,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::target::TargetColor;

    #[test]
    fn rows_get_the_colour_of_the_database_with_their_prefix() {
        let settings = Settings {
            database_targets: vec![DatabaseTarget {
                dump_group: "prod".to_string(),
                color: Some(TargetColor::Teal),
                ..DatabaseTarget::default()
            }],
            ..Settings::default()
        };
        let file = |key: &str| DumpFile {
            key: key.to_string(),
            size_bytes: 1,
            last_modified_epoch_secs: None,
        };
        let result = SearchResult {
            request: SearchRequest {
                profile: "default".to_string(),
                bucket: "my-backups".to_string(),
                prefix: "all/".to_string(),
                name_filter: String::new(),
            },
            dump_files: vec![file("all/prod_1.dump"), file("all/old/stg_1.dump")],
            is_truncated: false,
        };

        let rows = build_browse_rows(&settings, &result, None);
        let shown: Vec<_> = rows
            .iter()
            .map(|row| (row.label.as_str(), row.color_class))
            .collect();
        assert_eq!(
            shown,
            vec![
                ("prod_1.dump", "color-teal"),
                ("old/stg_1.dump", "color-none")
            ]
        );
        assert_eq!(build_browse_rows(&settings, &result, Some("stg")).len(), 1);
    }
}
