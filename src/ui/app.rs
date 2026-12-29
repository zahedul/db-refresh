use dioxus::prelude::*;

use crate::constants::{APP_TITLE, INSTALL_TOOLS_COMMAND, MAIN_CSS};
use crate::database::log_line::RestoreLog;
use crate::database::target::{DatabaseTarget, assign_missing_colors};
use crate::database::tools::PostgresTools;
use crate::settings::{load_settings, save_settings};
use crate::ui::activity_bar::ActivityBar;
use crate::ui::app_context::{AppContext, AppDialog, AppView, use_app_context};
use crate::ui::backups::BackupsBySource;
use crate::ui::browse_page::{BrowsePage, BrowseState};
use crate::ui::database_page::DatabasePage;
use crate::ui::download_dialog::DownloadDialog;
use crate::ui::help::HelpPage;
use crate::ui::notices::{MissingToolsNotice, SettingsWarning};
use crate::ui::restore::restore_dialog::RestoreDialog;
use crate::ui::settings_page::SettingsPage;
use crate::ui::sidebar::Sidebar;
use crate::ui::state::{RestoreState, find_files_in_use};
use crate::ui::target_form::TargetFormDialog;

/// Root component: shared state, the sidebar, the open page and whatever is on top of it.
#[component]
pub fn App() -> Element {
    let loaded = use_hook(|| {
        let mut loaded = load_settings();
        assign_missing_colors(&mut loaded.settings.database_targets);
        loaded
    });
    let can_autosave = loaded.can_autosave;
    let settings = use_signal(|| loaded.settings);
    let settings_warning = use_signal(|| loaded.warning);
    // Re-runs whenever settings change, from any view, so nothing needs an explicit save.
    use_effect(move || {
        if can_autosave {
            save_settings(&settings.read());
        }
    });

    let downloads = use_signal(Vec::new);
    let restore = use_signal(|| RestoreState::Idle);
    let tools = use_signal(PostgresTools::find);
    let is_restore_possible =
        use_memo(move || tools.read().is_complete() && !restore.read().is_running());
    let restoring_target_id = use_memo(move || {
        restore
            .read()
            .running_job()
            .map(|job| job.target_id.clone())
    });
    let files_in_use = use_memo(move || find_files_in_use(&downloads.read(), &restore.read()));

    let app = use_context_provider(|| AppContext {
        view: Signal::new(AppView::Database),
        dialog: Signal::new(None),
        settings,
        selected_target_id: Signal::new(None),
        backups: Signal::new(BackupsBySource::new()),
        browse: BrowseState::from_settings(&settings.peek()),
        downloads,
        restore,
        restore_log: Signal::new(RestoreLog::default()),
        is_log_open: Signal::new(false),
        tools,
        is_restore_possible,
        restoring_target_id,
        files_in_use,
    });
    let is_dialog_open = app.dialog.read().is_some();

    rsx! {
        document::Title { "{APP_TITLE}" }
        document::Stylesheet { href: MAIN_CSS }
        // `inert` keeps the keyboard inside an open dialog.
        div { class: "app", "inert": if is_dialog_open { "true" },
            Sidebar {}
            div { class: "content",
                main { class: "page",
                    SettingsWarning { warning: settings_warning }
                    CurrentPage {}
                }
                ActivityBar {}
            }
        }
        CurrentDialog {}
    }
}

#[component]
fn CurrentPage() -> Element {
    let app = use_app_context();

    match (app.view)() {
        AppView::Browse => rsx! {
            MissingToolsNotice {}
            BrowsePage {}
        },
        AppView::Settings => rsx! { SettingsPage {} },
        AppView::Help => rsx! { HelpPage {} },
        AppView::Database => match app.shown_target() {
            None => rsx! {
                MissingToolsNotice {}
                WelcomePage {}
            },
            Some(target) => rsx! {
                MissingToolsNotice {}
                // `key` is honoured only in a list, and it is what resets the page.
                for target in [target] {
                    DatabasePage { key: "{target.id}", target }
                }
            },
        },
    }
}

#[component]
fn CurrentDialog() -> Element {
    match (use_app_context().dialog)() {
        None => rsx! {},
        Some(AppDialog::Restore {
            dump,
            target,
            can_choose_target,
        }) => rsx! { RestoreDialog { dump, target, can_choose_target } },
        Some(AppDialog::Download {
            dump,
            profile,
            bucket,
        }) => rsx! { DownloadDialog { file: dump, profile, bucket } },
        Some(AppDialog::TargetForm { draft, is_new }) => {
            rsx! { TargetFormDialog { draft, is_new } }
        }
    }
}

#[component]
fn WelcomePage() -> Element {
    let app = use_app_context();
    let mut view = app.view;

    rsx! {
        section { class: "panel welcome",
            h1 { "Add your first database" }
            p {
                "Tell Decant how to connect to a PostgreSQL database and which S3 folder holds its backups. After that, a fresh copy is one click away."
            }
            div { class: "button-row",
                button {
                    r#type: "button",
                    class: "button main large",
                    onclick: move |_| {
                        app.open_dialog(AppDialog::TargetForm {
                            draft: DatabaseTarget::new_draft(),
                            is_new: true,
                        });
                    },
                    "Add database"
                }
                button {
                    r#type: "button",
                    class: "button outline large",
                    onclick: move |_| view.set(AppView::Browse),
                    "Browse S3"
                }
            }
        }
        section { class: "needs", "aria-labelledby": "needs-title",
            h2 { id: "needs-title", "What you'll need" }
            dl { class: "facts",
                dt { "Database" }
                dd { "Host, database name and user, or a postgres:// connection URL" }
                dt { "Backups" }
                dd { "An AWS profile on this Mac that can read the S3 bucket" }
                dt { "PostgreSQL tools" }
                dd {
                    "pg_restore and psql, installed with "
                    span { class: "mono", "{INSTALL_TOOLS_COMMAND}" }
                }
            }
        }
    }
}
