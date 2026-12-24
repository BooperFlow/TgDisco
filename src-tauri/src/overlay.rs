//! Окошко поверх игр: на компьютере — отдельное прозрачное окно, на Android — системный слой.

#[cfg(not(target_os = "android"))]
pub use desktop::*;

/// Держит ли система наше окно поверх остальных. Wayland этого не позволяет, XWayland — да.
pub fn stays_on_top() -> bool {
    if !cfg!(target_os = "linux") {
        return true;
    }
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    !wayland || std::env::var("GDK_BACKEND").is_ok_and(|backend| backend.starts_with("x11"))
}

/// Вызывается первым делом в `main`: GTK выбирает бэкенд один раз при запуске.
#[cfg(target_os = "linux")]
pub fn prepare(enabled: bool) {
    let possible =
        std::env::var_os("DISPLAY").is_some() && std::env::var_os("GDK_BACKEND").is_none();
    if enabled && possible && !stays_on_top() {
        // Wayland остаётся запасным: без XWayland приложение должно запуститься как обычно.
        // SAFETY: других потоков ещё нет.
        unsafe {
            std::env::set_var("GDK_BACKEND", "x11,wayland");
            // Без этого WebKitGTK под XWayland на части систем рисует пустое серое окно.
            if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
                std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
            }
        }
    }
}

#[cfg(not(target_os = "android"))]
mod desktop {
    use anyhow::Result;
    use tauri::{AppHandle, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};
    use tgd_shared::OverlaySettings;

    pub const LABEL: &str = "overlay";
    const WIDTH: f64 = 260.0;
    const HEIGHT: f64 = 420.0;
    const MARGIN: f64 = 16.0;

    /// Приводит окно в соответствие с настройками. Прозрачность рисует сам интерфейс.
    pub fn apply(app: &AppHandle, settings: &OverlaySettings) -> Result<()> {
        let existing = app.get_webview_window(LABEL);
        if !settings.enabled {
            if let Some(window) = existing {
                window.destroy()?;
            }
            return Ok(());
        }
        let window = match existing {
            Some(window) => window,
            None => WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html".into()))
                .title("TgDisco — оверлей")
                .inner_size(WIDTH, HEIGHT)
                .transparent(true)
                .decorations(false)
                .shadow(false)
                .always_on_top(true)
                .visible_on_all_workspaces(true)
                .skip_taskbar(true)
                .resizable(false)
                .focused(false)
                .focusable(false)
                .build()?,
        };
        // Клики проходят насквозь — в игру.
        window.set_ignore_cursor_events(true)?;
        let monitor = match window.primary_monitor()? {
            Some(monitor) => Some(monitor),
            None => window.available_monitors()?.into_iter().next(),
        };
        if let Some(monitor) = monitor {
            let pixels = |value: f64| (value * monitor.scale_factor()) as i32;
            let screen = (monitor.size().width as i32, monitor.size().height as i32);
            let (x, y) =
                settings.corner.place(screen, (pixels(WIDTH), pixels(HEIGHT)), pixels(MARGIN));
            let origin = monitor.position();
            window.set_position(PhysicalPosition::new(origin.x + x, origin.y + y))?;
        }
        Ok(())
    }
}
