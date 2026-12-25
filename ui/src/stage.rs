//! Сцена голосового канала: люди, камеры и стримы.

use std::time::Duration;

use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{Value, json};
use tgd_shared::{VideoSources, VoiceParticipant, VoiceStatus};
use wasm_bindgen::JsCast;

use crate::api;
use crate::calls::{Controls, status as status_text};
use crate::chat::{BackButton, PluginPanels};
use crate::sound::PersonVolume;
use crate::state::{App, Dialog, Target, app};
use crate::widgets::{Glyph, Icon, IconButton, Popover, UserAvatar, Video};

pub fn toggle_camera(app: App) {
    if app.voice.with_untracked(|v| v.camera) {
        return app.act("set_camera", json!({ "device": null }));
    }
    app.fetch("video_sources", json!({}), move |sources: VideoSources| {
        match sources.cameras.as_slice() {
            [] => {
                let problem = sources.problem.unwrap_or_else(|| "Камера не найдена".into());
                app.toast(true, problem);
            }
            [only] => app.act("set_camera", json!({ "device": only.id })),
            _ => app.dialog.set(Some(Dialog::Cameras(sources.cameras))),
        }
    });
}

pub fn toggle_stream(app: App) {
    if app.voice.with_untracked(|v| v.screen) {
        app.act("stop_screen", json!({}));
    } else {
        app.dialog.set(Some(Dialog::Stream));
    }
}

/// Одна плитка на сцене.
#[derive(Clone, PartialEq)]
struct Tile {
    person: VoiceParticipant,
    kind: TileKind,
}

#[derive(Clone, PartialEq)]
enum TileKind {
    Person,
    Camera(String),
    Stream(String),
}

impl Tile {
    fn key(&self) -> String {
        match &self.kind {
            TileKind::Person => format!("p{}", self.person.user.id),
            TileKind::Camera(key) => format!("c{}/{key}", self.person.user.id),
            TileKind::Stream(key) => format!("s{}/{key}", self.person.user.id),
        }
    }
}

fn tiles(app: App) -> Vec<Tile> {
    let voice = app.voice.get();
    let mut tiles = Vec::new();
    for person in voice.participants {
        // Свои кадры берём прямо с захвата, а не по кругу через сервер.
        let (camera, screen) = if person.me {
            (voice.camera.then(|| "own-camera".into()), voice.screen.then(|| "own-screen".into()))
        } else {
            let live = |stream: &Option<tgd_shared::VideoStream>| {
                stream.as_ref().filter(|s| !s.paused).map(|s| s.endpoint.clone())
            };
            (live(&person.camera), live(&person.screen))
        };
        if let Some(screen) = screen {
            tiles.insert(0, Tile { person: person.clone(), kind: TileKind::Stream(screen) });
        }
        let kind = camera.map_or(TileKind::Person, TileKind::Camera);
        tiles.push(Tile { person, kind });
    }
    tiles
}

#[component]
pub fn Stage() -> impl IntoView {
    let app = app();
    let focused = RwSignal::new(None::<String>);
    let tiles = Memo::new(move |_| tiles(app));
    let status = Memo::new(move |_| app.voice.with(|v| v.status));
    let direct = Memo::new(move |_| app.voice.with(|v| v.direct.is_some()));
    let emojis = Memo::new(move |_| {
        app.voice.with(|v| v.direct.as_ref().map(|d| d.emojis.clone())).filter(|e| !e.is_empty())
    });
    view! {
        <header class="main-title">
            <BackButton />
            {move || view! { <Glyph icon=if direct.get() { Icon::Call } else { Icon::Speaker } /> }}
            <strong>{move || app.voice.with(|v| v.channel_name.clone())}</strong>
            {move || emojis.get().map(|emojis| view! {
                <span
                    class="call-key"
                    title="Если у собеседника те же четыре эмодзи, разговор никто не подслушивает"
                >{emojis}</span>
            })}
            <span class="spacer"></span>
            <PluginPanels />
        </header>
        <div class="stage" class:focus=move || {
            // Увеличенная трансляция могла закончиться.
            focused.get().is_some_and(|key| tiles.with(|t| t.iter().any(|t| t.key() == key)))
        }>
            <Show when=move || matches!(status.get(), VoiceStatus::Calling | VoiceStatus::Connecting)>
                <div class="empty"><div class="spinner"></div>{move || match direct.get() {
                    true => app.voice.with(status_text),
                    false => "Подключаемся к голосовому каналу",
                }}</div>
            </Show>
            <Show when=move || app.voice.with(|v| v.muted_by_admin)>
                <p class="stage-note">"Администратор пока не дал вам слово: вы только слушаете."</p>
            </Show>
            <div class="tiles">
                <For each=move || tiles.get() key=Tile::key let:tile>
                    <TileView tile focused />
                </For>
            </div>
        </div>
        <Controls />
    }
}

#[component]
fn TileView(tile: Tile, focused: RwSignal<Option<String>>) -> impl IntoView {
    let app = app();
    let key = StoredValue::new(tile.key());
    let Tile { person, kind } = tile;
    let user = person.user.clone();
    let id = user.id;
    let me = person.me;
    let stream = matches!(kind, TileKind::Stream(_));
    let volume = RwSignal::new(false);
    let video = !matches!(kind, TileKind::Person);
    // Плитка живёт дольше, чем «микрофон выключен»: полный экран от этого закрываться не должен.
    let muted = Memo::new(move |_| {
        app.voice.with(|v| v.participants.iter().any(|p| p.user.id == id && p.muted))
    });
    // Чужой стрим тяжёлый, поэтому начинается только по желанию.
    let watching = RwSignal::new(!stream);
    let frame = NodeRef::<html::Div>::new();
    let full = RwSignal::new(false);
    let idle = RwSignal::new(false);
    let moves = StoredValue::new(0_u32);
    // Кнопки поверх видео прячутся, если мышь или палец не двигались.
    let wake = move || {
        idle.set(false);
        moves.update_value(|n| *n += 1);
        let now = moves.get_value();
        set_timeout(
            move || {
                if moves.try_get_value() == Some(now) && !volume.get_untracked() {
                    idle.try_set(true);
                }
            },
            Duration::from_millis(2500),
        );
    };
    let toggle_full = move || {
        watching.set(true);
        full.update(|full| *full = !*full);
        wake();
    };
    Effect::new(move |was: Option<bool>| {
        let on = full.get();
        if was.unwrap_or(false) != on {
            // Широкое видео на телефоне удобнее смотреть, повернув его набок.
            let canvas = frame.get_untracked().and_then(|f| f.query_selector("canvas").ok()?);
            let canvas = canvas.and_then(|c| c.dyn_into::<web_sys::HtmlCanvasElement>().ok());
            let wide = canvas.is_none_or(|c| c.width() >= c.height());
            app.act("set_fullscreen", json!({ "on": on, "wide": wide }));
        }
        on
    });
    // «Назад» и Esc возвращают из полного экрана; открытая поверх громкость закрывается раньше.
    Effect::new(move |_| {
        if full.get() && app.menu.get().is_none() {
            app.menu.set(Some(full));
        }
    });
    on_cleanup(move || {
        if full.try_get_untracked() == Some(true) {
            app.act("set_fullscreen", json!({ "on": false, "wide": false }));
        }
        if app.menu.try_get_untracked().flatten() == Some(full) {
            app.menu.try_set(None);
        }
    });
    let enlarge = move || {
        let key = key.get_value();
        focused.update(|f| *f = if f.as_ref() == Some(&key) { None } else { Some(key) });
    };
    let clicked = user.clone();
    let picture = match kind {
        TileKind::Person => view! { <UserAvatar user=user.clone() /> }.into_any(),
        TileKind::Stream(endpoint) | TileKind::Camera(endpoint) if !me => {
            view! { <Watched endpoint watching /> }.into_any()
        }
        TileKind::Camera(own) | TileKind::Stream(own) => view! { <Video key=own /> }.into_any(),
    };
    view! {
        <div
            node_ref=frame
            class="tile menu-anchor"
            class:full=full
            class:idle=idle
            class:stream=stream
            class:mirror=me && !stream
            class:focused=move || focused.get().is_some_and(|f| f == key.get_value())
            class:speaking=move || !stream && app.speaking.with(|s| s.contains(&id))
            on:mousemove=move |_| {
                if full.get_untracked() {
                    wake();
                }
            }
            on:dblclick=move |_| {
                if video {
                    toggle_full();
                } else {
                    app.dialog.set(Some(Dialog::Profile(id)));
                }
            }
            on:contextmenu=move |event| {
                let group = app.voice.with_untracked(|v| v.server_id);
                app.show_menu(&event, Target::Person { user: clicked.clone(), group });
            }
        >
            {picture}
            <footer>
                <Show when=move || muted.get() && !stream><Glyph icon=Icon::MicOff /></Show>
                <span>{user.name}</span>
                {stream.then(|| view! { <span class="on-air">"в эфире"</span> })}
            </footer>
            <div class="tile-tools" on:dblclick=|event| event.stop_propagation()>
                {(!me).then(|| view! {
                    <IconButton icon=Icon::Speaker label="Громкость" on_press=move || volume.set(true) />
                })}
                <Show when=move || !full.get()>
                    <IconButton icon=Icon::Focus label="Увеличить" on_press=enlarge />
                </Show>
                {video.then(|| view! {
                    <IconButton
                        icon=Icon::Expand
                        label=Signal::derive(move || {
                            if full.get() { "Выйти из полного экрана" } else { "На весь экран" }.to_owned()
                        })
                        on_press=toggle_full
                    />
                })}
            </div>
            <Popover open=volume class="quick">
                <PersonVolume id label=if stream { "Звук стрима" } else { "Громкость голоса" } stream />
            </Popover>
        </div>
    }
}

/// Чужое видео: качается, только пока плитка на экране.
#[component]
fn Watched(endpoint: String, watching: RwSignal<bool>) -> impl IntoView {
    let app = app();
    let endpoint = StoredValue::new(endpoint);
    let ask = move |active: bool| {
        let args = json!({ "endpoint": endpoint.get_value(), "active": active });
        spawn_local(async move {
            if let Err(error) = api::call::<Value>("watch", args).await
                && active
            {
                app.toast(true, error);
            }
        });
    };
    Effect::new(move |_| {
        if watching.get() {
            ask(true);
        }
    });
    let leaving = endpoint.get_value();
    on_cleanup(move || {
        let args = json!({ "endpoint": leaving, "active": false });
        spawn_local(async move {
            let _ = api::call::<Value>("watch", args).await;
        });
    });
    view! {
        <Show
            when=move || watching.get()
            fallback=move || view! {
                <button class="watch" on:click=move |_| watching.set(true)>"Смотреть стрим"</button>
            }
        >
            <Video key=endpoint.get_value() />
        </Show>
    }
}
