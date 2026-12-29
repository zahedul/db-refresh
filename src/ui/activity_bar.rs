use std::time::Duration;

use dioxus::prelude::*;

use crate::aws::download::DownloadProgress;
use crate::format::format_duration;
use crate::local_files::reveal_in_finder;
use crate::ui::app_context::use_app_context;
use crate::ui::downloads::{cancel_download, dismiss_download, start_download};
use crate::ui::restore::restore_activity::RestoreActivity;
use crate::ui::state::{DownloadJob, DownloadStatus, RestoreState};

/// Restores and downloads, below every page; hidden while there are none.
#[component]
pub fn ActivityBar() -> Element {
    let app = use_app_context();
    let has_restore = *app.restore.read() != RestoreState::Idle;
    let downloads = app.downloads.read().clone();
    if !has_restore && downloads.is_empty() {
        return rsx! {};
    }

    rsx! {
        section { class: "activity", "aria-label": "Activity",
            if has_restore {
                RestoreActivity {}
            }
            for job in downloads {
                DownloadActivity { key: "{job.request.destination.display()}", job }
            }
        }
    }
}

#[component]
fn DownloadActivity(job: DownloadJob) -> Element {
    let app = use_app_context();
    let destination = job.request.destination.clone();
    let mut is_retry_blocked = use_signal(|| false);
    let (tone, title) = describe_download(&job.status);

    let dismiss = {
        let destination = destination.clone();
        move |_| dismiss_download(app.downloads, &destination)
    };
    let retry = {
        let job = job.clone();
        move |_| {
            let is_started = start_download(app, job.request.clone(), job.file_name.clone());
            is_retry_blocked.set(!is_started);
        }
    };

    rsx! {
        div { class: "activity-item {tone}",
            div { class: "activity-row",
                if let DownloadStatus::Running { progress, started_at } = &job.status {
                    ProgressLine {
                        title,
                        file_name: job.file_name.clone(),
                        progress: *progress,
                        elapsed: started_at.elapsed(),
                    }
                } else {
                    span { class: "activity-title", role: "status",
                        "{title} "
                        span { class: "mono", "{job.file_name}" }
                    }
                }
                match &job.status {
                    DownloadStatus::Running { .. } => rsx! {
                        button {
                            r#type: "button",
                            class: "button",
                            onclick: move |_| cancel_download(app.downloads, &destination),
                            "Cancel"
                        }
                    },
                    DownloadStatus::Completed => rsx! {
                        button {
                            r#type: "button",
                            class: "button",
                            onclick: move |_| reveal_in_finder(&destination),
                            "Show in Finder"
                        }
                        button { r#type: "button", class: "button", onclick: dismiss, "Dismiss" }
                    },
                    DownloadStatus::Cancelled | DownloadStatus::Failed(_) => rsx! {
                        button { r#type: "button", class: "button", onclick: retry, "Retry" }
                        button { r#type: "button", class: "button", onclick: dismiss, "Dismiss" }
                    },
                }
            }
            if let DownloadStatus::Failed(error) = &job.status {
                p { class: "activity-detail", "{error}" }
            }
            if is_retry_blocked() {
                p { class: "activity-detail", "This file is being used by a restore. Try again when it is done." }
            }
        }
    }
}

fn describe_download(status: &DownloadStatus) -> (&'static str, &'static str) {
    match status {
        DownloadStatus::Running { .. } => ("running", "Downloading"),
        DownloadStatus::Completed => ("good", "Downloaded"),
        DownloadStatus::Cancelled => ("warning", "Cancelled the download of"),
        DownloadStatus::Failed(_) => ("failed", "Could not download"),
    }
}

/// `Downloading prod_2026.dump ▬▬▬▬──── 42%, 18s left`
#[component]
pub fn ProgressLine(
    title: String,
    file_name: String,
    progress: DownloadProgress,
    elapsed: Duration,
) -> Element {
    let percent = (progress.fraction_done() * 100.0).floor();

    rsx! {
        div { class: "progress-line",
            span { class: "progress-name",
                "{title} "
                span { class: "mono", "{file_name}" }
            }
            div { class: "progress-track", "aria-hidden": "true",
                div { class: "progress-fill", width: "{percent}%" }
            }
            span { class: "elapsed",
                "{percent}%"
                if let Some(remaining) = progress.time_remaining(elapsed) {
                    ", {format_duration(remaining)} left"
                }
            }
        }
    }
}
