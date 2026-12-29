use dioxus::prelude::*;

use crate::aws::s3::list_folders;
use crate::aws::s3_path::{
    build_breadcrumbs, contains_ignoring_case, display_path, extract_folder_name,
};
use crate::error::AppError;
use crate::ui::icons::{Icon, IconKind};
use crate::ui::plain_text_input::PlainTextInput;

/// The prefix a listing was made for, plus its result. Keeping the prefix lets the
/// popover show "Loading…" instead of a stale list while a new folder loads.
type FolderListing = (String, Result<Vec<String>, AppError>);

/// Button showing the chosen folder; opens a popover to browse into sub-folders.
///
/// Callers must key it by profile and bucket so it starts fresh when either changes.
#[component]
pub fn FolderBrowser(profile: String, bucket: String, prefix: Signal<String>) -> Element {
    let mut is_open = use_signal(|| false);
    let mut browsing_prefix = use_signal(String::new);
    let mut folder_filter = use_signal(String::new);

    let listing_bucket = bucket.clone();
    let listing = use_resource(move || {
        let (profile, bucket) = (profile.clone(), listing_bucket.clone());
        let parent_prefix = browsing_prefix();
        let should_list = is_open();
        async move {
            // Closed means nobody is looking, for example while a bucket name is typed.
            if !should_list {
                return None;
            }
            let result = list_folders(&profile, &bucket, &parent_prefix).await;
            Some((parent_prefix, result))
        }
    });

    let mut browse_to = move |target_prefix: String| {
        browsing_prefix.set(target_prefix);
        folder_filter.set(String::new());
    };
    let toggle_popover = move |_| {
        if is_open() {
            is_open.set(false);
            return;
        }
        browse_to(prefix());
        is_open.set(true);
    };
    let use_browsing_folder = move |_| {
        prefix.set(browsing_prefix());
        is_open.set(false);
    };

    let current_prefix = browsing_prefix();

    rsx! {
        div {
            class: "picker",
            onkeydown: move |event| {
                if event.key() == Key::Escape {
                    is_open.set(false);
                }
            },
            button {
                r#type: "button",
                class: "picker-trigger",
                disabled: bucket.trim().is_empty(),
                "aria-label": "Folder: {display_path(&prefix())}",
                "aria-expanded": is_open(),
                onclick: toggle_popover,
                span { "{display_path(&prefix())}" }
                Icon { kind: IconKind::ChevronDown }
            }
            if is_open() {
                div { class: "picker-backdrop", onclick: move |_| is_open.set(false) }
                div { class: "picker-popover",
                    nav { class: "breadcrumbs", "aria-label": "Folder path",
                        button { r#type: "button", class: "link", onclick: move |_| browse_to(String::new()), "{bucket}" }
                        for crumb in build_breadcrumbs(&current_prefix) {
                            span { key: "{crumb.prefix}",
                                "/ "
                                button {
                                    r#type: "button",
                                    class: "link",
                                    onclick: move |_| browse_to(crumb.prefix.clone()),
                                    "{crumb.label}"
                                }
                            }
                        }
                    }
                    PlainTextInput {
                        value: folder_filter,
                        placeholder: "Filter folders",
                        should_focus_on_mount: true,
                    }
                    FolderOptions {
                        listing: listing.read().clone().flatten(),
                        current_prefix: current_prefix.clone(),
                        folder_filter: folder_filter(),
                        on_open_folder: move |folder: String| browse_to(folder),
                    }
                    button { r#type: "button", class: "button accented", onclick: use_browsing_folder,
                        if current_prefix.is_empty() { "Use the whole bucket" } else { "Use {display_path(&current_prefix)}" }
                    }
                }
            }
        }
    }
}

#[component]
fn FolderOptions(
    listing: Option<FolderListing>,
    current_prefix: String,
    folder_filter: String,
    on_open_folder: EventHandler<String>,
) -> Element {
    let folders = match listing {
        Some((listed_prefix, result)) if listed_prefix == current_prefix => result,
        _ => return rsx! { p { class: "secondary-text", "Loading folders…" } },
    };
    let folders = match folders {
        Ok(folders) => folders,
        Err(error) => return rsx! { p { class: "message failed error-detail", "{error}" } },
    };
    if folders.is_empty() {
        return rsx! { p { class: "secondary-text", "No folders inside this one." } };
    }

    let visible_folders: Vec<String> = folders
        .into_iter()
        .filter(|folder| {
            contains_ignoring_case(extract_folder_name(folder, &current_prefix), &folder_filter)
        })
        .collect();
    if visible_folders.is_empty() {
        return rsx! { p { class: "secondary-text", "No folders match this filter." } };
    }

    rsx! {
        div { class: "folder-list",
            for folder in visible_folders {
                button {
                    key: "{folder}",
                    r#type: "button",
                    class: "folder-row",
                    onclick: {
                        let folder = folder.clone();
                        move |_| on_open_folder.call(folder.clone())
                    },
                    Icon { kind: IconKind::Folder }
                    span { "{extract_folder_name(&folder, &current_prefix)}" }
                    Icon { kind: IconKind::ChevronRight }
                }
            }
        }
    }
}
