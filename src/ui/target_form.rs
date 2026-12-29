use dioxus::core::Task;
use dioxus::prelude::*;

use crate::database::connection_url::{ConnectionUrl, parse_connection_url};
use crate::database::credentials::{delete_password, save_password, unlock_password};
use crate::database::restore::test_connection;
use crate::database::target::{
    DatabaseTarget, DumpSource, RestoreMode, assign_missing_colors, upsert_target,
};
use crate::error::AppError;
use crate::ui::app_context::{AppContext, use_app_context};
use crate::ui::browse_page::ProfileSelect;
use crate::ui::modal::{Field, Modal};
use crate::ui::plain_text_input::PlainTextInput;

#[derive(Clone, Debug, PartialEq)]
enum ConnectionCheck {
    NotRun,
    Checking,
    Succeeded { database: String },
    Failed(String),
}

/// The editable fields of the form; `Copy` because every field is a `Signal`.
#[derive(Clone, Copy, PartialEq)]
struct TargetFields {
    name: Signal<String>,
    host: Signal<String>,
    port: Signal<String>,
    user: Signal<String>,
    database: Signal<String>,
    dump_group: Signal<String>,
    password: Signal<String>,
    should_save_password: Signal<bool>,
    should_require_touch_id: Signal<bool>,
    source_profile: Signal<String>,
    source_bucket: Signal<String>,
    source_folder: Signal<String>,
    source_name_filter: Signal<String>,
    restore_mode: Signal<RestoreMode>,
}

impl TargetFields {
    fn to_target(self, draft: &DatabaseTarget) -> Result<DatabaseTarget, AppError> {
        let port = (self.port)().trim().parse::<u16>().map_err(|_| {
            AppError::InvalidTarget("Port must be a number between 1 and 65535.".to_string())
        })?;
        let mut target = DatabaseTarget {
            name: (self.name)(),
            host: (self.host)(),
            port,
            user: (self.user)(),
            database: (self.database)(),
            dump_group: (self.dump_group)(),
            restore_mode: (self.restore_mode)(),
            should_require_touch_id: (self.should_require_touch_id)(),
            dump_source: DumpSource {
                profile: (self.source_profile)().trim().to_string(),
                bucket: (self.source_bucket)().trim().to_lowercase(),
                folder_prefix: normalize_folder_prefix(&(self.source_folder)()),
                name_filter: (self.source_name_filter)().trim().to_string(),
            },
            ..draft.clone()
        }
        .trimmed();
        // The name is optional: most people name a target after its database.
        if target.name.is_empty() {
            target.name = target.database.clone();
        }
        target.validate()?;
        Ok(target)
    }

    /// Copies whatever the pasted URL contains; fields it lacks keep their value.
    fn fill_from(mut self, url: ConnectionUrl) {
        self.host.set(url.host);
        if let Some(port) = url.port {
            self.port.set(port.to_string());
        }
        if let Some(user) = url.user {
            self.user.set(user);
        }
        if let Some(database) = url.database {
            self.database.set(database);
        }
        if let Some(password) = url.password {
            self.password.set(password);
        }
    }

    fn has_remote_host(self) -> bool {
        let host = (self.host)();
        // Nothing typed yet is not a remote host.
        !host.trim().is_empty()
            && DatabaseTarget {
                host,
                ..DatabaseTarget::default()
            }
            .is_remote()
    }
}

/// One signal per editable field, filled from `draft`.
fn use_target_fields(draft: &DatabaseTarget, is_new: bool) -> TargetFields {
    TargetFields {
        name: use_signal(|| draft.name.clone()),
        host: use_signal(|| draft.host.clone()),
        port: use_signal(|| draft.port.to_string()),
        user: use_signal(|| draft.user.clone()),
        database: use_signal(|| draft.database.clone()),
        dump_group: use_signal(|| draft.dump_group.clone()),
        password: use_signal(String::new),
        should_save_password: use_signal(|| is_new || draft.is_password_saved),
        should_require_touch_id: use_signal(|| draft.should_require_touch_id),
        source_profile: use_signal(|| draft.dump_source.profile.clone()),
        source_bucket: use_signal(|| draft.dump_source.bucket.clone()),
        source_folder: use_signal(|| draft.dump_source.folder_prefix.clone()),
        source_name_filter: use_signal(|| draft.dump_source.name_filter.clone()),
        restore_mode: use_signal(|| draft.restore_mode),
    }
}

/// Add or edit a database, including its Keychain password.
#[component]
pub fn TargetFormDialog(draft: DatabaseTarget, is_new: bool) -> Element {
    let app = use_app_context();
    let fields = use_target_fields(&draft, is_new);
    let mut form_error = use_signal(|| None::<String>);
    let mut check = use_signal(|| ConnectionCheck::NotRun);
    let mut check_task = use_signal(|| None::<Task>);
    let is_remote = fields.has_remote_host();
    let title = if is_new {
        "Add database".to_string()
    } else {
        format!("Edit {}", draft.name)
    };

    // A result for the old values would be misleading.
    let mut forget_check = move || {
        if let Some(task) = check_task.take() {
            task.cancel();
        }
        check.set(ConnectionCheck::NotRun);
        form_error.set(None);
    };
    let run_check = {
        let draft = draft.clone();
        move |_| {
            forget_check();
            check_task.set(start_connection_check(fields, &draft, check));
        }
    };
    let save = {
        let draft = draft.clone();
        move |_| match save_target_form(app, fields, &draft) {
            Ok(()) => {
                app.close_dialog();
                app.open_target(draft.id.clone());
            }
            Err(error) => form_error.set(Some(error.to_string())),
        }
    };

    rsx! {
        Modal {
            title,
            is_remote,
            is_wide: true,
            should_focus_on_mount: !is_new,
            on_close: move |_| app.close_dialog(),
            on_submit: save,
            on_edit: move |_| forget_check(),
            footer: rsx! {
                if !is_new {
                    DeleteButton { target: draft.clone(), on_error: move |message| form_error.set(Some(message)) }
                }
                button {
                    r#type: "button",
                    class: "button",
                    disabled: check() == ConnectionCheck::Checking,
                    onclick: run_check,
                    if check() == ConnectionCheck::Checking { "Testing…" } else { "Test connection" }
                }
                span { class: "form-status", role: "status",
                    if let ConnectionCheck::Succeeded { database } = check() {
                        "Connected to {database}"
                    }
                }
                button { r#type: "button", class: "button", onclick: move |_| app.close_dialog(), "Cancel" }
                button { r#type: "submit", class: "button main", "Save" }
            },

            ConnectionUrlField { fields, should_focus_on_mount: is_new }
            details { open: true,
                summary { "Connection" }
                ConnectionFields { fields, is_remote }
            }
            details { open: true,
                summary { "Backup source" }
                SourceFields { fields }
            }
            details {
                summary {
                    "Password "
                    span { "{describe_password(fields, &draft, is_new)}" }
                }
                PasswordFields { fields, is_password_saved: draft.is_password_saved }
            }
            details {
                summary {
                    "Before restoring "
                    span { "{fields.restore_mode.read().label()}" }
                }
                RestoreModeFields { restore_mode: fields.restore_mode }
            }
            details {
                summary {
                    "Name "
                    span { "{describe_name(&(fields.name)())}" }
                }
                NameFields { fields }
            }
            if let ConnectionCheck::Failed(message) = check() {
                p { class: "message failed error-detail", role: "alert", "{message}" }
            }
            if let Some(message) = form_error() {
                p { class: "message failed", role: "alert", "{message}" }
            }
        }
    }
}

/// Paste a `postgres://…` URL to fill the connection fields in one go.
#[component]
fn ConnectionUrlField(fields: TargetFields, should_focus_on_mount: bool) -> Element {
    let mut url_text = use_signal(String::new);
    let mut is_filled = use_signal(|| false);

    let read_url = move |_| {
        let parsed = parse_connection_url(&url_text.peek());
        is_filled.set(parsed.is_some());
        if let Some(url) = parsed {
            fields.fill_from(url);
            // The URL may contain the password in plain text.
            url_text.set(String::new());
        }
    };
    let hint = is_filled().then(|| "Filled in. Check the fields below.".to_string());

    rsx! {
        Field { label: "Paste a connection URL to fill this in", hint,
            PlainTextInput {
                value: url_text,
                placeholder: "postgres://app_user:password@localhost:5432/app_db",
                on_edit: read_url,
                should_focus_on_mount,
                is_monospace: true,
            }
        }
    }
}

#[component]
fn ConnectionFields(fields: TargetFields, is_remote: bool) -> Element {
    rsx! {
        div { class: "form-section",
            div { class: "form-row",
                Field { label: "Host", is_large: true,
                    PlainTextInput { value: fields.host, placeholder: "localhost" }
                }
                Field { label: "Port",
                    PlainTextInput { value: fields.port, placeholder: "5432" }
                }
            }
            div { class: "form-row",
                Field { label: "Database",
                    PlainTextInput { value: fields.database, placeholder: "app_db" }
                }
                Field { label: "User",
                    PlainTextInput { value: fields.user, placeholder: "app_user" }
                }
            }
            if is_remote {
                p { class: "message warning",
                    "This host isn't on this Mac, so the database is marked Remote and you'll type its name before each restore."
                }
            }
        }
    }
}

#[component]
fn SourceFields(fields: TargetFields) -> Element {
    rsx! {
        div { class: "form-section",
            div { class: "form-row",
                Field { label: "AWS profile",
                    ProfileSelect { value: fields.source_profile }
                }
                Field { label: "Bucket",
                    PlainTextInput { value: fields.source_bucket, placeholder: "my-backups" }
                }
            }
            div { class: "form-row",
                Field { label: "Folder",
                    PlainTextInput { value: fields.source_folder, placeholder: "prod" }
                }
                Field { label: "Name contains",
                    PlainTextInput { value: fields.source_name_filter, placeholder: "Optional" }
                }
            }
        }
    }
}

#[component]
fn PasswordFields(fields: TargetFields, is_password_saved: bool) -> Element {
    let mut password = fields.password;
    let placeholder = if is_password_saved {
        "Saved. Type to replace it"
    } else {
        "Leave empty to use ~/.pgpass"
    };

    rsx! {
        div { class: "form-section",
            Field { label: "Password",
                input {
                    r#type: "password",
                    autocomplete: "off",
                    placeholder,
                    value: "{password}",
                    oninput: move |event| password.set(event.value()),
                }
            }
            Checkbox { label: "Remember it in Keychain", is_checked: fields.should_save_password }
            Checkbox { label: "Ask for Touch ID before using it", is_checked: fields.should_require_touch_id }
        }
    }
}

#[component]
fn Checkbox(label: String, is_checked: Signal<bool>) -> Element {
    rsx! {
        label { class: "choice",
            input {
                r#type: "checkbox",
                checked: is_checked(),
                onchange: move |event| is_checked.set(event.checked()),
            }
            span { "{label}" }
        }
    }
}

#[component]
fn RestoreModeFields(restore_mode: Signal<RestoreMode>) -> Element {
    rsx! {
        div { class: "form-section",
            for mode in RestoreMode::ALL {
                label { key: "{mode.script_value()}", class: "choice",
                    input {
                        r#type: "radio",
                        name: "restore-mode",
                        checked: restore_mode() == mode,
                        onchange: move |_| restore_mode.set(mode),
                    }
                    span {
                        span { class: "choice-label", "{mode.label()}" }
                        span { class: "secondary-text", "{mode.description()}" }
                    }
                }
            }
        }
    }
}

#[component]
fn NameFields(fields: TargetFields) -> Element {
    rsx! {
        div { class: "form-section",
            div { class: "form-row",
                Field { label: "Name",
                    PlainTextInput { value: fields.name, placeholder: "Same as the database" }
                }
                Field { label: "Dump prefix", hint: "Browse S3 suggests this database for these dumps.",
                    PlainTextInput { value: fields.dump_group, placeholder: "prod" }
                }
            }
        }
    }
}

fn describe_name(typed_name: &str) -> String {
    let name = typed_name.trim();
    if name.is_empty() {
        return "Same as the database".to_string();
    }
    name.to_string()
}

fn describe_password(fields: TargetFields, draft: &DatabaseTarget, is_new: bool) -> &'static str {
    choose_password_text(
        !fields.password.read().is_empty(),
        (fields.should_save_password)(),
        draft.is_password_saved,
        is_new,
    )
}

fn choose_password_text(
    is_typed: bool,
    should_save: bool,
    is_saved: bool,
    is_new: bool,
) -> &'static str {
    match (is_typed, should_save, is_saved) {
        (true, true, _) => "Will be saved in Keychain",
        (true, false, _) => "Typed, but won't be saved",
        (false, true, true) => "Saved in Keychain",
        (false, false, true) => "Will be removed from Keychain",
        (false, _, false) if is_new => "Not set",
        (false, _, false) => "Not saved",
    }
}

/// Removes the database from Decant after a second click; the database itself is untouched.
#[component]
fn DeleteButton(target: DatabaseTarget, on_error: EventHandler<String>) -> Element {
    let app = use_app_context();
    let mut is_confirming = use_signal(|| false);
    let is_restoring = app.restoring_target_id.read().is_some();

    let delete = move |_| {
        if !is_confirming() {
            is_confirming.set(true);
            return;
        }
        match delete_target(app, &target) {
            Ok(()) => app.close_dialog(),
            Err(error) => on_error.call(error.to_string()),
        }
    };

    rsx! {
        button {
            r#type: "button",
            class: "button delete",
            disabled: is_restoring,
            title: if is_restoring { "Wait until the restore is done" } else { "Removes it from Decant only. The database itself is not changed." },
            onclick: delete,
            if is_confirming() { "Click again to delete" } else { "Delete" }
        }
    }
}

fn delete_target(app: AppContext, target: &DatabaseTarget) -> Result<(), AppError> {
    if app.restore.peek().is_running() {
        return Err(AppError::InvalidTarget(
            "A restore is running. Delete the database when it is done.".to_string(),
        ));
    }
    if target.is_password_saved {
        delete_password(&target.id)?;
    }
    let mut settings = app.settings;
    settings.with_mut(|settings| {
        settings
            .database_targets
            .retain(|existing| existing.id != target.id)
    });
    Ok(())
}

/// Connects with the form's values (asking for Touch ID if a saved password is used).
fn start_connection_check(
    fields: TargetFields,
    draft: &DatabaseTarget,
    mut check: Signal<ConnectionCheck>,
) -> Option<Task> {
    let target = match fields.to_target(draft) {
        Ok(target) => target,
        Err(error) => {
            check.set(ConnectionCheck::Failed(error.to_string()));
            return None;
        }
    };
    check.set(ConnectionCheck::Checking);
    Some(spawn(async move {
        let outcome = match unlock_password(&target, &(fields.password)()).await {
            Ok(password) => test_connection(&target, password.as_deref()).await,
            Err(error) => Err(error),
        };
        check.set(match outcome {
            Ok(()) => ConnectionCheck::Succeeded {
                database: target.database,
            },
            Err(error) => ConnectionCheck::Failed(error.to_string()),
        });
    }))
}

/// Saves or removes the Keychain password as chosen, then stores the target in settings.
fn save_target_form(
    app: AppContext,
    fields: TargetFields,
    draft: &DatabaseTarget,
) -> Result<(), AppError> {
    let mut target = fields.to_target(draft)?;
    let typed_password = (fields.password)();
    let should_save_password = (fields.should_save_password)();
    if should_save_password && !typed_password.is_empty() {
        save_password(&target.id, &typed_password)?;
        target.is_password_saved = true;
    }
    if !should_save_password && target.is_password_saved {
        delete_password(&target.id)?;
        target.is_password_saved = false;
    }
    let mut settings = app.settings;
    settings.with_mut(|settings| {
        upsert_target(&mut settings.database_targets, target);
        assign_missing_colors(&mut settings.database_targets);
    });
    Ok(())
}

/// `backups/prod` -> `backups/prod/`, so only that folder matches, not `backups/prod-old/`.
fn normalize_folder_prefix(typed_folder: &str) -> String {
    let folder = typed_folder.trim().trim_start_matches('/');
    if folder.is_empty() || folder.ends_with('/') {
        return folder.to_string();
    }
    format!("{folder}/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_prefix_gets_one_trailing_slash() {
        assert_eq!(normalize_folder_prefix(" backups/prod "), "backups/prod/");
        assert_eq!(normalize_folder_prefix("backups/prod/"), "backups/prod/");
        assert_eq!(normalize_folder_prefix("/backups"), "backups/");
        assert_eq!(normalize_folder_prefix(""), "");
    }

    #[test]
    fn password_summary_says_what_saving_will_do() {
        assert_eq!(choose_password_text(false, true, false, true), "Not set");
        assert_eq!(choose_password_text(false, true, false, false), "Not saved");
        assert_eq!(
            choose_password_text(false, true, true, false),
            "Saved in Keychain"
        );
        assert_eq!(
            choose_password_text(false, false, true, false),
            "Will be removed from Keychain"
        );
        assert_eq!(
            choose_password_text(true, true, false, true),
            "Will be saved in Keychain"
        );
    }

    #[test]
    fn an_empty_name_follows_the_database() {
        assert_eq!(describe_name("  "), "Same as the database");
        assert_eq!(describe_name(" Sandbox "), "Sandbox");
    }
}
