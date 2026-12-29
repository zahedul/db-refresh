use dioxus::prelude::*;

use crate::aws::s3::{SearchRequest, search_dump_files};
use crate::database::credentials::unlock_password;
use crate::database::target::{DatabaseTarget, DumpSource};
use crate::error::AppError;
use crate::format::{format_backup_time, format_size, read_current_epoch_secs};
use crate::ui::app_context::{AppContext, use_app_context};
use crate::ui::backups::store_outcome;
use crate::ui::modal::{Field, Modal};
use crate::ui::notices::S3ErrorNotice;
use crate::ui::plain_text_input::PlainTextInput;
use crate::ui::restore::dump_plan::{DumpChoice, DumpPlan, S3Dump};
use crate::ui::restore::restore_runner::{RestorePlan, start_restore};
use crate::ui::state::is_file_listed;

type NewestDump = Result<Option<S3Dump>, AppError>;

/// Shows exactly what will be replaced by what, and starts the restore once confirmed.
#[component]
pub fn RestoreDialog(dump: DumpChoice, target: DatabaseTarget, can_choose_target: bool) -> Element {
    let app = use_app_context();
    let mut target = use_signal(|| target);
    let mut typed_password = use_signal(String::new);
    let mut typed_name = use_signal(String::new);
    let mut error = use_signal(|| None::<String>);
    let mut is_unlocking = use_signal(|| false);

    // Always a fresh search: the list on the page may be older than the newest dump.
    let should_find_newest = dump == DumpChoice::Newest;
    let mut newest_dump = use_resource(move || {
        let source = target.peek().dump_source.clone();
        async move {
            if !should_find_newest {
                return Ok(None);
            }
            find_newest_dump(app, source).await
        }
    });

    let plan = {
        let settings = app.settings.read();
        match (&dump, &*newest_dump.read()) {
            (DumpChoice::Local(dump), _) => Some(DumpPlan::for_local(dump)),
            (DumpChoice::S3(dump), _) | (DumpChoice::Newest, Some(Ok(Some(dump)))) => {
                Some(DumpPlan::for_s3(&settings, dump, &target.read().dump_group))
            }
            (DumpChoice::Newest, _) => None,
        }
    };
    let blocker = find_blocker(
        app.tools.read().describe_missing(),
        app.restoring_target_id.read().is_some(),
        plan.as_ref()
            .is_some_and(|plan| is_file_listed(&app.files_in_use.read(), &plan.path)),
    );
    let is_confirmed = target.read().is_replacement_confirmed(&typed_name.read());

    let confirm = {
        let plan = plan.clone();
        move |_| {
            let Some(dump) = plan.clone() else {
                return;
            };
            let target = target();
            // Enter submits the form too, so a disabled button alone is not enough.
            if is_unlocking() || !target.is_replacement_confirmed(&typed_name()) {
                return;
            }
            is_unlocking.set(true);
            error.set(None);
            spawn(async move {
                let unlocked = unlock_password(&target, &typed_password()).await;
                is_unlocking.set(false);
                let password = match unlocked {
                    Ok(password) => password,
                    Err(password_error) => {
                        error.set(Some(password_error.to_string()));
                        return;
                    }
                };
                let restore_plan = RestorePlan {
                    target,
                    dump,
                    password,
                };
                if start_restore(app, restore_plan) {
                    app.close_dialog();
                    return;
                }
                error.set(Some(
                    "The restore could not start because something else is running. Try again when it is done."
                        .to_string(),
                ));
            });
        }
    };

    let shown_target = target();
    let is_remote = shown_target.is_remote();

    rsx! {
        Modal {
            title: format!("Replace the data in {}?", shown_target.database),
            is_remote,
            should_focus_on_mount: !is_remote || plan.is_none(),
            on_close: move |_| app.close_dialog(),
            on_submit: confirm,
            footer: rsx! {
                button { r#type: "button", class: "button", onclick: move |_| app.close_dialog(), "Cancel" }
                button {
                    r#type: "submit",
                    class: "button danger",
                    disabled: plan.is_none() || blocker.is_some() || !is_confirmed || is_unlocking(),
                    if is_unlocking() { "Unlocking password…" } else { "Replace data" }
                }
            },

            if can_choose_target {
                TargetSelect {
                    selected_id: shown_target.id.clone(),
                    is_disabled: is_unlocking(),
                    on_pick: move |chosen| {
                        target.set(chosen);
                        // Typed for the database that was selected before.
                        typed_password.set(String::new());
                        typed_name.set(String::new());
                        error.set(None);
                    },
                }
            }
            if should_find_newest {
                NewestDumpStatus {
                    newest_dump: newest_dump.read().clone(),
                    location: shown_target.dump_source.s3_location(),
                    on_retry: move |_| newest_dump.restart(),
                }
            }
            if let Some(plan) = &plan {
                PlanSummary { plan: plan.clone(), address: shown_target.connection_label() }
                p { class: "message warning", "{shown_target.restore_mode.describe_data_loss(&shown_target.database)}" }
                if is_remote {
                    label { class: "field",
                        span {
                            "This database is on {shown_target.host}, not on this Mac. Type "
                            strong { class: "mono", "{shown_target.database}" }
                            " to confirm."
                        }
                        PlainTextInput {
                            value: typed_name,
                            placeholder: "",
                            should_focus_on_mount: true,
                            is_monospace: true,
                        }
                    }
                }
                if !shown_target.is_password_saved {
                    Field { label: "Password",
                        input {
                            r#type: "password",
                            autocomplete: "off",
                            placeholder: "Leave empty to use ~/.pgpass",
                            value: "{typed_password}",
                            oninput: move |event| typed_password.set(event.value()),
                        }
                    }
                }
            }
            if let Some(message) = error().or(blocker.clone()) {
                p { class: "message failed", role: "alert", "{message}" }
            }
        }
    }
}

/// Searches the source again, and shows the result on the database's page as well.
async fn find_newest_dump(app: AppContext, source: DumpSource) -> NewestDump {
    let outcome = search_dump_files(SearchRequest::from(&source)).await;
    let newest = outcome.clone().and_then(|result| {
        let newest = result.newest_dump()?.cloned();
        Ok(newest.map(|file| S3Dump {
            profile: result.request.profile.clone(),
            bucket: result.request.bucket.clone(),
            file,
        }))
    });
    let mut backups = app.backups;
    store_outcome(&mut backups.write(), source, outcome);
    newest
}

fn find_blocker(
    missing_tools: Option<String>,
    is_restoring: bool,
    is_dump_in_use: bool,
) -> Option<String> {
    if let Some(missing) = missing_tools {
        return Some(format!("{missing} Install them before restoring."));
    }
    if is_restoring {
        return Some("Another restore is running. Wait for it to finish or cancel it.".to_string());
    }
    if is_dump_in_use {
        return Some("This dump is still downloading. Restore it when that is done.".to_string());
    }
    None
}

#[component]
fn NewestDumpStatus(
    newest_dump: Option<NewestDump>,
    location: String,
    on_retry: EventHandler<()>,
) -> Element {
    match newest_dump {
        None => rsx! {
            p { class: "secondary-text", role: "status", "Looking for the newest backup in {location}" }
        },
        Some(Err(error)) => rsx! {
            S3ErrorNotice { error, on_retry }
        },
        Some(Ok(None)) => rsx! {
            p { class: "message warning",
                "No dumps found in {location}. Check the backup source under Edit."
            }
        },
        Some(Ok(Some(_))) => rsx! {},
    }
}

#[component]
fn PlanSummary(plan: DumpPlan, address: String) -> Element {
    let place = if plan.download.is_some() {
        "downloaded first"
    } else {
        "already on this Mac"
    };
    let backed_up = plan
        .backed_up_epoch_secs
        .map(|time| format_backup_time(time, read_current_epoch_secs()));

    rsx! {
        dl { class: "plan-summary",
            dt { "Dump" }
            dd { class: "mono", "{plan.file_name}" }
            if let Some(backed_up) = backed_up {
                dt { "Date" }
                dd { "{backed_up} UTC" }
            }
            dt { "Size" }
            dd { "{format_size(plan.size_bytes)}, {place}" }
            dt { "Into" }
            dd { class: "mono", "{address}" }
        }
    }
}

#[component]
fn TargetSelect(
    selected_id: String,
    is_disabled: bool,
    on_pick: EventHandler<DatabaseTarget>,
) -> Element {
    let targets = use_app_context().settings.read().database_targets.clone();

    rsx! {
        Field { label: "Database",
            select {
                disabled: is_disabled,
                onchange: {
                    let targets = targets.clone();
                    move |event: FormEvent| {
                        let chosen_id = event.value();
                        if let Some(chosen) = targets.iter().find(|target| target.id == chosen_id) {
                            on_pick.call(chosen.clone());
                        }
                    }
                },
                for target in &targets {
                    option { key: "{target.id}", value: "{target.id}", selected: target.id == selected_id,
                        "{describe_target(target)}"
                    }
                }
            }
        }
    }
}

fn describe_target(target: &DatabaseTarget) -> String {
    let place = if target.is_remote() { ", remote" } else { "" };
    format!("{} ({}){place}", target.name, target.database)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_tools_and_running_work_block_a_restore() {
        assert_eq!(find_blocker(None, false, false), None);
        let missing = Some("psql is not installed.".to_string());
        assert!(
            find_blocker(missing, false, false)
                .unwrap()
                .contains("psql")
        );
        assert!(find_blocker(None, true, false).unwrap().contains("restore"));
        assert!(
            find_blocker(None, false, true)
                .unwrap()
                .contains("downloading")
        );
    }

    #[test]
    fn remote_databases_are_marked_in_the_list() {
        let mut target = DatabaseTarget {
            name: "Staging".to_string(),
            database: "app_db".to_string(),
            ..DatabaseTarget::default()
        };
        assert_eq!(describe_target(&target), "Staging (app_db)");
        target.host = "203.0.113.7".to_string();
        assert_eq!(describe_target(&target), "Staging (app_db), remote");
    }
}
