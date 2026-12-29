use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use dioxus::core::Task;

use crate::aws::download::{DownloadProgress, DownloadRequest};
use crate::aws::s3::SearchResult;
use crate::database::restore::RestorePhase;
use crate::database::target::RestoreMode;
use crate::error::AppError;

#[derive(Clone, Debug, PartialEq)]
pub enum SearchState {
    Idle,
    Searching,
    Found(SearchResult),
    Failed(AppError),
}

impl SearchState {
    pub fn is_searching(&self) -> bool {
        matches!(self, Self::Searching)
    }
}

impl From<Result<SearchResult, AppError>> for SearchState {
    fn from(outcome: Result<SearchResult, AppError>) -> Self {
        match outcome {
            Ok(result) => Self::Found(result),
            Err(error) => Self::Failed(error),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum DownloadStatus {
    Running {
        progress: DownloadProgress,
        started_at: Instant,
    },
    Completed,
    Cancelled,
    Failed(AppError),
}

/// Identified by `request.destination`: no two running downloads may share a file.
#[derive(Clone, Debug, PartialEq)]
pub struct DownloadJob {
    pub request: DownloadRequest,
    pub file_name: String,
    /// Handle of the background task while it runs; used by Cancel.
    pub task: Option<Task>,
    pub status: DownloadStatus,
}

impl DownloadJob {
    pub fn is_running(&self) -> bool {
        matches!(self.status, DownloadStatus::Running { .. })
    }
}

/// What is being restored where, for status messages.
#[derive(Clone, Debug, PartialEq)]
pub struct RestoreJob {
    pub dump_name: String,
    pub dump_path: PathBuf,
    pub target_id: String,
    pub database: String,
    /// The dump is downloaded first; otherwise the job starts at the restore script.
    pub is_download_included: bool,
    /// How existing data is cleared before restoring.
    pub restore_mode: RestoreMode,
}

impl RestoreJob {
    /// Download, Drop schemas and Recreate database depend on the job; the rest always run.
    pub fn includes_phase(&self, phase: RestorePhase) -> bool {
        match phase {
            RestorePhase::Downloading => self.is_download_included,
            RestorePhase::DroppingSchemas => self.restore_mode == RestoreMode::DropSchemas,
            RestorePhase::RecreatingDatabase => self.restore_mode == RestoreMode::RecreateDatabase,
            RestorePhase::CheckingDump | RestorePhase::Connecting | RestorePhase::RestoringData => {
                true
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum RestoreResult {
    Succeeded,
    /// pg_restore finished but skipped items it could not restore (it still exits with 1).
    CompletedWithErrors {
        ignored_error_count: u32,
    },
    Failed(String),
    Cancelled,
}

impl RestoreResult {
    /// The log explains what went wrong, so it is opened without being asked for.
    pub fn should_open_log(&self) -> bool {
        matches!(self, Self::Failed(_) | Self::CompletedWithErrors { .. })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum RestoreState {
    Idle,
    Running {
        job: RestoreJob,
        started_at: Instant,
        phase: RestorePhase,
        /// Live progress while `phase` is `Downloading`.
        download_progress: Option<DownloadProgress>,
        /// Known once the restore script has started; Cancel stops it with a signal.
        process_group_id: Option<u32>,
        /// The background task; Cancel drops it while no process is running yet (download).
        task: Option<Task>,
    },
    Finished {
        job: RestoreJob,
        result: RestoreResult,
        elapsed: Duration,
        /// The last phase reached, so the steps can show where it stopped.
        reached_phase: RestorePhase,
    },
}

impl RestoreState {
    pub fn is_running(&self) -> bool {
        matches!(self, Self::Running { .. })
    }

    pub fn running_job(&self) -> Option<&RestoreJob> {
        match self {
            Self::Running { job, .. } => Some(job),
            _ => None,
        }
    }
}

/// Files being written or restored from. Writing one at the same time would leave a damaged
/// dump, or restore half of one dump and half of another.
pub fn find_files_in_use(downloads: &[DownloadJob], restore: &RestoreState) -> Vec<PathBuf> {
    downloads
        .iter()
        .filter(|job| job.is_running())
        .map(|job| job.request.destination.clone())
        .chain(restore.running_job().map(|job| job.dump_path.clone()))
        .collect()
}

pub fn is_file_listed(files: &[PathBuf], path: &Path) -> bool {
    files.iter().any(|file| is_same_file(file, path))
}

/// macOS treats `Prod.dump` and `prod.dump` as one file.
pub fn is_same_file(first: &Path, second: &Path) -> bool {
    first.to_string_lossy().to_lowercase() == second.to_string_lossy().to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(is_download_included: bool, restore_mode: RestoreMode) -> RestoreJob {
        RestoreJob {
            dump_name: "prod.dump".to_string(),
            dump_path: PathBuf::from("/dumps/prod.dump"),
            target_id: "target-1".to_string(),
            database: "app_db".to_string(),
            is_download_included,
            restore_mode,
        }
    }

    fn running_restore() -> RestoreState {
        RestoreState::Running {
            job: job(false, RestoreMode::DropSchemas),
            started_at: Instant::now(),
            phase: RestorePhase::RestoringData,
            download_progress: None,
            process_group_id: None,
            task: None,
        }
    }

    fn download(status: DownloadStatus) -> DownloadJob {
        DownloadJob {
            request: DownloadRequest {
                profile: "default".to_string(),
                bucket: "my-backups".to_string(),
                key: "stg.dump".to_string(),
                destination: PathBuf::from("/dumps/stg.dump"),
            },
            file_name: "stg.dump".to_string(),
            task: None,
            status,
        }
    }

    #[test]
    fn optional_phases_follow_the_job() {
        let shown = |job: &RestoreJob| {
            RestorePhase::ALL
                .into_iter()
                .filter(|phase| job.includes_phase(*phase))
                .count()
        };
        assert_eq!(shown(&job(false, RestoreMode::ReplaceObjects)), 3);
        assert_eq!(shown(&job(true, RestoreMode::ReplaceObjects)), 4);
        assert_eq!(shown(&job(true, RestoreMode::DropSchemas)), 5);
        assert_eq!(shown(&job(false, RestoreMode::RecreateDatabase)), 4);
        let dropping = job(false, RestoreMode::DropSchemas);
        assert!(dropping.includes_phase(RestorePhase::DroppingSchemas));
        assert!(!dropping.includes_phase(RestorePhase::RecreatingDatabase));
    }

    #[test]
    fn a_file_being_downloaded_or_restored_is_in_use() {
        let running = DownloadStatus::Running {
            progress: DownloadProgress::NOT_STARTED,
            started_at: Instant::now(),
        };
        let downloads = [download(running)];
        let files = find_files_in_use(&downloads, &running_restore());
        let is_in_use = |path: &str| is_file_listed(&files, Path::new(path));

        assert!(is_in_use("/dumps/stg.dump"));
        assert!(is_in_use("/dumps/STG.dump"));
        assert!(is_in_use("/dumps/prod.dump"));
        assert!(!is_in_use("/dumps/other.dump"));
        let finished = [download(DownloadStatus::Completed)];
        assert!(find_files_in_use(&finished, &RestoreState::Idle).is_empty());
    }

    #[test]
    fn only_problems_open_the_log() {
        assert!(RestoreResult::Failed(String::new()).should_open_log());
        let skipped = RestoreResult::CompletedWithErrors {
            ignored_error_count: 1,
        };
        assert!(skipped.should_open_log());
        assert!(!RestoreResult::Succeeded.should_open_log());
        assert!(!RestoreResult::Cancelled.should_open_log());
    }
}
