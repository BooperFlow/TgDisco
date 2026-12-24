//! Горячие клавиши, которые работают поверх любых окон.

use std::str::FromStr;
use std::sync::Arc;

use tauri::AppHandle;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use tgd_shared::Hotkeys;

use crate::core::Core;

/// Wayland не даёт перехватывать клавиши чужих окон — там они работают только в нашем.
pub fn available() -> bool {
    !cfg!(target_os = "linux")
        || (std::env::var_os("WAYLAND_DISPLAY").is_none() && std::env::var_os("DISPLAY").is_some())
}

#[derive(Clone, Copy)]
enum Action {
    Mute,
    Deafen,
    Talk,
    Overlay,
    Leave,
}

/// Переназначает клавиши; возвращает те, что занять не удалось.
pub fn apply(app: &AppHandle, core: &Arc<Core>, keys: &Hotkeys) -> Vec<String> {
    if !available() {
        return Vec::new();
    }
    let shortcuts = app.global_shortcut();
    if let Err(error) = shortcuts.unregister_all() {
        tracing::warn!("горячие клавиши: {error}");
    }
    let wanted = [
        (&keys.mute, Action::Mute),
        (&keys.deafen, Action::Deafen),
        (&keys.push_to_talk, Action::Talk),
        (&keys.overlay, Action::Overlay),
        (&keys.leave, Action::Leave),
    ];
    let mut failed = Vec::new();
    for (keys, action) in wanted.into_iter().filter(|(keys, _)| !keys.is_empty()) {
        let core = core.clone();
        let registered = Shortcut::from_str(keys).map_err(anyhow::Error::from).and_then(|key| {
            Ok(shortcuts.on_shortcut(key, move |_, _, event| {
                run(&core, action, event.state == ShortcutState::Pressed);
            })?)
        });
        if let Err(error) = registered {
            tracing::warn!("горячая клавиша {keys}: {error:#}");
            failed.push(keys.clone());
        }
    }
    failed
}

fn run(core: &Arc<Core>, action: Action, pressed: bool) {
    if let Action::Talk = action {
        return core.voice.audio.set_talking(pressed);
    }
    if !pressed {
        return;
    }
    let core = core.clone();
    tauri::async_runtime::spawn(async move {
        let state = core.voice.state();
        let result = match action {
            Action::Mute => core.voice.set_muted(!state.muted).await,
            Action::Deafen => core.voice.set_deafened(!state.deafened).await,
            Action::Overlay => core.toggle_overlay().await,
            Action::Leave => {
                core.voice.leave().await;
                Ok(())
            }
            Action::Talk => Ok(()),
        };
        if let Err(error) = result {
            core.notice(true, tgd_telegram::explain(&error));
        }
    });
}
