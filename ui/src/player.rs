//! Проигрыватель Android: звук играет сама система, а здесь только кнопки к нему.

use leptos::prelude::*;
use serde_json::json;
use tgd_shared::{Attachment, AttachmentKind, Message, PlayerState, Track};

use crate::media::clock;
use crate::state::{App, app};
use crate::widgets::{Glyph, Icon, IconButton};

/// На Android звук и видео идут мимо страницы: так они живут в фоне и в шторке.
pub fn native(app: App) -> bool {
    app.platform.with_untracked(|platform| platform.mobile)
}

fn track(message: &Message, kind: AttachmentKind) -> Option<Track> {
    let attachment = message.attachment.as_ref().filter(|a| a.kind == kind)?;
    let voice = kind == AttachmentKind::Voice;
    Some(Track {
        key: attachment.key.clone(),
        title: if voice {
            "Голосовое сообщение".into()
        } else {
            attachment.name.clone()
        },
        artist: message.author.name.clone(),
        unheard: attachment.unheard && !message.outgoing,
    })
}

/// Это сообщение и всё такое же после него: голосовые идут подряд, песни — одна за другой.
fn queue(messages: &[Message], id: i32, kind: AttachmentKind) -> Vec<Track> {
    messages.iter().filter(|m| m.id >= id).filter_map(|m| track(m, kind)).collect()
}

pub fn play(app: App, id: i32, kind: AttachmentKind, speed: f64) {
    let tracks = app.messages.with_untracked(|messages| queue(messages, id, kind));
    app.act("player_play", json!({ "tracks": tracks, "speed": speed }));
}

/// Видео в отдельном окне: там жесты, поворот и окошко поверх других приложений.
pub fn watch(app: App, id: i32, attachment: &Attachment) {
    let title = app.messages.with_untracked(|messages| {
        messages.iter().find(|m| m.id == id).map(|m| m.author.name.clone())
    });
    let args = json!({
        "key": attachment.key,
        "title": title.unwrap_or_default(),
        "name": attachment.name,
    });
    app.act("player_video", args);
}

pub fn control(app: App, action: &str, value: f64) {
    app.act("player_control", json!({ "action": action, "value": value }));
}

/// Полоска над чатом: что играет, даже если само сообщение давно пролистали.
#[component]
pub fn PlayerBar() -> impl IntoView {
    let app = app();
    let field = move |read: fn(&PlayerState) -> String| {
        app.player.with(|player| player.as_ref().map(read).unwrap_or_default())
    };
    let playing = Memo::new(move |_| app.player.with(|p| p.as_ref().is_some_and(|p| p.playing)));
    let part = move || {
        app.player.with(|p| {
            p.as_ref().filter(|p| p.length > 0.0).map_or(0.0, |p| p.position / p.length * 100.0)
        })
    };
    view! {
        <Show when=move || app.player.with(Option::is_some)>
            <div class="player-strip">
                <button
                    class="icon-button"
                    aria-label=move || if playing.get() { "Пауза" } else { "Слушать" }
                    on:click=move |_| control(app, "toggle", 0.0)
                >
                    {move || view! {
                        <Glyph icon=if playing.get() { Icon::Pause } else { Icon::Play } />
                    }}
                </button>
                <span class="player-title">
                    <strong>{move || field(|p| p.title.clone())}</strong>
                    <small>{move || field(|p| p.artist.clone())}</small>
                </span>
                <small>{move || field(|p| clock(p.position))}</small>
                <IconButton icon=Icon::Close label="Закрыть проигрыватель" on_press=move || {
                    control(app, "stop", 0.0);
                } />
                <i style=move || format!("width:{}%", part())></i>
            </div>
        </Show>
    }
}
