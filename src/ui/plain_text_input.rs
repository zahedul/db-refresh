use dioxus::prelude::*;

/// Text field for technical values (bucket names, file filters): macOS must not
/// auto-capitalize, auto-correct or spell-check what the user types.
#[component]
pub fn PlainTextInput(
    value: Signal<String>,
    placeholder: String,
    /// Fires on every edit, after `value` is updated.
    on_edit: Option<EventHandler<()>>,
    /// Fires when Enter is pressed in the field.
    on_enter: Option<EventHandler<()>>,
    #[props(default)] should_focus_on_mount: bool,
    #[props(default)] is_monospace: bool,
) -> Element {
    rsx! {
        input {
            r#type: "text",
            class: if is_monospace { "mono" },
            onkeydown: move |event| {
                if let (Key::Enter, Some(handler)) = (event.key(), on_enter) {
                    handler.call(());
                }
            },
            onmounted: move |event| async move {
                if should_focus_on_mount {
                    // Focus failing only means the user has to click the field.
                    let _ = event.set_focus(true).await;
                }
            },
            placeholder,
            value: "{value}",
            spellcheck: "false",
            autocomplete: "off",
            "autocapitalize": "off",
            "autocorrect": "off",
            oninput: move |event| {
                value.set(event.value());
                if let Some(handler) = on_edit {
                    handler.call(());
                }
            },
        }
    }
}
