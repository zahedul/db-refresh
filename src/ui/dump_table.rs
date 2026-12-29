//! The table of backups on the database pages and in Browse S3.

use std::path::PathBuf;

use dioxus::prelude::*;

use crate::aws::s3::DumpFile;
use crate::constants::{DUMP_FILES_PER_PAGE, LOADING_ROW_WIDTHS};
use crate::format::{
    format_backup_time, format_count, format_relative_age, format_size, read_current_epoch_secs,
};
use crate::local_copies::find_local_copy;
use crate::local_files::{LocalDump, reveal_in_finder};
use crate::settings::Settings;
use crate::ui::app_context::use_app_context;
use crate::ui::restore::dump_plan::{DumpChoice, S3Dump};
use crate::ui::state::is_file_listed;

/// One line of the table, whichever place the dump comes from.
#[derive(Clone, Debug, PartialEq)]
pub struct DumpRow {
    /// Unique within a table: the S3 key or the local path.
    pub id: String,
    pub label: String,
    pub backed_up_epoch_secs: Option<i64>,
    pub size_bytes: u64,
    pub color_class: &'static str,
    pub dump: DumpChoice,
    /// Where the dump is, or would be saved, on this Mac.
    pub local_path: PathBuf,
    pub is_on_this_mac: bool,
}

impl DumpRow {
    pub fn for_s3(
        settings: &Settings,
        dump: S3Dump,
        label: String,
        dump_group: &str,
        color_class: &'static str,
    ) -> Self {
        let copy = find_local_copy(settings, &dump.bucket, &dump.file, dump_group);
        let DumpFile {
            key,
            size_bytes,
            last_modified_epoch_secs,
        } = dump.file.clone();
        Self {
            id: key,
            label,
            backed_up_epoch_secs: last_modified_epoch_secs,
            size_bytes,
            color_class,
            dump: DumpChoice::S3(dump),
            local_path: copy.path,
            is_on_this_mac: copy.is_complete,
        }
    }

    pub fn for_local(dump: LocalDump, color_class: &'static str) -> Self {
        Self {
            id: dump.path.display().to_string(),
            label: dump.file_name.clone(),
            backed_up_epoch_secs: dump.modified_epoch_secs,
            size_bytes: dump.size_bytes,
            color_class,
            local_path: dump.path.clone(),
            is_on_this_mac: true,
            dump: DumpChoice::Local(dump),
        }
    }
}

/// Callers must key it by what it lists, so the number of shown rows starts over.
#[component]
pub fn DumpTable(
    rows: Vec<DumpRow>,
    restore_label: String,
    on_restore: EventHandler<DumpChoice>,
    on_download: EventHandler<DumpChoice>,
) -> Element {
    let mut shown_limit = use_signal(|| DUMP_FILES_PER_PAGE);
    let total_count = rows.len();
    let shown_count = shown_limit().min(total_count);
    let next_count = (total_count - shown_count).min(DUMP_FILES_PER_PAGE);

    rsx! {
        div { class: "table-scroll",
            table { class: "table dumps",
                thead {
                    tr {
                        th { scope: "col", "Backed up (UTC)" }
                        th { scope: "col", "File" }
                        th { scope: "col", "Size" }
                        th { scope: "col", span { class: "visually-hidden", "Actions" } }
                    }
                }
                tbody {
                    for row in rows.into_iter().take(shown_count) {
                        DumpTableRow {
                            key: "{row.id}",
                            row,
                            restore_label: restore_label.clone(),
                            on_restore,
                            on_download,
                        }
                    }
                }
            }
        }
        if next_count > 0 {
            div { class: "table-more",
                button {
                    r#type: "button",
                    class: "button",
                    onclick: move |_| shown_limit += DUMP_FILES_PER_PAGE,
                    "Show {next_count} more"
                }
                span { class: "secondary-text",
                    "Showing {format_count(shown_count)} of {format_count(total_count)}"
                }
            }
        }
    }
}

#[component]
fn DumpTableRow(
    row: DumpRow,
    restore_label: String,
    on_restore: EventHandler<DumpChoice>,
    on_download: EventHandler<DumpChoice>,
) -> Element {
    let app = use_app_context();
    let now = read_current_epoch_secs();
    let is_in_use = is_file_listed(&app.files_in_use.read(), &row.local_path);
    let is_s3_row = matches!(row.dump, DumpChoice::S3(_));

    rsx! {
        tr {
            th { scope: "row", class: "edge {row.color_class}",
                if let Some(backed_up) = row.backed_up_epoch_secs {
                    "{format_backup_time(backed_up, now)} "
                    span { class: "secondary-text", "{format_relative_age(backed_up, now)}" }
                } else {
                    span { class: "secondary-text", "Unknown" }
                }
            }
            td { class: "mono file", "{row.label}" }
            td { "{format_size(row.size_bytes)}" }
            td {
                div { class: "row-actions",
                    if is_s3_row && row.is_on_this_mac {
                        button {
                            r#type: "button",
                            class: "pill good",
                            title: "Show in Finder",
                            onclick: {
                                let local_path = row.local_path.clone();
                                move |_| reveal_in_finder(&local_path)
                            },
                            "On this Mac"
                        }
                    } else if is_s3_row && is_in_use {
                        span { class: "secondary-text", "Downloading…" }
                    } else if is_s3_row {
                        button {
                            r#type: "button",
                            class: "button plain",
                            onclick: {
                                let dump = row.dump.clone();
                                move |_| on_download.call(dump.clone())
                            },
                            "Download"
                        }
                    }
                    button {
                        r#type: "button",
                        class: "button accented",
                        disabled: is_in_use || !(app.is_restore_possible)(),
                        onclick: move |_| on_restore.call(row.dump.clone()),
                        "{restore_label}"
                    }
                }
            }
        }
    }
}

/// Keeps the table's place while S3 is searched, so nothing jumps when rows arrive.
#[component]
pub fn LoadingRows() -> Element {
    rsx! {
        div { class: "loading",
            div { class: "loading-text", role: "status",
                "Looking for backups. A large bucket can take a few seconds."
            }
            for (date_width , file_width) in LOADING_ROW_WIDTHS {
                div { key: "{date_width}", class: "loading-row", "aria-hidden": "true",
                    span { width: "{date_width}%" }
                    span { width: "{file_width}%" }
                    span { class: "loading-size" }
                }
            }
        }
    }
}
