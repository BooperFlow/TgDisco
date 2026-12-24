//! Уведомления центра уведомлений Windows.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, Weak};

use anyhow::Result;
use parking_lot::Mutex;
use tauri::Manager;
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::core::HSTRING;

use super::{Card, Place};
use crate::core::Core;

/// Под этим именем установщик записывает ярлык; по нему Windows узнаёт приложение.
const APP: &str = "app.tgdisco";
const GROUP: &str = "messages";

static CORE: OnceLock<Weak<Core>> = OnceLock::new();
/// Уведомление живёт, пока жив объект: иначе нажатие на него до нас не дойдёт.
static SHOWN: Mutex<Option<HashMap<Place, ToastNotification>>> = Mutex::new(None);

pub fn start(core: &Arc<Core>) {
    let _ = CORE.set(Arc::downgrade(core));
}

fn escape(text: &str) -> String {
    // Управляющие символы в XML запрещены, и из-за них Windows отвергла бы всё уведомление.
    text.chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn describe(card: &Card, alert: bool) -> String {
    let picture = card.avatar.as_ref().map(|path| {
        let path = escape(&path.to_string_lossy());
        format!(r#"<image placement="appLogoOverride" hint-crop="circle" src="{path}"/>"#)
    });
    let sound = match card.quiet || !alert {
        true => r#"<audio silent="true"/>"#,
        false => r#"<audio src="ms-winsoundevent:Notification.IM"/>"#,
    };
    format!(
        concat!(
            r#"<toast><visual><binding template="ToastGeneric">"#,
            "<text>{}</text><text>{}</text>{}</binding></visual>{}</toast>"
        ),
        escape(&card.title),
        escape(&card.body()),
        picture.unwrap_or_default(),
        sound,
    )
}

fn tag((chat, topic): Place) -> HSTRING {
    HSTRING::from(format!("{chat}/{}", topic.unwrap_or(0)))
}

fn post(app: &str, card: &Card, alert: bool) -> windows::core::Result<ToastNotification> {
    let document = XmlDocument::new()?;
    document.LoadXml(&HSTRING::from(describe(card, alert)))?;
    let toast = ToastNotification::CreateToastNotification(&document)?;
    toast.SetTag(&tag(card.place()))?;
    toast.SetGroup(&HSTRING::from(GROUP))?;
    // Прочли часть сообщений — обновляем молча, не всплывая поверх окон.
    toast.SetSuppressPopup(!alert)?;
    let place = card.place();
    toast.Activated(&TypedEventHandler::new(move |_, _| {
        if let Some(core) = CORE.get().and_then(Weak::upgrade) {
            focus(&core);
            super::open(&core, place);
        }
        Ok(())
    }))?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app))?.Show(&toast)?;
    Ok(toast)
}

pub async fn show(card: &Card, alert: bool) -> Result<()> {
    let toast = post(APP, card, alert)?;
    SHOWN.lock().get_or_insert_default().insert(card.place(), toast);
    Ok(())
}

pub async fn hide(place: Place) -> Result<()> {
    let known = SHOWN.lock().as_mut().and_then(|shown| shown.remove(&place));
    if known.is_some() {
        ToastNotificationManager::History()?.RemoveGroupedTagWithId(
            &tag(place),
            &HSTRING::from(GROUP),
            &HSTRING::from(APP),
        )?;
    }
    Ok(())
}

fn focus(core: &Core) {
    let Ok(app) = core.app() else { return };
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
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
    use crate::notify::Line;

    #[test]
    fn hostile_text_keeps_the_markup_valid() {
        let text = "<audio src=\"x\"/> & \u{1}\nвторая строка";
        let line =
            Line { id: 1, author: "«Аня»".into(), text: text.into(), date: 0, avatar: None };
        let card = Card {
            chat: -5,
            topic: Some(7),
            title: "</text>".into(),
            group: true,
            lines: vec![line],
            avatar: Some("C:\\Users\\a & b\\avatar".into()),
            quiet: false,
        };
        let document = XmlDocument::new().unwrap();
        document.LoadXml(&HSTRING::from(describe(&card, true))).unwrap();
        let texts = document.GetElementsByTagName(&HSTRING::from("text")).unwrap();
        assert_eq!(texts.Length().unwrap(), 2);
        assert_eq!(texts.Item(0).unwrap().InnerText().unwrap(), "</text>");
        let sounds = document.GetElementsByTagName(&HSTRING::from("audio")).unwrap();
        assert_eq!(sounds.Length().unwrap(), 1, "звук только наш");
    }
}
