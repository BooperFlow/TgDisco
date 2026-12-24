//! Горячие клавиши внутри окна: там, где система не даёт глобальных.

use leptos::ev;
use leptos::prelude::*;
use serde_json::json;
use web_sys::KeyboardEvent;

use crate::state::App;

/// Сочетание в виде `Ctrl+Shift+M`; `None`, пока нажаты одни модификаторы.
pub fn combination(event: &KeyboardEvent) -> Option<String> {
    let key = key_name(&event.code())?;
    let mut parts = Vec::new();
    for (held, name) in [
        (event.ctrl_key(), "Ctrl"),
        (event.alt_key(), "Alt"),
        (event.shift_key(), "Shift"),
        (event.meta_key(), "Super"),
    ] {
        if held {
            parts.push(name.to_owned());
        }
    }
    parts.push(key);
    Some(parts.join("+"))
}

fn key_name(code: &str) -> Option<String> {
    const MODIFIERS: [&str; 5] = ["Control", "Shift", "Alt", "Meta", "OS"];
    if code.is_empty() || MODIFIERS.iter().any(|name| code.starts_with(name)) {
        return None;
    }
    let short = code.strip_prefix("Key").or_else(|| code.strip_prefix("Digit"));
    Some(short.unwrap_or(code).to_owned())
}

/// Сравнивает без учёта порядка модификаторов.
fn same(left: &str, right: &str) -> bool {
    let parts = |text: &str| {
        let mut parts: Vec<String> = text.split('+').map(|p| p.trim().to_lowercase()).collect();
        parts.sort();
        parts
    };
    !left.is_empty() && parts(left) == parts(right)
}

pub fn listen(app: App) {
    let _ = window_event_listener(ev::keydown, move |event| {
        if app.platform.with_untracked(|p| p.global_hotkeys) || event.repeat() {
            return;
        }
        let Some(pressed) = combination(&event) else { return };
        let settings = app.settings.get_untracked();
        let voice = app.voice.get_untracked();
        if same(&settings.hotkeys.mute, &pressed) {
            app.act("set_muted", json!({ "muted": !voice.muted }));
        } else if same(&settings.hotkeys.deafen, &pressed) {
            app.act("set_deafened", json!({ "deafened": !voice.deafened }));
        } else if same(&settings.hotkeys.overlay, &pressed) {
            app.change(|s| s.overlay.enabled = !s.overlay.enabled);
        } else if same(&settings.hotkeys.leave, &pressed) {
            app.act("leave_voice", json!({}));
        } else if same(&settings.hotkeys.push_to_talk, &pressed) {
            app.act("talk", json!({ "pressed": true }));
        } else {
            return;
        }
        event.prevent_default();
    });
    let _ = window_event_listener(ev::keyup, move |event| {
        let talk = app.settings.with_untracked(|s| s.hotkeys.push_to_talk.clone());
        // Модификаторы к этому моменту могли отпустить раньше основной клавиши.
        let released = key_name(&event.code());
        let main = talk.rsplit('+').next().unwrap_or_default();
        let ours = released.is_some_and(|key| key.eq_ignore_ascii_case(main));
        if ours && !app.platform.with_untracked(|p| p.global_hotkeys) {
            app.act("talk", json!({ "pressed": false }));
        }
    });
}

/// Системная кнопка «назад» Android: закрывает верхнее, что открыто, а с пустого экрана
/// приложение сворачивает уже система. Событие шлёт `MainActivity.kt`.
pub fn listen_back(app: App) {
    let _ = window_event_listener_untyped("tgd-back", move |event| {
        if app.close_menu() {
            // Больше ничего закрывать не нужно.
        } else if app.dialog.with_untracked(Option::is_some) {
            app.dialog.set(None);
        } else if app.panel.with_untracked(Option::is_some) {
            app.panel.set(None);
        } else if app.detail_open.get_untracked() {
            app.detail_open.set(false);
        } else {
            return;
        }
        event.prevent_default();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combinations_ignore_order_and_case() {
        assert!(same("Ctrl+Shift+M", "shift+ctrl+m"));
        assert!(!same("Ctrl+M", "Ctrl+Shift+M"));
        assert!(!same("", ""));
        assert_eq!(key_name("KeyM").as_deref(), Some("M"));
        assert_eq!(key_name("F5").as_deref(), Some("F5"));
        assert_eq!(key_name("ShiftLeft"), None);
    }
}
