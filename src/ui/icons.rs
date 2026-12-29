use dioxus::prelude::*;

use crate::constants::{ICON_SIZE, ICON_VIEW_BOX};

/// The app's one icon set: outlines drawn with the text colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconKind {
    Database,
    Folder,
    ChevronDown,
    ChevronRight,
    Check,
}

impl IconKind {
    fn path(self) -> &'static str {
        match self {
            Self::Database => {
                "M3 3.6c0-1.1 2.2-2 5-2s5 .9 5 2-2.2 2-5 2-5-.9-5-2v8.8c0 1.1 2.2 2 5 2s5-.9 5-2V3.6M3 8c0 1.1 2.2 2 5 2s5-.9 5-2"
            }
            Self::Folder => {
                "M1.8 4.2a1.2 1.2 0 0 1 1.2-1.2h3l1.6 1.8H13a1.2 1.2 0 0 1 1.2 1.2v5.8A1.2 1.2 0 0 1 13 13H3a1.2 1.2 0 0 1-1.2-1.2Z"
            }
            Self::ChevronDown => "m4 6.2 4 4 4-4",
            Self::ChevronRight => "m6.2 4 4 4-4 4",
            Self::Check => "m3.5 8.4 3 3 6-6.8",
        }
    }
}

/// Decorative: the text next to it carries the meaning, so screen readers skip it.
#[component]
pub fn Icon(kind: IconKind) -> Element {
    rsx! {
        svg {
            class: "icon",
            view_box: ICON_VIEW_BOX,
            width: ICON_SIZE,
            height: ICON_SIZE,
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.5",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            path { d: kind.path() }
        }
    }
}
