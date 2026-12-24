//! Звук, видео и стикеры в сообщениях и просмотр во всё окно.

use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{Value, json};
use tgd_shared::{Attachment, AttachmentKind, Message, WAVE_MAX};
use web_sys::{HtmlMediaElement, MouseEvent};

use crate::api;
use crate::chat::file_size;
use crate::player;
use crate::state::{Dialog, app};
use crate::widgets::{Glyph, Icon, IconButton};

/// Столбиков в волне на экране: сотня из Telegram в узком чате слилась бы.
const BARS: usize = 50;
const SPEEDS: [f64; 3] = [1.0, 1.5, 2.0];

pub fn clock(seconds: f64) -> String {
    let seconds = if seconds.is_finite() { seconds.max(0.0) as u32 } else { 0 };
    match seconds / 3600 {
        0 => format!("{}:{:02}", seconds / 60, seconds % 60),
        hours => format!("{hours}:{:02}:{:02}", seconds / 60 % 60, seconds % 60),
    }
}

/// Сжимает волну до нужного числа столбиков, сохраняя пики.
fn bars(waveform: &[u8], count: usize) -> Vec<u8> {
    if waveform.is_empty() {
        return vec![0; count];
    }
    (0..count)
        .map(|bar| {
            let start = bar * waveform.len() / count;
            let end = ((bar + 1) * waveform.len() / count).max(start + 1);
            waveform[start..end].iter().copied().max().unwrap_or(0)
        })
        .collect()
}

/// Загрузка файла по первому требованию.
#[derive(Clone, Copy)]
struct Loader {
    url: RwSignal<Option<String>>,
    loading: RwSignal<bool>,
}

impl Loader {
    fn new() -> Self {
        Self { url: RwSignal::new(None), loading: RwSignal::new(false) }
    }

    fn start(self, key: String, mime: String) {
        if self.loading.get_untracked() || self.url.with_untracked(Option::is_some) {
            return;
        }
        let app = app();
        self.loading.set(true);
        spawn_local(async move {
            match api::media_url(&key, &mime).await {
                Ok(loaded) => {
                    self.url.try_set(Some(loaded));
                }
                Err(error) => app.toast(true, error),
            }
            self.loading.try_set(false);
        });
    }
}

/// Состояние проигрывателя, общее для голосовых, музыки и видео.
#[derive(Clone, Copy)]
struct Playback {
    now: RwSignal<f64>,
    length: RwSignal<f64>,
    playing: RwSignal<bool>,
    speed: RwSignal<f64>,
}

impl Playback {
    fn new(length: Option<u32>) -> Self {
        Self {
            now: RwSignal::new(0.0),
            length: RwSignal::new(length.map_or(0.0, f64::from)),
            playing: RwSignal::new(false),
            speed: RwSignal::new(1.0),
        }
    }

    fn part(self) -> f64 {
        let length = self.length.get();
        if length > 0.0 { (self.now.get() / length).clamp(0.0, 1.0) } else { 0.0 }
    }

    fn observe(self, media: &HtmlMediaElement) {
        self.now.set(media.current_time());
        // Для Ogg браузер узнаёт длину не сразу, до тех пор верим Telegram.
        let length = media.duration();
        if length.is_finite() && length > 0.0 {
            self.length.set(length);
        }
    }

    fn seek(self, media: Option<HtmlMediaElement>, part: f64) {
        let time = self.length.get_untracked() * part;
        self.now.set(time);
        if let Some(media) = media {
            media.set_current_time(time);
        }
    }

    fn next_speed(self, media: Option<HtmlMediaElement>) {
        let now = self.speed.get_untracked();
        let next = SPEEDS.iter().copied().find(|speed| *speed > now).unwrap_or(SPEEDS[0]);
        self.speed.set(next);
        if let Some(media) = media {
            media.set_playback_rate(next);
        }
    }
}

fn clicked_part(event: &MouseEvent) -> f64 {
    use wasm_bindgen::JsCast;
    let target = event.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok());
    let Some(area) = target.map(|t| t.get_bounding_client_rect()) else { return 0.0 };
    ((f64::from(event.client_x()) - area.left()) / area.width().max(1.0)).clamp(0.0, 1.0)
}

/// Голосовое сообщение с волной или музыка с полосой.
#[component]
pub fn Sound(attachment: Attachment, chat: i64, message: i32, outgoing: bool) -> impl IntoView {
    let app = app();
    let Attachment { kind, name, mime, size, key, duration, waveform, unheard, .. } = attachment;
    let voice = kind == AttachmentKind::Voice;
    let loader = Loader::new();
    let playback = Playback::new(duration);
    let unheard = RwSignal::new(unheard);
    let audio = NodeRef::<html::Audio>::new();
    let element = move || audio.get_untracked().map(|audio| (*audio).clone());
    let wanted = RwSignal::new(false);
    let key = StoredValue::new(key);
    let mime = StoredValue::new(mime);

    let native = player::native(app);
    // Проигрыватель Android один на всех: берём от него только своё.
    let mine = Memo::new(move |_| {
        app.player.with(|state| state.clone().filter(|state| key.with_value(|k| *k == state.key)))
    });
    if native {
        Effect::new(move |_| {
            let state = mine.get();
            playback.playing.set(state.as_ref().is_some_and(|state| state.playing));
            loader.loading.set(state.as_ref().is_some_and(|state| state.loading));
            playback.now.set(state.as_ref().map_or(0.0, |state| state.position));
            let Some(state) = state else { return };
            if state.length > 0.0 {
                playback.length.set(state.length);
            }
            playback.speed.set(state.speed);
            if state.playing && !outgoing {
                unheard.set(false);
            }
        });
    }

    // Заиграл другой — этот замолкает.
    Effect::new(move |_| {
        let mine = app.playing.with(|playing| playing.as_ref() == Some(&key.get_value()));
        if !mine && let Some(audio) = audio.get_untracked() {
            let _ = audio.pause();
        }
    });
    Effect::new(move |_| {
        if loader.url.with(Option::is_some)
            && wanted.get_untracked()
            && let Some(audio) = audio.get()
        {
            let _ = audio.play();
        }
    });
    on_cleanup(move || {
        app.playing.try_update(|playing| {
            if playing.as_ref() == key.try_get_value().as_ref() {
                *playing = None;
            }
        });
    });
    let toggle = move |_| {
        if native {
            return match mine.with_untracked(Option::is_some) {
                true => player::control(app, "toggle", 0.0),
                false => player::play(app, message, kind, playback.speed.get_untracked()),
            };
        }
        if playback.playing.get_untracked() {
            if let Some(audio) = audio.get_untracked() {
                let _ = audio.pause();
            }
            return;
        }
        app.playing.set(Some(key.get_value()));
        wanted.set(true);
        match audio.get_untracked() {
            Some(audio) if loader.url.with_untracked(Option::is_some) => {
                let _ = audio.play();
            }
            _ => loader.start(key.get_value(), mime.get_value()),
        }
        if unheard.get_untracked() && !outgoing {
            unheard.set(false);
            spawn_local(async move {
                let args = json!({ "chatId": chat, "id": message });
                let _ = api::call::<Value>("mark_heard", args).await;
            });
        }
    };
    let seek = move |event: MouseEvent| {
        if native && mine.with_untracked(Option::is_none) {
            return;
        }
        playback.seek(element(), clicked_part(&event));
        if native {
            player::control(app, "seek", playback.now.get_untracked());
        }
    };
    let next_speed = move |_| {
        playback.next_speed(element());
        if native && mine.with_untracked(Option::is_some) {
            player::control(app, "speed", playback.speed.get_untracked());
        }
    };
    let heights = bars(&waveform, BARS);
    view! {
        <div class="sound" class:voice=voice>
            <button
                class="round-button"
                aria-label=move || if playback.playing.get() { "Пауза" } else { "Слушать" }
                on:click=toggle
            >
                {move || if loader.loading.get() {
                    view! { <span class="spinner"></span> }.into_any()
                } else {
                    let icon = if playback.playing.get() { Icon::Pause } else { Icon::Play };
                    view! { <Glyph icon /> }.into_any()
                }}
            </button>
            <div class="sound-body">
                {(!voice).then(|| view! { <strong>{name}</strong> })}
                {if voice {
                    view! {
                        <div class="wave" on:click=seek>
                            {heights.into_iter().enumerate().map(|(index, height)| {
                                let place = (index as f64 + 0.5) / BARS as f64;
                                let height = 12 + u32::from(height) * 88 / u32::from(WAVE_MAX);
                                view! {
                                    <i style=format!("height:{height}%") class:done=move || place <= playback.part()></i>
                                }
                            }).collect_view()}
                        </div>
                    }.into_any()
                } else {
                    view! {
                        <div class="track" on:click=seek>
                            <i style=move || format!("width:{}%", playback.part() * 100.0)></i>
                        </div>
                    }.into_any()
                }}
                <small>
                    {move || {
                        let started = playback.now.get() > 0.0;
                        let time = if started { playback.now.get() } else { playback.length.get() };
                        clock(time)
                    }}
                    {(!voice).then(|| format!(" · {}", file_size(size)))}
                    <Show when=move || unheard.get()>
                        <span class="unheard" title="Ещё не прослушано"></span>
                    </Show>
                </small>
            </div>
            <button class="speed" title="Скорость" on:click=next_speed>
                {move || format!("{}×", playback.speed.get())}
            </button>
            {(!native).then(|| view! { <audio
                node_ref=audio
                src=move || loader.url.get()
                on:timeupdate=move |_| {
                    if let Some(audio) = element() {
                        playback.observe(&audio);
                    }
                }
                on:play=move |_| {
                    playback.playing.set(true);
                    if let Some(audio) = element() {
                        audio.set_playback_rate(playback.speed.get_untracked());
                    }
                }
                on:pause=move |_| playback.playing.set(false)
                on:ended=move |_| {
                    playback.playing.set(false);
                    playback.now.set(0.0);
                }
                on:error=move |_| {
                    if loader.url.with_untracked(Option::is_some) {
                        app.toast(true, "Не получилось воспроизвести этот звук");
                    }
                }
            ></audio> })}
        </div>
    }
}

/// Стикер: картинка, векторная анимация или видео.
#[component]
pub fn StickerView(attachment: Attachment) -> impl IntoView {
    let host = NodeRef::<html::Div>::new();
    let failed = RwSignal::new(false);
    let Attachment { key, mime, name, .. } = attachment;
    Effect::new(move |_| {
        if let Some(host) = host.get() {
            let stop = StoredValue::new_local(api::show_sticker(&host, &key, &mime, move || {
                failed.try_set(true);
            }));
            on_cleanup(move || {
                stop.with_value(|stop| {
                    let _ = stop.call0(&wasm_bindgen::JsValue::NULL);
                });
            });
        }
    });
    view! {
        <Show
            when=move || !failed.get()
            fallback=move || view! { <div class="text big">{name.clone()}</div> }
        >
            <div class="sticker" node_ref=host></div>
        </Show>
    }
}

/// Видео со своими кнопками: встроенный полноэкранный режим в Linux показывал чёрный экран.
#[component]
fn Player(
    #[prop(into)] src: String,
    length: Option<u32>,
    #[prop(optional)] round: bool,
) -> impl IntoView {
    let app = app();
    let player = NodeRef::<html::Video>::new();
    let playback = Playback::new(length);
    let ready = RwSignal::new(false);
    let element = move || player.get_untracked().map(|video| (*video).clone());
    let toggle = move || {
        let Some(video) = player.get_untracked() else { return };
        if video.paused() {
            let _ = video.play();
        } else {
            let _ = video.pause();
        }
    };
    view! {
        <div class="player" class:round=round>
            <video
                node_ref=player
                src=src
                autoplay
                playsinline
                loop=round
                on:click=move |_| toggle()
                on:loadeddata=move |_| ready.set(true)
                on:timeupdate=move |_| {
                    if let Some(video) = element() {
                        playback.observe(&video);
                    }
                }
                on:play=move |_| playback.playing.set(true)
                on:pause=move |_| playback.playing.set(false)
                on:error=move |_| app.toast(true, "Это видео здесь не воспроизвести — сохраните его")
            ></video>
            <Show when=move || !ready.get()><div class="spinner over-video"></div></Show>
            {(!round).then(|| view! {
                <div class="player-bar" on:click=|event| event.stop_propagation()>
                    <button
                        class="icon-button"
                        aria-label=move || if playback.playing.get() { "Пауза" } else { "Смотреть" }
                        on:click=move |_| toggle()
                    >
                        {move || view! {
                            <Glyph icon=if playback.playing.get() { Icon::Pause } else { Icon::Play } />
                        }}
                    </button>
                    <small>{move || clock(playback.now.get())}</small>
                    <div class="track" on:click=move |event| playback.seek(element(), clicked_part(&event))>
                        <i style=move || format!("width:{}%", playback.part() * 100.0)></i>
                    </div>
                    <small>{move || clock(playback.length.get())}</small>
                    <button class="speed" title="Скорость" on:click=move |_| playback.next_speed(element())>
                        {move || format!("{}×", playback.speed.get())}
                    </button>
                </div>
            })}
        </div>
    }
}

/// Видеосообщение в кружке.
#[component]
pub fn RoundVideo(
    attachment: Attachment,
    chat: i64,
    message: i32,
    outgoing: bool,
) -> impl IntoView {
    let loader = Loader::new();
    let length = attachment.duration;
    let (key, mime) = (attachment.key.clone(), attachment.mime.clone());
    let unheard = attachment.unheard && !outgoing;
    move || match loader.url.get() {
        Some(url) => view! { <Player src=url length round=true /> }.into_any(),
        None => {
            let (key, mime) = (key.clone(), mime.clone());
            view! {
                <button class="round-video" title="Видеосообщение" on:click=move |_| {
                    loader.start(key.clone(), mime.clone());
                    if unheard {
                        spawn_local(async move {
                            let args = json!({ "chatId": chat, "id": message });
                            let _ = api::call::<Value>("mark_heard", args).await;
                        });
                    }
                }>
                    {move || if loader.loading.get() {
                        view! { <span class="spinner"></span> }.into_any()
                    } else {
                        view! { <Glyph icon=Icon::Play /> }.into_any()
                    }}
                    <small>{clock(length.map_or(0.0, f64::from))}</small>
                </button>
            }
            .into_any()
        }
    }
}

fn viewable(message: &Message) -> bool {
    let kind = message.attachment.as_ref().map(|a| a.kind);
    matches!(kind, Some(AttachmentKind::Photo | AttachmentKind::Video))
}

/// Фото или видео во всё окно; стрелки листают остальное из этого чата.
#[component]
pub fn Viewer(id: i32, attachment: Attachment) -> impl IntoView {
    let app = app();
    let loader = Loader::new();
    let zoomed = RwSignal::new(false);
    let Attachment { kind, key, mime, name, duration, .. } = attachment;
    loader.start(key.clone(), mime);
    // На Android видео живёт в своём окне, здесь листаются только фото.
    let native = player::native(app);
    let shown = move |m: &Message| {
        let video = m.attachment.as_ref().is_some_and(|a| a.kind == AttachmentKind::Video);
        viewable(m) && !(native && video)
    };
    let neighbour = move |forward: bool| {
        app.messages.with(|messages| {
            let mut list: Box<dyn Iterator<Item = &Message>> =
                if forward { Box::new(messages.iter()) } else { Box::new(messages.iter().rev()) };
            list.find(|m| shown(m) && if forward { m.id > id } else { m.id < id })
                .and_then(|m| Some(Dialog::Viewer { id: m.id, attachment: m.attachment.clone()? }))
        })
    };
    let go = move |forward: bool| {
        if let Some(next) = untrack(|| neighbour(forward)) {
            app.dialog.set(Some(next));
        }
    };
    let keys =
        window_event_listener(leptos::ev::keydown, move |event| match event.key().as_str() {
            "ArrowLeft" => go(false),
            "ArrowRight" => go(true),
            _ => {}
        });
    on_cleanup(move || keys.remove());
    let caption = app.messages.with_untracked(|m| {
        m.iter().find(|m| m.id == id).map(|m| (m.author.name.clone(), m.text.clone()))
    });
    let saved = name.clone();
    view! {
        <div class="viewer" on:click=move |_| app.dialog.set(None)>
            <header on:click=|event| event.stop_propagation()>
                <span>{caption.as_ref().map(|(author, _)| author.clone())}</span>
                <span class="spacer"></span>
                <IconButton icon=Icon::Download label="Сохранить" on_press=move || {
                    let args = json!({ "key": key, "name": saved });
                    app.fetch("save_media", args, move |path: String| {
                        app.toast(false, format!("Сохранено: {path}"));
                    });
                } />
                <IconButton icon=Icon::Close label="Закрыть" on_press=move || app.dialog.set(None) />
            </header>
            <div class="viewer-body">
                {move || match loader.url.get() {
                    Some(url) if kind == AttachmentKind::Video => view! {
                        <div class="viewer-video" on:click=|event| event.stop_propagation()>
                            <Player src=url length=duration />
                        </div>
                    }.into_any(),
                    Some(url) => view! {
                        <img
                            src=url
                            alt=name.clone()
                            class:zoomed=move || zoomed.get()
                            on:click=|event| event.stop_propagation()
                            on:dblclick=move |event| {
                                event.stop_propagation();
                                zoomed.update(|z| *z = !*z);
                            }
                        />
                    }.into_any(),
                    None => view! { <div class="spinner"></div> }.into_any(),
                }}
            </div>
            <Show when=move || neighbour(false).is_some()>
                <button class="viewer-side" aria-label="Предыдущее" on:click=move |event| {
                    event.stop_propagation();
                    go(false);
                }><Glyph icon=Icon::Back /></button>
            </Show>
            <Show when=move || neighbour(true).is_some()>
                <button class="viewer-side next" aria-label="Следующее" on:click=move |event| {
                    event.stop_propagation();
                    go(true);
                }><Glyph icon=Icon::Back /></button>
            </Show>
            {caption.filter(|(_, text)| !text.is_empty()).map(|(_, text)| view! {
                <p on:click=|event| event.stop_propagation()>{text}</p>
            })}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waves_keep_their_peaks() {
        assert_eq!(bars(&[1, 9, 2, 3], 2), [9, 3]);
        assert_eq!(bars(&[5], 3), [5, 5, 5], "короткая запись растягивается");
        assert_eq!(bars(&[], 2), [0, 0]);
        assert_eq!(bars(&[7; 100], BARS).len(), BARS);
    }

    #[test]
    fn clock_reads_naturally() {
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(75.9), "1:15");
        assert_eq!(clock(3661.0), "1:01:01");
        assert_eq!(clock(f64::NAN), "0:00");
    }
}
