use std::path::{Path, PathBuf};

use dioxus::prelude::*;

use crate::aws::s3::DumpFile;
use crate::database::log_line::RestoreLog;
use crate::database::target::DatabaseTarget;
use crate::database::tools::PostgresTools;
use crate::settings::Settings;
use crate::ui::backups::BackupsBySource;
use crate::ui::browse_page::BrowseState;
use crate::ui::downloads::DownloadJobs;
use crate::ui::restore::dump_plan::DumpChoice;
use crate::ui::state::{RestoreState, find_files_in_use, is_file_listed};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppView {
    Database,
    Browse,
    Settings,
    Help,
}

/// The dialog on top of the page. Only one can be open.
#[derive(Clone, Debug, PartialEq)]
pub enum AppDialog {
    Restore {
        dump: DumpChoice,
        target: DatabaseTarget,
        /// On when the dump was picked first, so the database is still open.
        can_choose_target: bool,
    },
    Download {
        dump: DumpFile,
        profile: String,
        bucket: String,
    },
    TargetForm {
        draft: DatabaseTarget,
        is_new: bool,
    },
}

/// App-wide state, provided once by `App` and read anywhere with `use_app_context()`.
/// Every field is a `Signal`, so the whole struct is a cheap `Copy` handle.
#[derive(Clone, Copy)]
pub struct AppContext {
    pub view: Signal<AppView>,
    pub dialog: Signal<Option<AppDialog>>,
    /// Remembered between launches; saved automatically whenever it changes.
    pub settings: Signal<Settings>,
    pub selected_target_id: Signal<Option<String>>,
    pub backups: Signal<BackupsBySource>,
    pub browse: BrowseState,
    pub downloads: DownloadJobs,
    pub restore: Signal<RestoreState>,
    pub restore_log: Signal<RestoreLog>,
    pub is_log_open: Signal<bool>,
    pub tools: Signal<PostgresTools>,
    // Memos change only when their value does. Reading `restore` or `downloads` directly
    // would redraw a page several times a second while something is downloading.
    pub is_restore_possible: Memo<bool>,
    pub restoring_target_id: Memo<Option<String>>,
    pub files_in_use: Memo<Vec<PathBuf>>,
}

impl AppContext {
    pub fn open_target(mut self, target_id: String) {
        self.selected_target_id.set(Some(target_id));
        self.view.set(AppView::Database);
    }

    pub fn open_dialog(mut self, dialog: AppDialog) {
        self.dialog.set(Some(dialog));
    }

    pub fn close_dialog(mut self) {
        self.dialog.set(None);
    }

    /// The database on the Database page, if any is saved.
    pub fn shown_target(self) -> Option<DatabaseTarget> {
        let settings = self.settings.read();
        let selected_id = self.selected_target_id.read();
        choose_shown_target(&settings.database_targets, selected_id.as_deref()).cloned()
    }

    pub fn is_file_in_use(self, path: &Path) -> bool {
        let files = find_files_in_use(&self.downloads.peek(), &self.restore.peek());
        is_file_listed(&files, path)
    }

    /// A restore needs both PostgreSQL tools, and only one can run at a time.
    pub fn can_start_restore(self) -> bool {
        self.tools.peek().is_complete() && !self.restore.peek().is_running()
    }
}

/// The selected database, else the first one in sidebar order (local before remote).
pub fn choose_shown_target<'a>(
    targets: &'a [DatabaseTarget],
    selected_id: Option<&str>,
) -> Option<&'a DatabaseTarget> {
    targets
        .iter()
        .find(|target| Some(target.id.as_str()) == selected_id)
        .or_else(|| targets.iter().find(|target| !target.is_remote()))
        .or_else(|| targets.first())
}

pub fn use_app_context() -> AppContext {
    use_context::<AppContext>()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(id: &str, host: &str) -> DatabaseTarget {
        DatabaseTarget {
            id: id.to_string(),
            host: host.to_string(),
            ..DatabaseTarget::default()
        }
    }

    #[test]
    fn a_local_database_is_shown_until_one_is_selected() {
        let targets = [target("stg", "db.example.com"), target("dev", "localhost")];
        let shown_id = |targets, selected| {
            choose_shown_target(targets, selected).map(|target: &DatabaseTarget| target.id.as_str())
        };

        assert_eq!(shown_id(&targets, None), Some("dev"));
        assert_eq!(shown_id(&targets, Some("stg")), Some("stg"));
        assert_eq!(shown_id(&targets, Some("deleted")), Some("dev"));
        assert_eq!(shown_id(&targets[..1], None), Some("stg"));
        assert_eq!(shown_id(&[], None), None);
    }
}
