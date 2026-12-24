//! Сцена голосового канала: люди, камеры и стримы.

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{Value, json};
use tgd_shared::{VideoSources, VoiceParticipant, VoiceStatus};

use crate::api;
use crate::chat::{BackButton, PluginPanels};
use crate::state::{App, Dialog, Target, app};
use crate::widgets::{Glyph, Icon, IconButton, Popover, Slider, UserAvatar, Video, percent};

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
            TileKind::Person => format!("p{}/{}", self.person.user.id, self.person.muted),
            TileKind::Camera(key) => {
                format!("c{}/{key}/{}", self.person.user.id, self.person.muted)
            }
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
    view! {
        <header class="main-title">
            <BackButton />
            <Glyph icon=Icon::Speaker />
            <strong>{move || app.voice.with(|v| v.channel_name.clone())}</strong>
            <span class="spacer"></span>
            <PluginPanels />
        </header>
        <div class="stage" class:focus=move || {
            // Увеличенная трансляция могла закончиться.
            focused.get().is_some_and(|key| tiles.with(|t| t.iter().any(|t| t.key() == key)))
        }>
            <Show when=move || status.get() == VoiceStatus::Connecting>
                <div class="empty"><div class="spinner"></div>"Подключаемся к голосовому каналу"</div>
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
    let enlarge = move || {
        let key = key.get_value();
        focused.update(|f| *f = if f.as_ref() == Some(&key) { None } else { Some(key) });
    };
    let clicked = user.clone();
    let picture = match kind {
        TileKind::Person => view! { <UserAvatar user=user.clone() /> }.into_any(),
        // Чужой стрим тяжёлый, поэтому начинается только по желанию.
        TileKind::Stream(endpoint) if !me => view! { <Watched endpoint waiting=true /> }.into_any(),
        TileKind::Camera(endpoint) if !me => {
            view! { <Watched endpoint waiting=false /> }.into_any()
        }
        TileKind::Camera(own) | TileKind::Stream(own) => view! { <Video key=own /> }.into_any(),
    };
    view! {
        <div
            class="tile menu-anchor"
            class:stream=stream
            class:mirror=me && !stream
            class:focused=move || focused.get().is_some_and(|f| f == key.get_value())
            class:speaking=move || !stream && app.speaking.with(|s| s.contains(&id))
            on:dblclick=move |_| {
                if video {
                    enlarge();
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
                {(person.muted && !stream).then(|| view! { <Glyph icon=Icon::MicOff /> })}
                <span>{user.name}</span>
                {stream.then(|| view! { <span class="on-air">"в эфире"</span> })}
            </footer>
            <div class="tile-tools" on:dblclick=|event| event.stop_propagation()>
                {(!me).then(|| view! {
                    <IconButton icon=Icon::Speaker label="Громкость" on_press=move || volume.set(true) />
                })}
                <IconButton icon=Icon::Expand label="Увеличить" on_press=enlarge />
            </div>
            <Popover open=volume class="quick">
                <Slider
                    label="Громкость"
                    value=Signal::derive(move || {
                        app.settings.with(|s| s.user_volumes.get(&id).copied().unwrap_or(1.0))
                    })
                    min=0.0
                    max=2.0
                    step=0.05
                    format=percent
                    on_change=move |value| {
                        app.settings.update(|s| {
                            s.user_volumes.insert(id, value);
                        });
                        app.act("set_user_volume", json!({ "userId": id, "volume": value }));
                    }
                />
            </Popover>
        </div>
    }
}

/// Чужое видео: качается, только пока плитка на экране.
#[component]
fn Watched(endpoint: String, waiting: bool) -> impl IntoView {
    let app = app();
    let watching = RwSignal::new(!waiting);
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
