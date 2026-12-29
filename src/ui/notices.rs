//! Messages that tell the user what is wrong and how to fix it.

use dioxus::prelude::*;

use crate::aws::sign_in::suggest_sign_in_command;
use crate::clipboard::copy_to_clipboard;
use crate::constants::INSTALL_TOOLS_COMMAND;
use crate::database::tools::PostgresTools;
use crate::error::AppError;
use crate::ui::app_context::use_app_context;

/// Copies `text` and says so.
#[component]
pub fn CopyButton(text: String, label: String, #[props(default)] is_accented: bool) -> Element {
    let mut is_copied = use_signal(|| false);

    rsx! {
        button {
            r#type: "button",
            class: "button",
            class: if is_accented { "accented" },
            onclick: move |_| {
                copy_to_clipboard(&text);
                is_copied.set(true);
            },
            if is_copied() { "Copied" } else { "{label}" }
        }
    }
}

/// Looks for the PostgreSQL tools again.
#[component]
pub fn CheckToolsButton(#[props(default)] is_accented: bool) -> Element {
    let mut tools = use_app_context().tools;
    let mut is_checked = use_signal(|| false);

    rsx! {
        button {
            r#type: "button",
            class: "button",
            class: if is_accented { "accented" },
            onclick: move |_| {
                tools.set(PostgresTools::find());
                is_checked.set(true);
            },
            if is_checked() { "Checked just now" } else { "Check again" }
        }
    }
}

#[component]
pub fn MissingToolsNotice() -> Element {
    let Some(missing) = use_app_context().tools.read().describe_missing() else {
        return rsx! {};
    };

    rsx! {
        section { class: "notice warning", "aria-labelledby": "tools-title",
            div { class: "notice-text",
                h2 { id: "tools-title", "Install the PostgreSQL tools to restore backups" }
                p {
                    "{missing} Run "
                    strong { class: "mono", "{INSTALL_TOOLS_COMMAND}" }
                    " in Terminal. Downloads still work."
                }
            }
            CopyButton { text: INSTALL_TOOLS_COMMAND, label: "Copy command" }
            CheckToolsButton {}
        }
    }
}

/// Tells the user that saved settings could not be read; shown until dismissed.
#[component]
pub fn SettingsWarning(warning: Signal<Option<String>>) -> Element {
    let Some(message) = warning() else {
        return rsx! {};
    };

    rsx! {
        section { class: "notice warning", role: "alert",
            p { class: "notice-text", "{message}" }
            button { r#type: "button", class: "button", onclick: move |_| warning.set(None), "Dismiss" }
        }
    }
}

/// Why S3 could not be read. An expired login comes with the command that fixes it.
#[component]
pub fn S3ErrorNotice(error: AppError, on_retry: EventHandler<()>) -> Element {
    let sign_in_command = suggest_sign_in_command(&error);

    rsx! {
        section { class: "error-panel", role: "alert",
            div {
                h3 { "{describe_error_title(&error, sign_in_command.is_some())}" }
                if sign_in_command.is_some() {
                    p { "Sign in from Terminal, then try again. Decant can't read the backups until then." }
                } else {
                    p { class: "error-detail", "{error}" }
                }
            }
            if let Some(command) = &sign_in_command {
                div { class: "command mono", "{command}" }
            }
            div { class: "button-row",
                if let Some(command) = sign_in_command {
                    CopyButton { text: command, label: "Copy sign-in command" }
                }
                button { r#type: "button", class: "button", onclick: move |_| on_retry.call(()), "Try again" }
            }
        }
    }
}

fn describe_error_title(error: &AppError, is_login_expired: bool) -> String {
    match error {
        AppError::CredentialsUnavailable { profile, .. } if is_login_expired => {
            format!("The AWS login for {profile} has expired")
        }
        AppError::TooManyObjects { .. } => "There are too many files to search".to_string(),
        _ => "The backups in S3 could not be read".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_expired_login_is_called_one() {
        let error = AppError::CredentialsUnavailable {
            profile: "reporting-sso".to_string(),
            detail: "timed out".to_string(),
        };
        assert_eq!(
            describe_error_title(&error, true),
            "The AWS login for reporting-sso has expired"
        );
        assert!(!describe_error_title(&error, false).contains("expired"));
    }
}
