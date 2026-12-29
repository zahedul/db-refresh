//! Starting, cancelling and dismissing downloads.

use std::path::Path;
use std::time::Instant;

use dioxus::core::spawn_forever;
use dioxus::prelude::*;

use crate::aws::download::{DownloadProgress, DownloadRequest, download_dump_file};
use crate::local_copies::remember_local_name;
use crate::ui::app_context::AppContext;
use crate::ui::state::{DownloadJob, DownloadStatus, is_same_file};

pub type DownloadJobs = Signal<Vec<DownloadJob>>;

/// Downloads `request.key` to `request.destination`; `file_name` is the local name (which
/// may differ from the S3 name) and is remembered once the download completes.
/// Returns false, changing nothing, while that file is being written or restored from.
pub fn start_download(app: AppContext, request: DownloadRequest, file_name: String) -> bool {
    let destination = request.destination.clone();
    if app.is_file_in_use(&destination) {
        return false;
    }
    let mut downloads = app.downloads;
    let job = DownloadJob {
        request: request.clone(),
        file_name: file_name.clone(),
        task: None,
        status: DownloadStatus::Running {
            progress: DownloadProgress::NOT_STARTED,
            started_at: Instant::now(),
        },
    };
    {
        let mut jobs = downloads.write();
        jobs.retain(|existing| !is_same_file(&existing.request.destination, &destination));
        jobs.insert(0, job);
    }

    // `spawn_forever` ties the download to the app, not to the component that started it,
    // so leaving the page won't stop it.
    let task_destination = destination.clone();
    let task = spawn_forever(async move {
        let outcome = download_dump_file(&request, |progress| {
            update_job(downloads, &task_destination, |job| {
                if let DownloadStatus::Running {
                    progress: current, ..
                } = &mut job.status
                {
                    *current = progress;
                }
            });
        })
        .await;

        let final_status = match outcome {
            Ok(()) => {
                let mut settings = app.settings;
                settings.with_mut(|settings| {
                    remember_local_name(settings, &request.bucket, &request.key, file_name);
                });
                DownloadStatus::Completed
            }
            Err(error) => DownloadStatus::Failed(error),
        };
        update_job(downloads, &task_destination, |job| {
            job.status = final_status;
            job.task = None;
        });
    });

    update_job(downloads, &destination, |job| job.task = Some(task));
    true
}

/// Stopping the task drops the download future, which deletes the `.part` file.
pub fn cancel_download(downloads: DownloadJobs, destination: &Path) {
    update_job(downloads, destination, |job| {
        // It may have finished between drawing the button and the click.
        if !job.is_running() {
            return;
        }
        if let Some(task) = job.task.take() {
            task.cancel();
        }
        job.status = DownloadStatus::Cancelled;
    });
}

pub fn dismiss_download(mut downloads: DownloadJobs, destination: &Path) {
    downloads
        .write()
        .retain(|job| job.request.destination != destination || job.is_running());
}

fn update_job(
    mut downloads: DownloadJobs,
    destination: &Path,
    change: impl FnOnce(&mut DownloadJob),
) {
    let mut jobs = downloads.write();
    if let Some(job) = jobs
        .iter_mut()
        .find(|job| job.request.destination == destination)
    {
        change(job);
    }
}
