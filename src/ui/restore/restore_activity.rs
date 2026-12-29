use std::cmp::Ordering;
use std::time::Duration;

use dioxus::prelude::*;

use crate::clipboard::copy_to_clipboard;
use crate::constants::MAX_VISIBLE_LOG_LINES;
use crate::database::log_line::{LogLevel, LogLine};
use crate::database::restore::RestorePhase;
use crate::format::{format_count, format_duration};
use crate::ui::activity_bar::ProgressLine;
use crate::ui::app_context::use_app_context;
use crate::ui::icons::{Icon, IconKind};
use crate::ui::restore::restore_runner::{cancel_restore, dismiss_restore};
use crate::ui::state::{RestoreJob, RestoreResult, RestoreState};

/// The running or last restore: what it did, how far it got, and its log.
#[component]
pub fn RestoreActivity() -> Element {
    let app = use_app_context();
    let mut is_log_open = app.is_log_open;
    let mut clock_tick = use_signal(|| 0_u64);
    // pg_restore can be silent for minutes while building indexes; tick once a second
    // so the elapsed time keeps moving.
    use_future(move || async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if app.restore.peek().is_running() {
                clock_tick += 1;
            }
        }
    });
    clock_tick.read();

    let restore = app.restore.read();
    let (job, reached_phase, result, elapsed) = match &*restore {
        RestoreState::Idle => return rsx! {},
        RestoreState::Running {
            job,
            phase,
            started_at,
            ..
        } => (job, *phase, None, started_at.elapsed()),
        RestoreState::Finished {
            job,
            result,
            elapsed,
            reached_phase,
        } => (job, *reached_phase, Some(result), *elapsed),
    };
    let download_progress = match &*restore {
        RestoreState::Running {
            download_progress, ..
        } => *download_progress,
        _ => None,
    };
    let title = describe_restore(&job.database, reached_phase, result);
    let steps = build_steps(job, reached_phase, result);

    rsx! {
        div { class: "activity-item {pick_tone(result)}",
            div { class: "activity-row",
                strong { class: "activity-title", role: "status", "{title}" }
                span { class: "elapsed", "{format_duration(elapsed)}" }
                button {
                    r#type: "button",
                    class: "button",
                    "aria-expanded": is_log_open(),
                    onclick: move |_| is_log_open.toggle(),
                    if is_log_open() { "Hide log" } else { "Show log" }
                }
                if result.is_none() {
                    button { r#type: "button", class: "button", onclick: move |_| cancel_restore(app), "Cancel" }
                } else {
                    button { r#type: "button", class: "button", onclick: move |_| dismiss_restore(app), "Dismiss" }
                }
            }
            ol { class: "steps",
                for step in steps {
                    li { key: "{step.phase.label()}", class: "step {step.state.css_class()}",
                        if step.state == StepState::Done {
                            Icon { kind: IconKind::Check }
                        }
                        span { class: "step-name", "{step.phase.label()}" }
                        span { class: if step.state == StepState::Done { "visually-hidden" }, "{step.state.label()}" }
                    }
                }
            }
            if let Some(progress) = download_progress {
                ProgressLine { title: "Downloading", file_name: job.dump_name.clone(), progress, elapsed }
            }
            match result {
                Some(RestoreResult::Failed(message)) => rsx! { p { class: "activity-detail", "{message}" } },
                Some(RestoreResult::CompletedWithErrors { .. }) => rsx! {
                    p { class: "activity-detail",
                        "The rest of the backup is in place. The log shows what was skipped and why."
                    }
                },
                _ => rsx! {},
            }
            if is_log_open() {
                RestoreLogView {}
            }
        }
    }
}

fn pick_tone(result: Option<&RestoreResult>) -> &'static str {
    match result {
        None => "running",
        Some(RestoreResult::Succeeded) => "good",
        Some(RestoreResult::CompletedWithErrors { .. } | RestoreResult::Cancelled) => "warning",
        Some(RestoreResult::Failed(_)) => "failed",
    }
}

fn describe_restore(
    database: &str,
    reached_phase: RestorePhase,
    result: Option<&RestoreResult>,
) -> String {
    match result {
        None => format!("Restoring {database}"),
        Some(RestoreResult::Succeeded) => format!("{database} is up to date with the backup"),
        Some(RestoreResult::CompletedWithErrors {
            ignored_error_count: 1,
        }) => format!("{database} was restored, but 1 item was skipped"),
        Some(RestoreResult::CompletedWithErrors {
            ignored_error_count,
        }) => format!("{database} was restored, but {ignored_error_count} items were skipped"),
        Some(RestoreResult::Failed(_)) => format!(
            "Restore into {database} failed while {}",
            describe_phase_action(reached_phase)
        ),
        // Nothing is written to the database before the phases after Connecting.
        Some(RestoreResult::Cancelled) if reached_phase <= RestorePhase::Connecting => {
            format!("Restore into {database} was cancelled. Its data was not changed.")
        }
        Some(RestoreResult::Cancelled) => {
            format!("Restore into {database} was cancelled. Some data may be missing.")
        }
    }
}

fn describe_phase_action(phase: RestorePhase) -> &'static str {
    match phase {
        RestorePhase::Downloading => "downloading the dump",
        RestorePhase::CheckingDump => "checking the dump",
        RestorePhase::Connecting => "connecting",
        RestorePhase::DroppingSchemas => "dropping schemas",
        RestorePhase::RecreatingDatabase => "recreating the database",
        RestorePhase::RestoringData => "restoring data",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StepState {
    Done,
    Active,
    Failed,
    HasSkippedItems,
    Stopped,
    Pending,
}

impl StepState {
    fn css_class(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Active => "active",
            Self::Failed => "failed",
            Self::HasSkippedItems => "skipped",
            Self::Stopped | Self::Pending => "pending",
        }
    }

    /// Said in words, so the state never depends on the colour alone.
    fn label(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Active => "in progress",
            Self::Failed => "failed",
            Self::HasSkippedItems => "items skipped",
            Self::Stopped => "stopped",
            Self::Pending => "",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Step {
    phase: RestorePhase,
    state: StepState,
}

fn build_steps(
    job: &RestoreJob,
    reached_phase: RestorePhase,
    result: Option<&RestoreResult>,
) -> Vec<Step> {
    let reached_state = match result {
        None => StepState::Active,
        Some(RestoreResult::Succeeded) => StepState::Done,
        Some(RestoreResult::CompletedWithErrors { .. }) => StepState::HasSkippedItems,
        Some(RestoreResult::Failed(_)) => StepState::Failed,
        Some(RestoreResult::Cancelled) => StepState::Stopped,
    };
    RestorePhase::ALL
        .into_iter()
        .filter(|phase| job.includes_phase(*phase))
        .map(|phase| Step {
            phase,
            state: match phase.cmp(&reached_phase) {
                Ordering::Less => StepState::Done,
                Ordering::Equal => reached_state,
                Ordering::Greater => StepState::Pending,
            },
        })
        .collect()
}

#[component]
fn RestoreLogView() -> Element {
    let app = use_app_context();
    let mut is_copied = use_signal(|| false);
    // `None` until the user picks: then problems are shown as soon as the restore ends.
    let mut chosen_filter = use_signal(|| None::<bool>);

    let log = app.restore_log.read();
    let problem_count = log.count(LogLevel::Error) + log.count(LogLevel::Warning);
    let is_running = app.restoring_target_id.read().is_some();
    let is_problems_only = chosen_filter().unwrap_or(!is_running) && problem_count > 0;

    let matching_lines: Vec<&LogLine> = log
        .lines()
        .iter()
        .filter(|line| !is_problems_only || is_problem(line.level))
        .collect();
    let first_visible = matching_lines.len().saturating_sub(MAX_VISIBLE_LOG_LINES);
    let trimmed_count = log.trimmed_line_count() + first_visible;

    let copy_log = move |_| {
        let full_log: Vec<String> = app
            .restore_log
            .peek()
            .lines()
            .iter()
            .map(|line| line.text.clone())
            .collect();
        copy_to_clipboard(&full_log.join("\n"));
        is_copied.set(true);
    };

    rsx! {
        div { class: "activity-row",
            div { class: "button-group", role: "group", "aria-label": "Lines to show",
                button {
                    r#type: "button",
                    class: "button",
                    "aria-pressed": !is_problems_only,
                    onclick: move |_| chosen_filter.set(Some(false)),
                    "All lines ({format_count(log.received_line_count())})"
                }
                button {
                    r#type: "button",
                    class: "button",
                    "aria-pressed": is_problems_only,
                    disabled: problem_count == 0,
                    onclick: move |_| chosen_filter.set(Some(true)),
                    "Problems ({format_count(problem_count)})"
                }
            }
            div { class: "spacer" }
            button { r#type: "button", class: "button", onclick: copy_log,
                if is_copied() { "Copied" } else { "Copy log" }
            }
        }
        // `column-reverse` keeps the view scrolled to the newest line as lines arrive.
        div { class: "log mono", tabindex: "0", role: "log", "aria-label": "Restore log",
            div {
                if trimmed_count > 0 && !is_problems_only {
                    div { class: "secondary-text",
                        "{format_count(trimmed_count)} older lines are not shown."
                    }
                }
                for (offset , line) in matching_lines[first_visible..].iter().enumerate() {
                    div { key: "{first_visible + offset}", class: pick_line_class(line.level), "{line.text}" }
                }
            }
        }
    }
}

fn is_problem(level: LogLevel) -> bool {
    matches!(level, LogLevel::Error | LogLevel::Warning)
}

fn pick_line_class(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Error => "log-error",
        LogLevel::Warning => "log-warning",
        LogLevel::Success | LogLevel::Info => "",
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::database::target::RestoreMode;

    fn job(restore_mode: RestoreMode) -> RestoreJob {
        RestoreJob {
            dump_name: "prod.dump".to_string(),
            dump_path: PathBuf::from("/dumps/prod.dump"),
            target_id: "target-1".to_string(),
            database: "app_db".to_string(),
            is_download_included: false,
            restore_mode,
        }
    }

    #[test]
    fn steps_show_where_a_restore_stopped() {
        let failed = RestoreResult::Failed("no".to_string());
        let steps = build_steps(
            &job(RestoreMode::DropSchemas),
            RestorePhase::DroppingSchemas,
            Some(&failed),
        );
        let states: Vec<StepState> = steps.iter().map(|step| step.state).collect();
        assert_eq!(
            states,
            vec![
                StepState::Done,
                StepState::Done,
                StepState::Failed,
                StepState::Pending
            ]
        );
    }

    #[test]
    fn replacing_objects_has_no_drop_step() {
        let steps = build_steps(
            &job(RestoreMode::ReplaceObjects),
            RestorePhase::RestoringData,
            Some(&RestoreResult::Succeeded),
        );
        assert_eq!(steps.len(), 3);
        assert!(steps.iter().all(|step| step.state == StepState::Done));
    }

    #[test]
    fn a_cancelled_restore_says_whether_data_was_touched() {
        let describe = |phase| describe_restore("app_db", phase, Some(&RestoreResult::Cancelled));
        assert!(describe(RestorePhase::Downloading).contains("not changed"));
        assert!(describe(RestorePhase::Connecting).contains("not changed"));
        assert!(describe(RestorePhase::DroppingSchemas).contains("may be missing"));
        assert!(describe(RestorePhase::RestoringData).contains("may be missing"));
    }

    #[test]
    fn skipped_items_are_counted() {
        let describe = |ignored_error_count| {
            let result = RestoreResult::CompletedWithErrors {
                ignored_error_count,
            };
            describe_restore("app_db", RestorePhase::RestoringData, Some(&result))
        };
        assert_eq!(describe(1), "app_db was restored, but 1 item was skipped");
        assert_eq!(describe(3), "app_db was restored, but 3 items were skipped");
    }
}
