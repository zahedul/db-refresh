//! Runs restores, downloading the dump first when needed, and keeps `AppContext.restore`
//! and its log up to date.

use std::time::{Duration, Instant};

use dioxus::core::{Task, spawn_forever};
use dioxus::prelude::*;

use crate::aws::download::{DownloadProgress, DownloadRequest, download_dump_file};
use crate::constants::MAX_KEPT_LOG_LINES;
use crate::database::log_line::{LogLevel, LogLine, RestoreLog};
use crate::database::restore::{
    RestoreExit, RestorePhase, RestoreRequest, detect_started_phase, parse_ignored_error_count,
    run_restore, stop_restore,
};
use crate::database::target::DatabaseTarget;
use crate::error::AppError;
use crate::format::format_duration;
use crate::local_copies::remember_local_name;
use crate::local_files::display_local_path;
use crate::ui::app_context::AppContext;
use crate::ui::restore::dump_plan::DumpPlan;
use crate::ui::state::{RestoreJob, RestoreResult, RestoreState};

/// Everything a restore needs, decided before the user confirms.
#[derive(Clone, Debug, PartialEq)]
pub struct RestorePlan {
    pub target: DatabaseTarget,
    pub dump: DumpPlan,
    pub password: Option<String>,
}

/// Downloads the dump if needed, then restores it: one job with one Cancel.
/// Returns false, changing nothing, while another restore is running or the dump is still
/// being downloaded.
pub fn start_restore(app: AppContext, plan: RestorePlan) -> bool {
    if !app.can_start_restore() || app.is_file_in_use(&plan.dump.path) {
        return false;
    }
    let mut is_log_open = app.is_log_open;
    is_log_open.set(false);
    let job = RestoreJob {
        dump_name: plan.dump.file_name.clone(),
        dump_path: plan.dump.path.clone(),
        target_id: plan.target.id.clone(),
        database: plan.target.database.clone(),
        is_download_included: plan.dump.download.is_some(),
        restore_mode: plan.target.restore_mode,
    };
    let first_phase = if job.is_download_included {
        RestorePhase::Downloading
    } else {
        RestorePhase::CheckingDump
    };
    let started_at = begin_job(
        app,
        &job,
        first_phase,
        format!(
            "Restoring {} into {}",
            job.dump_name,
            plan.target.connection_label()
        ),
    );

    // Tied to the app, not a component: switching screens must not stop a restore.
    let task = spawn_forever(async move {
        if let Some(download) = &plan.dump.download
            && let Err(error) = download_planned_dump(app, &plan.dump, download).await
        {
            let result = RestoreResult::Failed(error.to_string());
            finish_job(app, job, result, started_at, RestorePhase::Downloading);
            return;
        }
        let request = RestoreRequest {
            dump_path: plan.dump.path,
            target: plan.target,
            password: plan.password,
        };
        run_restore_stage(app, request, job, started_at).await;
    });
    set_task(app.restore, task);
    true
}

/// Clears a finished restore from the activity bar.
pub fn dismiss_restore(app: AppContext) {
    if app.restore.peek().is_running() {
        return;
    }
    let (mut restore, mut restore_log, mut is_log_open) =
        (app.restore, app.restore_log, app.is_log_open);
    restore.set(RestoreState::Idle);
    restore_log.set(RestoreLog::default());
    is_log_open.set(false);
}

/// Stops whatever is running: the restore script (by signal) or the download (by
/// dropping its task, which also deletes the partial file).
pub fn cancel_restore(app: AppContext) {
    let (process_group_id, task) = match &*app.restore.peek() {
        RestoreState::Running {
            process_group_id,
            task,
            ..
        } => (*process_group_id, *task),
        _ => return,
    };

    if let Some(process_group_id) = process_group_id {
        // The script exits, and the running task records the result as Cancelled.
        stop_restore(process_group_id);
        return;
    }
    let Some(task) = task else {
        return;
    };
    task.cancel();

    let cancelled = match &*app.restore.peek() {
        RestoreState::Running {
            job,
            started_at,
            phase,
            ..
        } => Some((job.clone(), *started_at, *phase)),
        _ => None,
    };
    if let Some((job, started_at, phase)) = cancelled {
        finish_job(app, job, RestoreResult::Cancelled, started_at, phase);
    }
}

async fn download_planned_dump(
    app: AppContext,
    dump: &DumpPlan,
    request: &DownloadRequest,
) -> Result<(), AppError> {
    append_log_line(
        app.restore_log,
        LogLine::note(
            LogLevel::Info,
            format!(
                "Downloading {} to {}",
                request.key,
                display_local_path(&request.destination)
            ),
        ),
    );
    download_dump_file(request, |progress| {
        set_download_progress(app.restore, progress);
    })
    .await?;

    let mut settings = app.settings;
    settings.with_mut(|settings| {
        remember_local_name(
            settings,
            &request.bucket,
            &request.key,
            dump.file_name.clone(),
        );
    });
    append_log_line(
        app.restore_log,
        LogLine::note(LogLevel::Success, format!("Downloaded {}", dump.file_name)),
    );
    Ok(())
}

/// Runs the restore script and records the final result.
async fn run_restore_stage(
    app: AppContext,
    request: RestoreRequest,
    job: RestoreJob,
    started_at: Instant,
) {
    set_phase(app.restore, RestorePhase::CheckingDump);
    let mut reached_phase = RestorePhase::CheckingDump;
    let mut ignored_errors = None;

    let outcome = run_restore(
        &request,
        |process_group_id| set_process_group(app.restore, process_group_id),
        |line| {
            if let Some(phase) = detect_started_phase(&line) {
                reached_phase = phase;
                set_phase(app.restore, phase);
            }
            ignored_errors = ignored_errors.or(parse_ignored_error_count(&line));
            append_log_line(app.restore_log, LogLine::from_output(line));
        },
    )
    .await;

    let result = classify_restore_result(outcome, ignored_errors);
    finish_job(app, job, result, started_at, reached_phase);
}

fn begin_job(
    app: AppContext,
    job: &RestoreJob,
    first_phase: RestorePhase,
    first_log_line: String,
) -> Instant {
    let (mut restore, mut restore_log) = (app.restore, app.restore_log);
    restore_log.set(RestoreLog::starting_with(LogLine::note(
        LogLevel::Info,
        first_log_line,
    )));
    let started_at = Instant::now();
    restore.set(RestoreState::Running {
        job: job.clone(),
        started_at,
        phase: first_phase,
        download_progress: None,
        process_group_id: None,
        task: None,
    });
    started_at
}

fn finish_job(
    app: AppContext,
    job: RestoreJob,
    result: RestoreResult,
    started_at: Instant,
    reached_phase: RestorePhase,
) {
    let elapsed = started_at.elapsed();
    append_log_line(
        app.restore_log,
        build_summary_log_line(&result, &job, elapsed),
    );
    if result.should_open_log() {
        let mut is_log_open = app.is_log_open;
        is_log_open.set(true);
    }
    let mut restore = app.restore;
    restore.set(RestoreState::Finished {
        job,
        result,
        elapsed,
        reached_phase,
    });
}

fn set_phase(mut restore: Signal<RestoreState>, next_phase: RestorePhase) {
    if let RestoreState::Running {
        phase,
        download_progress,
        ..
    } = &mut *restore.write()
    {
        *phase = next_phase;
        if next_phase != RestorePhase::Downloading {
            *download_progress = None;
        }
    }
}

fn set_download_progress(mut restore: Signal<RestoreState>, progress: DownloadProgress) {
    if let RestoreState::Running {
        download_progress, ..
    } = &mut *restore.write()
    {
        *download_progress = Some(progress);
    }
}

fn set_process_group(mut restore: Signal<RestoreState>, id: u32) {
    if let RestoreState::Running {
        process_group_id, ..
    } = &mut *restore.write()
    {
        *process_group_id = Some(id);
    }
}

fn set_task(mut restore: Signal<RestoreState>, running_task: Task) {
    if let RestoreState::Running { task, .. } = &mut *restore.write() {
        *task = Some(running_task);
    }
}

fn classify_restore_result(
    outcome: Result<RestoreExit, AppError>,
    ignored_error_count: Option<u32>,
) -> RestoreResult {
    match (outcome, ignored_error_count) {
        (Ok(RestoreExit::Succeeded), _) => RestoreResult::Succeeded,
        // pg_restore exits with 1 when it skipped failing items but restored the rest.
        (Ok(RestoreExit::Failed { exit_code: 1 }), Some(count)) => {
            RestoreResult::CompletedWithErrors {
                ignored_error_count: count,
            }
        }
        (Ok(RestoreExit::Failed { exit_code }), _) => RestoreResult::Failed(format!(
            "The restore stopped with exit code {exit_code}. The log shows why."
        )),
        (Ok(RestoreExit::Stopped), _) => RestoreResult::Cancelled,
        (Err(error), _) => RestoreResult::Failed(error.to_string()),
    }
}

fn append_log_line(mut restore_log: Signal<RestoreLog>, line: LogLine) {
    restore_log.write().push(line, MAX_KEPT_LOG_LINES);
}

fn build_summary_log_line(result: &RestoreResult, job: &RestoreJob, elapsed: Duration) -> LogLine {
    let took = format_duration(elapsed);
    match result {
        RestoreResult::Succeeded => LogLine::note(
            LogLevel::Success,
            format!("{} restored from {} in {took}", job.database, job.dump_name),
        ),
        RestoreResult::CompletedWithErrors {
            ignored_error_count,
        } => LogLine::note(
            LogLevel::Warning,
            format!(
                "Finished in {took}, but pg_restore skipped {ignored_error_count} item(s) that failed."
            ),
        ),
        RestoreResult::Failed(message) => LogLine::note(LogLevel::Error, message.clone()),
        RestoreResult::Cancelled => LogLine::note(
            LogLevel::Warning,
            format!(
                "Cancelled after {took}. {} may be partly restored.",
                job.database
            ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_one_with_ignored_errors_is_partial_success() {
        let result = classify_restore_result(Ok(RestoreExit::Failed { exit_code: 1 }), Some(8));
        assert_eq!(
            result,
            RestoreResult::CompletedWithErrors {
                ignored_error_count: 8
            }
        );
    }

    #[test]
    fn exit_one_without_summary_is_failure() {
        let result = classify_restore_result(Ok(RestoreExit::Failed { exit_code: 1 }), None);
        assert!(matches!(result, RestoreResult::Failed(_)));
        assert_eq!(
            classify_restore_result(Ok(RestoreExit::Stopped), None),
            RestoreResult::Cancelled
        );
    }
}
