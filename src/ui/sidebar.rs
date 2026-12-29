use dioxus::prelude::*;

use crate::database::target::DatabaseTarget;
use crate::ui::app_context::{AppDialog, AppView, use_app_context};
use crate::ui::icons::{Icon, IconKind};

#[component]
pub fn Sidebar() -> Element {
    let app = use_app_context();
    let (remote, local): (Vec<DatabaseTarget>, Vec<DatabaseTarget>) = app
        .settings
        .read()
        .database_targets
        .iter()
        .cloned()
        .partition(DatabaseTarget::is_remote);

    rsx! {
        nav { class: "sidebar", "aria-label": "Databases and pages",
            TargetGroup { label: "Local", targets: local }
            TargetGroup { label: "Remote", targets: remote }
            button {
                r#type: "button",
                class: "sidebar-row add",
                onclick: move |_| {
                    app.open_dialog(AppDialog::TargetForm {
                        draft: DatabaseTarget::new_draft(),
                        is_new: true,
                    });
                },
                "+ Add database"
            }
            div { class: "spacer" }
            PageRow { label: "Browse S3", view: AppView::Browse }
            PageRow { label: "Settings", view: AppView::Settings }
            PageRow { label: "Help", view: AppView::Help }
        }
    }
}

#[component]
fn TargetGroup(label: String, targets: Vec<DatabaseTarget>) -> Element {
    if targets.is_empty() {
        return rsx! {};
    }

    rsx! {
        h2 { class: "sidebar-label", "{label}" }
        for target in targets {
            TargetRow { key: "{target.id}", target }
        }
    }
}

#[component]
fn TargetRow(target: DatabaseTarget) -> Element {
    let app = use_app_context();
    let is_current = (app.view)() == AppView::Database
        && app
            .shown_target()
            .is_some_and(|shown| shown.id == target.id);
    let is_restoring = app.restoring_target_id.read().as_ref() == Some(&target.id);

    rsx! {
        button {
            r#type: "button",
            class: "sidebar-row",
            "aria-current": if is_current { "page" },
            onclick: {
                let target_id = target.id.clone();
                move |_| app.open_target(target_id.clone())
            },
            span { class: "target-tile {target.color_class()}", Icon { kind: IconKind::Database } }
            span { class: "target-text",
                span { class: "target-name", "{target.name}" }
                if is_restoring {
                    span { class: "target-restoring", "Restoring…" }
                } else {
                    span { class: "mono secondary-text", "{target.database}" }
                }
            }
        }
    }
}

#[component]
fn PageRow(label: String, view: AppView) -> Element {
    let mut current_view = use_app_context().view;

    rsx! {
        button {
            r#type: "button",
            class: "sidebar-row",
            "aria-current": if current_view() == view { "page" },
            onclick: move |_| current_view.set(view),
            "{label}"
        }
    }
}
