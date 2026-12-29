use dioxus::prelude::*;

/// Dialog over the dimmed page. Escape calls `on_close`; Enter in a field submits it.
/// A click outside does not close it, so a half-filled form is never lost by accident.
#[component]
pub fn Modal(
    title: String,
    /// Gives the title bar the colour reserved for databases on other machines.
    #[props(default)]
    is_remote: bool,
    #[props(default)] is_wide: bool,
    /// Off when a field inside takes the focus instead.
    #[props(default = true)]
    should_focus_on_mount: bool,
    on_close: EventHandler<()>,
    on_submit: EventHandler<()>,
    /// Fires when any field changes.
    on_edit: Option<EventHandler<()>>,
    /// Why something failed. Stays visible however far the content is scrolled.
    #[props(default)]
    error: Option<String>,
    footer: Element,
    children: Element,
) -> Element {
    rsx! {
        div {
            class: "modal-backdrop",
            tabindex: "-1",
            onkeydown: move |event| {
                if event.key() == Key::Escape {
                    on_close.call(());
                }
            },
            form {
                class: "modal",
                class: if is_wide { "wide" },
                role: "dialog",
                tabindex: "-1",
                "aria-modal": "true",
                "aria-labelledby": "modal-title",
                "novalidate": "true",
                onmounted: move |event| async move {
                    if should_focus_on_mount {
                        // Without focus, Escape needs a click in the dialog first.
                        let _ = event.set_focus(true).await;
                    }
                },
                oninput: move |_| {
                    if let Some(handler) = on_edit {
                        handler.call(());
                    }
                },
                onsubmit: move |event| {
                    event.prevent_default();
                    on_submit.call(());
                },
                h2 { id: "modal-title", class: "modal-title", class: if is_remote { "remote" }, "{title}" }
                div { class: "modal-body", {children} }
                if let Some(error) = error {
                    p { class: "message failed modal-message", role: "alert", "{error}" }
                }
                div { class: "modal-footer", {footer} }
            }
        }
    }
}

/// A labelled form field; clicking the label focuses the input inside.
#[component]
pub fn Field(
    label: String,
    #[props(default)] hint: Option<String>,
    #[props(default)] is_large: bool,
    children: Element,
) -> Element {
    rsx! {
        label { class: "field", class: if is_large { "large" },
            span { "{label}" }
            {children}
            if let Some(hint) = hint {
                span { class: "secondary-text", "{hint}" }
            }
        }
    }
}
