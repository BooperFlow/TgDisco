//! Уведомления рабочего стола по протоколу org.freedesktop.Notifications.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use anyhow::Result;
use futures_util::StreamExt;
use gtk::prelude::GtkWindowExt;
use parking_lot::Mutex;
use tauri::Manager;
use tokio::sync::OnceCell;
use zbus::zvariant::Value;
use zbus::{Connection, MatchRule, MessageStream, message::Type};

use super::{Card, Place, Ring};
use crate::core::Core;

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

struct Desktop {
    bus: Connection,
    /// Понимает ли рабочий стол разметку: тогда угловые скобки в тексте надо прятать.
    markup: bool,
}

static DESKTOP: OnceCell<Desktop> = OnceCell::const_new();
static RINGING: Mutex<Option<u32>> = Mutex::new(None);
static SHOWN: Mutex<Option<HashMap<Place, u32>>> = Mutex::new(None);

pub fn start(core: &Arc<Core>) {
    let core = Arc::downgrade(core);
    tauri::async_runtime::spawn(async move {
        if let Err(error) = listen(core).await {
            tracing::warn!("нажатия на уведомления: {error:#}");
        }
    });
}

async fn desktop() -> Result<&'static Desktop> {
    DESKTOP
        .get_or_try_init(|| async {
            let bus = Connection::session().await?;
            let answer =
                bus.call_method(Some(NAME), PATH, Some(NAME), "GetCapabilities", &()).await?;
            let abilities: Vec<String> = answer.body().deserialize()?;
            Ok(Desktop { bus, markup: abilities.iter().any(|name| name == "body-markup") })
        })
        .await
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

pub async fn show(card: &Card, alert: bool) -> Result<()> {
    let desktop = desktop().await?;
    let known = SHOWN.lock().as_ref().and_then(|shown| shown.get(&card.place()).copied());
    let body = if desktop.markup { escape(&card.body()) } else { card.body() };
    let picture = card.avatar.as_ref().map(|path| path.to_string_lossy().into_owned());
    let mut hints = HashMap::from([
        ("desktop-entry", Value::from("TgDisco")),
        ("category", Value::from("im.received")),
    ]);
    if let Some(picture) = &picture {
        hints.insert("image-path", Value::from(picture.as_str()));
    }
    if card.quiet || !alert {
        hints.insert("suppress-sound", Value::from(true));
    } else {
        hints.insert("sound-name", Value::from("message-new-instant"));
    }
    let actions = ["default", "Открыть", "read", "Прочитано"];
    let request = (
        "TgDisco",
        known.unwrap_or(0),
        "tgdisco",
        card.title.as_str(),
        body.as_str(),
        &actions[..],
        hints,
        -1i32,
    );
    let answer = desktop.bus.call_method(Some(NAME), PATH, Some(NAME), "Notify", &request).await?;
    let id: u32 = answer.body().deserialize()?;
    SHOWN.lock().get_or_insert_default().insert(card.place(), id);
    Ok(())
}

pub async fn hide(place: Place) -> Result<()> {
    let known = SHOWN.lock().as_mut().and_then(|shown| shown.remove(&place));
    if let Some(id) = known {
        let desktop = desktop().await?;
        // Человек мог закрыть его раньше нас — это не ошибка.
        let _ = desktop
            .bus
            .call_method(Some(NAME), PATH, Some(NAME), "CloseNotification", &(id,))
            .await;
    }
    Ok(())
}

/// Мелодию играет само приложение, поэтому уведомление беззвучное.
pub async fn ring(ring: Option<&Ring>) -> Result<()> {
    let known = RINGING.lock().take();
    let Some(ring) = ring else {
        let Some(id) = known else { return Ok(()) };
        let bus = &desktop().await?.bus;
        let _ = bus.call_method(Some(NAME), PATH, Some(NAME), "CloseNotification", &(id,)).await;
        return Ok(());
    };
    let desktop = desktop().await?;
    let picture = ring.avatar.as_ref().map(|path| path.to_string_lossy().into_owned());
    let mut hints = HashMap::from([
        ("desktop-entry", Value::from("TgDisco")),
        ("category", Value::from("call.incoming")),
        ("suppress-sound", Value::from(true)),
        // Срочные рабочий стол показывает и поверх «не беспокоить», и не убирает сам.
        ("urgency", Value::from(2_u8)),
    ]);
    if let Some(picture) = &picture {
        hints.insert("image-path", Value::from(picture.as_str()));
    }
    let request = (
        "TgDisco",
        known.unwrap_or(0),
        "tgdisco",
        ring.name.as_str(),
        ring.body(),
        &["default", "Открыть", "answer", "Ответить", "decline", "Отклонить"][..],
        hints,
        0i32,
    );
    let answer = desktop.bus.call_method(Some(NAME), PATH, Some(NAME), "Notify", &request).await?;
    *RINGING.lock() = Some(answer.body().deserialize()?);
    Ok(())
}

async fn listen(core: Weak<Core>) -> Result<()> {
    let bus = &desktop().await?.bus;
    let rule = MatchRule::builder().msg_type(Type::Signal).interface(NAME)?.build();
    let mut signals = MessageStream::for_match_rule(rule, bus, None).await?;
    // Wayland отдаёт окну фокус только по жетону, который приходит перед самим нажатием.
    let mut token = None;
    while let Some(signal) = signals.next().await {
        let signal = signal?;
        let member = signal.header().member().map(|name| name.to_string());
        match member.as_deref() {
            Some("ActivationToken") => {
                let (_, fresh): (u32, String) = signal.body().deserialize()?;
                token = Some(fresh);
            }
            Some("ActionInvoked") => {
                let (id, action): (u32, String) = signal.body().deserialize()?;
                if *RINGING.lock() == Some(id) {
                    let Some(core) = core.upgrade() else { return Ok(()) };
                    if action != "decline" {
                        focus(&core, token.take());
                    }
                    if action != "default" {
                        super::pressed(&core, action == "answer");
                    }
                    continue;
                }
                let Some(place) = place_of(id) else { continue };
                let Some(core) = core.upgrade() else { return Ok(()) };
                if action == "read" {
                    super::mark_read(&core, place, i32::MAX).await;
                } else {
                    focus(&core, token.take());
                    super::open(&core, place);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn place_of(id: u32) -> Option<Place> {
    let shown = SHOWN.lock();
    shown.as_ref()?.iter().find(|(_, known)| **known == id).map(|(place, _)| *place)
}

fn focus(core: &Core, token: Option<String>) {
    let Ok(app) = core.app() else { return };
    let Some(window) = app.get_webview_window("main") else { return };
    let _ = app.run_on_main_thread(move || {
        let _ = window.show();
        let _ = window.unminimize();
        if let (Some(token), Ok(window)) = (token, window.gtk_window()) {
            window.set_startup_id(&token);
        }
        let _ = window.set_focus();
    });
}

/// На компьютере приложение, пока запущено, и так остаётся на связи.
pub async fn stay_connected(_stay: bool, _notify: bool) {}

pub async fn background_allowed() -> Result<bool> {
    Ok(true)
}

pub async fn allow_background() -> Result<bool> {
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_in_messages_stays_text() {
        assert_eq!(escape("<b>1 & 2</b>"), "&lt;b&gt;1 &amp; 2&lt;/b&gt;");
    }
}
