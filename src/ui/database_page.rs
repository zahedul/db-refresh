use dioxus::prelude::*;
use rfd::AsyncFileDialog;

use crate::aws::s3::SearchResult;
use crate::constants::{MAX_SCANNED_OBJECTS, PICKABLE_DUMP_EXTENSIONS};
use crate::database::target::{DatabaseTarget, DumpSource};
use crate::format::{format_count, format_relative_age, format_size, read_current_epoch_secs};
use crate::local_copies::is_dump_of_target;
use crate::local_files::{LocalDump, display_local_path, list_local_dumps};
use crate::settings::Settings;
use crate::ui::app_context::{AppContext, AppDialog, use_app_context};
use crate::ui::backups::{load_backups, load_missing_backups};
use crate::ui::downloads::start_download;
use crate::ui::dump_table::{DumpRow, DumpTable, LoadingRows};
use crate::ui::notices::S3ErrorNotice;
use crate::ui::restore::dump_plan::{DumpChoice, DumpPlan, S3Dump};
use crate::ui::state::SearchState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackupPlace {
    S3,
    ThisMac,
}

/// Callers must key it by the database's id, so it starts on S3 for each database.
#[component]
pub fn DatabasePage(target: DatabaseTarget) -> Element {
    let app = use_app_context();
    let place = use_signal(|| BackupPlace::S3);

    let source = target.dump_source.clone();
    use_effect(use_reactive((&source,), move |(source,)| {
        if source.is_configured() {
            load_missing_backups(app.backups, source);
        }
    }));
    let search = app
        .backups
        .read()
        .get(&target.dump_source)
        .cloned()
        .unwrap_or(SearchState::Searching);

    rsx! {
        DatabaseHeader { target: target.clone(), search: search.clone() }
        if !target.dump_source.is_configured() && place() == BackupPlace::S3 {
            SourcePrompt { target: target.clone() }
        }
        BackupsToolbar { target: target.clone(), place, is_loading: search.is_searching() }
        match place() {
            BackupPlace::ThisMac => rsx! {
                LocalBackups { target }
            },
            BackupPlace::S3 if target.dump_source.is_configured() => rsx! {
                S3Backups { target, search, place }
            },
            BackupPlace::S3 => rsx! {},
        }
    }
}

#[component]
fn DatabaseHeader(target: DatabaseTarget, search: SearchState) -> Element {
    let app = use_app_context();
    let is_remote = target.is_remote();
    let has_newest = matches!(&search, SearchState::Found(result) if !result.dump_files.is_empty());
    let password_note = if target.is_password_saved {
        "Password saved in Keychain."
    } else {
        "Password from ~/.pgpass, or typed when you restore."
    };

    let refresh = {
        let target = target.clone();
        move |_| open_restore(app, DumpChoice::Newest, &target)
    };
    let edit = {
        let draft = target.clone();
        move |_| {
            app.open_dialog(AppDialog::TargetForm {
                draft: draft.clone(),
                is_new: false,
            })
        }
    };

    rsx! {
        header { class: "panel", class: if is_remote { "remote" },
            div { class: "panel-top",
                div { class: "panel-heading",
                    div { class: "panel-name",
                        h1 { "{target.name}" }
                        if is_remote {
                            span { class: "remote-tag", "Remote" }
                        }
                    }
                    div { class: "mono address", "{target.connection_label()}" }
                    div { "{target.restore_mode.summary()} {password_note}" }
                }
                button { r#type: "button", class: "button outline", onclick: edit, "Edit" }
            }
            if target.dump_source.is_configured() {
                div { class: "panel-bottom",
                    div {
                        div { "Newest backup" }
                        div { class: "newest", "{describe_newest(&search, read_current_epoch_secs())}" }
                    }
                    button {
                        r#type: "button",
                        class: "button main large",
                        disabled: !has_newest || !(app.is_restore_possible)(),
                        onclick: refresh,
                        "Refresh from newest"
                    }
                }
            }
        }
    }
}

fn describe_newest(search: &SearchState, now_epoch_secs: i64) -> String {
    let result = match search {
        SearchState::Idle | SearchState::Searching => return "Looking in S3…".to_string(),
        SearchState::Failed(_) => return "Couldn't check S3".to_string(),
        SearchState::Found(result) => result,
    };
    match result.newest_dump() {
        Err(_) => "Too many files to tell".to_string(),
        Ok(None) => "None found".to_string(),
        Ok(Some(dump)) => {
            let size = format_size(dump.size_bytes);
            match dump.last_modified_epoch_secs {
                Some(backed_up) => {
                    format!("{}, {size}", format_relative_age(backed_up, now_epoch_secs))
                }
                None => size,
            }
        }
    }
}

/// Asks once where the backups are, offering the place last searched in Browse S3.
#[component]
fn SourcePrompt(target: DatabaseTarget) -> Element {
    let app = use_app_context();
    let last_source = find_last_browsed_source(&app.settings.read());

    let use_last_source = {
        let (target_id, last_source) = (target.id.clone(), last_source.clone());
        move |_| {
            let Some(source) = last_source.clone() else {
                return;
            };
            let mut settings = app.settings;
            settings.with_mut(|settings| {
                if let Some(target) = settings
                    .database_targets
                    .iter_mut()
                    .find(|target| target.id == target_id)
                {
                    target.dump_source = source;
                }
            });
        }
    };

    rsx! {
        section { class: "source-prompt",
            h2 { "Where are this database's backups?" }
            p { "Choose the S3 folder once. After that, the newest backup is one click away." }
            div { class: "button-row",
                if let Some(source) = &last_source {
                    button { r#type: "button", class: "button main", onclick: use_last_source,
                        "Use {source.s3_location()}"
                    }
                }
                button {
                    r#type: "button",
                    class: "button",
                    onclick: move |_| {
                        app.open_dialog(AppDialog::TargetForm {
                            draft: target.clone(),
                            is_new: false,
                        })
                    },
                    "Choose a source…"
                }
            }
        }
    }
}

fn find_last_browsed_source(settings: &Settings) -> Option<DumpSource> {
    let source = DumpSource {
        profile: settings.profile.clone().unwrap_or_default(),
        bucket: settings.bucket.clone(),
        folder_prefix: settings.folder_prefix.clone(),
        name_filter: String::new(),
    };
    source.is_configured().then_some(source)
}

#[component]
fn BackupsToolbar(target: DatabaseTarget, place: Signal<BackupPlace>, is_loading: bool) -> Element {
    let app = use_app_context();
    let source = target.dump_source.clone();
    let has_source = source.is_configured();
    let location = match place() {
        BackupPlace::S3 if has_source => source.s3_location(),
        BackupPlace::S3 => String::new(),
        BackupPlace::ThisMac => display_local_path(&app.settings.read().download_folder()),
    };

    rsx! {
        div { class: "toolbar",
            h2 { "Backups" }
            div { class: "button-group", role: "group", "aria-label": "Where backups are",
                for (option , label) in [(BackupPlace::S3, "S3"), (BackupPlace::ThisMac, "On this Mac")] {
                    button {
                        key: "{label}",
                        r#type: "button",
                        class: "button",
                        "aria-pressed": place() == option,
                        onclick: move |_| place.set(option),
                        "{label}"
                    }
                }
            }
            div { class: "spacer" }
            span { class: "mono secondary-text location", "{location}" }
            if place() == BackupPlace::S3 && has_source {
                button {
                    r#type: "button",
                    class: "button",
                    disabled: is_loading,
                    onclick: move |_| load_backups(app.backups, source.clone()),
                    if is_loading { "Loading…" } else { "Reload" }
                }
            }
            if place() == BackupPlace::ThisMac {
                button {
                    r#type: "button",
                    class: "button",
                    disabled: !(app.is_restore_possible)(),
                    onclick: move |_| choose_other_file(app, target.clone()),
                    "Choose another file…"
                }
            }
        }
    }
}

fn choose_other_file(app: AppContext, target: DatabaseTarget) {
    spawn(async move {
        let picked = AsyncFileDialog::new()
            .set_title("Choose a PostgreSQL dump")
            .add_filter("PostgreSQL dump", &PICKABLE_DUMP_EXTENSIONS)
            .set_directory(app.settings.peek().download_folder())
            .pick_file()
            .await;
        if let Some(dump) = picked.and_then(|file| LocalDump::from_path(file.path())) {
            open_restore(app, DumpChoice::Local(dump), &target);
        }
    });
}

fn open_restore(app: AppContext, dump: DumpChoice, target: &DatabaseTarget) {
    app.open_dialog(AppDialog::Restore {
        dump,
        target: target.clone(),
        can_choose_target: false,
    });
}

#[component]
fn S3Backups(target: DatabaseTarget, search: SearchState, place: Signal<BackupPlace>) -> Element {
    let app = use_app_context();
    let result = match search {
        SearchState::Idle | SearchState::Searching => return rsx! { LoadingRows {} },
        SearchState::Failed(error) => {
            let source = target.dump_source.clone();
            let local_count = list_target_dumps(&app.settings.read(), &target).len();
            let noun = if local_count == 1 {
                "backup"
            } else {
                "backups"
            };
            return rsx! {
                S3ErrorNotice { error, on_retry: move |_| load_backups(app.backups, source.clone()) }
                if local_count > 0 {
                    div { class: "button-row",
                        span { "{local_count} {noun} for this database already on this Mac." }
                        button {
                            r#type: "button",
                            class: "button accented",
                            onclick: move |_| place.set(BackupPlace::ThisMac),
                            "Show"
                        }
                    }
                }
            };
        }
        SearchState::Found(result) => result,
    };
    if result.dump_files.is_empty() {
        return rsx! {
            IncompleteSearchNote { is_shown: result.is_truncated }
            p { class: "empty", "No dumps found in this folder. Check the backup source under Edit." }
        };
    }
    let rows = build_s3_rows(&app.settings.read(), &target, &result);

    rsx! {
        IncompleteSearchNote { is_shown: result.is_truncated }
        for location in [format!("{}|{}", result.request.s3_location(), result.request.name_filter)] {
            DumpTable {
                key: "{location}",
                rows: rows.clone(),
                restore_label: "Restore…",
                on_restore: {
                    let target = target.clone();
                    move |dump| open_restore(app, dump, &target)
                },
                on_download: {
                    let dump_group = target.dump_group.clone();
                    move |dump| download_dump(app, dump, &dump_group)
                },
            }
        }
    }
}

fn build_s3_rows(
    settings: &Settings,
    target: &DatabaseTarget,
    result: &SearchResult,
) -> Vec<DumpRow> {
    result
        .dump_files
        .iter()
        .map(|file| {
            let label = match file.extract_relative_folder(&result.request.prefix) {
                Some(folder) => format!("{folder}/{}", file.file_name()),
                None => file.file_name().to_string(),
            };
            let dump = S3Dump {
                profile: result.request.profile.clone(),
                bucket: result.request.bucket.clone(),
                file: file.clone(),
            };
            DumpRow::for_s3(
                settings,
                dump,
                label,
                &target.dump_group,
                target.color_class(),
            )
        })
        .collect()
}

fn download_dump(app: AppContext, dump: DumpChoice, dump_group: &str) {
    let DumpChoice::S3(dump) = dump else {
        return;
    };
    let plan = DumpPlan::for_s3(&app.settings.peek(), &dump, dump_group);
    if let Some(request) = plan.download {
        start_download(app, request, plan.file_name);
    }
}

#[component]
pub fn IncompleteSearchNote(is_shown: bool) -> Element {
    if !is_shown {
        return rsx! {};
    }

    rsx! {
        p { class: "message warning",
            "Only the first {format_count(MAX_SCANNED_OBJECTS)} files were searched, so newer backups may be missing. Choose a narrower folder."
        }
    }
}

fn list_target_dumps(settings: &Settings, target: &DatabaseTarget) -> Vec<LocalDump> {
    list_local_dumps(&settings.download_folder())
        .into_iter()
        .filter(|dump| is_dump_of_target(settings, target, &dump.file_name))
        .collect()
}

#[component]
fn LocalBackups(target: DatabaseTarget) -> Element {
    let app = use_app_context();
    let rows: Vec<DumpRow> = list_target_dumps(&app.settings.read(), &target)
        .into_iter()
        .map(|dump| DumpRow::for_local(dump, target.color_class()))
        .collect();
    if rows.is_empty() {
        return rsx! {
            p { class: "empty",
                "No dumps for this database on this Mac yet. Download one from S3, or choose another file."
            }
        };
    }

    rsx! {
        DumpTable {
            rows,
            restore_label: "Restore…",
            on_restore: move |dump| open_restore(app, dump, &target),
            on_download: move |_| {},
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aws::s3::{DumpFile, SearchRequest};
    use crate::error::AppError;

    fn found(dump_files: Vec<DumpFile>, is_truncated: bool) -> SearchState {
        SearchState::Found(SearchResult {
            request: SearchRequest::from(&DumpSource::default()),
            dump_files,
            is_truncated,
        })
    }

    #[test]
    fn newest_backup_is_described_only_when_it_is_known() {
        let now = 1_763_611_396;
        let dump = DumpFile {
            key: "prod.dump".to_string(),
            size_bytes: 1_300_000_000,
            last_modified_epoch_secs: Some(now - 8 * 3600),
        };
        let describe = |search: SearchState| describe_newest(&search, now);

        assert_eq!(describe(found(vec![dump.clone()], false)), "8h ago, 1.3 GB");
        assert_eq!(describe(found(vec![dump], true)), "Too many files to tell");
        assert_eq!(describe(found(Vec::new(), false)), "None found");
        assert_eq!(
            describe(SearchState::Failed(AppError::MissingBucket)),
            "Couldn't check S3"
        );
    }

    #[test]
    fn last_browsed_place_is_offered_once_there_is_one() {
        assert_eq!(find_last_browsed_source(&Settings::default()), None);
        let settings = Settings {
            profile: Some("default".to_string()),
            bucket: "my-backups".to_string(),
            folder_prefix: "prod/".to_string(),
            ..Settings::default()
        };
        let source = find_last_browsed_source(&settings).unwrap();
        assert_eq!(source.s3_location(), "s3://my-backups/prod/");
    }
}
