//! Личные звонки: вызов, входящий звонок и кнопки идущего разговора.

use leptos::prelude::*;
use serde_json::json;
use tgd_shared::{IncomingCall, VideoSources, VoiceState, VoiceStatus};

use crate::stage::{toggle_camera, toggle_stream};
use crate::state::{App, app};
use crate::widgets::{Glyph, Icon, IconButton, UserAvatar};

/// Служебный диалог самого Telegram.
pub const SERVICE: i64 = 777_000;

/// Камеру спрашиваем заранее: собеседник должен увидеть нас сразу, как ответит.
fn with_camera(app: App, video: bool, then: impl FnOnce(Option<String>) + 'static) {
    if !video {
        return then(None);
    }
    app.fetch("video_sources", json!({}), move |sources: VideoSources| {
        let camera = sources.cameras.into_iter().next();
        if camera.is_none() {
            app.toast(true, "Камера не найдена, поэтому пока только голос");
        }
        then(camera.map(|camera| camera.id));
    });
}

/// Звонит человеку; если разговор с ним уже идёт, возвращает к нему.
pub fn call(app: App, user: i64, video: bool) {
    if app.voice.with_untracked(|v| v.direct.as_ref().is_some_and(|d| d.user.id == user)) {
        return app.show_stage();
    }
    with_camera(app, video, move |camera| {
        app.act("start_call", json!({ "userId": user, "camera": camera }));
    });
}

/// Чем занят звонок, короткими словами.
pub fn status(voice: &VoiceState) -> &'static str {
    let direct = voice.direct.as_ref();
    match (voice.status, direct) {
        (VoiceStatus::Calling, Some(direct)) if direct.ringing => "Ждём ответа…",
        (VoiceStatus::Calling, _) => "Вызываем…",
        (VoiceStatus::Connected, Some(_)) => "Идёт разговор",
        (VoiceStatus::Connected, None) => "Голос подключён",
        (VoiceStatus::Reconnecting, _) => "Восстанавливаем связь…",
        _ => "Подключаемся…",
    }
}

/// Кнопки звонка в заголовке личного чата.
#[component]
pub fn CallButtons(user: i64) -> impl IntoView {
    let app = app();
    let talking = Memo::new(move |_| {
        app.voice.with(|v| v.direct.as_ref().is_some_and(|direct| direct.user.id == user))
    });
    move || {
        if talking.get() {
            return view! {
                <button class="return-call" on:click=move |_| app.show_stage()>
                    <Glyph icon=Icon::Call /> "К звонку"
                </button>
            }
            .into_any();
        }
        view! {
            <IconButton icon=Icon::Call label="Позвонить" on_press=move || call(app, user, false) />
            <IconButton icon=Icon::Camera label="Позвонить с видео" on_press=move || call(app, user, true) />
        }
        .into_any()
    }
}

/// Нам звонят: видно поверх всего, что открыто.
#[component]
pub fn Incoming() -> impl IntoView {
    let app = app();
    let answer = move |video: bool| {
        with_camera(app, video, move |camera| app.act("answer_call", json!({ "camera": camera })));
    };
    move || {
        app.ringing.get().map(|IncomingCall { user, video }| {
            view! {
                <section class="ringing" role="alertdialog" aria-label="Входящий звонок">
                    <UserAvatar user=user.clone() />
                    <div class="ringing-text">
                        <strong>{user.name}</strong>
                        <small>{if video { "звонит вам с видео" } else { "звонит вам" }}</small>
                    </div>
                    <button class="round decline" title="Отклонить" aria-label="Отклонить"
                        on:click=move |_| app.act("decline_call", json!({}))
                    ><Glyph icon=Icon::Call /></button>
                    <button class="round" title="Ответить с видео" aria-label="Ответить с видео"
                        on:click=move |_| answer(true)
                    ><Glyph icon=Icon::Camera /></button>
                    <button class="round answer" title="Ответить" aria-label="Ответить"
                        on:click=move |_| answer(false)
                    ><Glyph icon=Icon::Call /></button>
                </section>
            }
        })
    }
}

/// Ряд кнопок под плитками: на телефоне боковой панели рядом нет.
#[component]
pub fn Controls() -> impl IntoView {
    let app = app();
    let read = move |part: fn(&VoiceState) -> bool| Memo::new(move |_| app.voice.with(part));
    let (muted, deafened) = (read(|v| v.muted), read(|v| v.deafened));
    let (camera, screen) = (read(|v| v.camera), read(|v| v.screen));
    let direct = read(|v| v.direct.is_some());
    let button = move |icon: [Icon; 2],
                       names: [&'static str; 2],
                       on: Memo<bool>,
                       off: bool,
                       press: fn(App, bool)| {
        view! {
            <button
                class="round"
                class:on=move || !off && on.get()
                class:off=move || off && on.get()
                title=move || names[usize::from(on.get())]
                aria-label=move || names[usize::from(on.get())]
                on:click=move |_| press(app, on.get_untracked())
            >{move || view! { <Glyph icon=icon[usize::from(on.get())] /> }}</button>
        }
    };
    view! {
        <div class="controls">
            {button([Icon::Mic, Icon::MicOff], ["Выключить микрофон", "Включить микрофон"], muted, true, |app, on| {
                app.act("set_muted", json!({ "muted": !on }));
            })}
            {button([Icon::Headphones, Icon::HeadphonesOff], ["Выключить звук", "Включить звук"], deafened, true, |app, on| {
                app.act("set_deafened", json!({ "deafened": !on }));
            })}
            {button([Icon::Camera, Icon::Camera], ["Включить камеру", "Выключить камеру"], camera, false, |app, _| toggle_camera(app))}
            {button([Icon::Screen, Icon::ScreenOff], ["Начать стрим", "Закончить стрим"], screen, false, |app, _| toggle_stream(app))}
            <button
                class="round decline"
                title=move || if direct.get() { "Завершить звонок" } else { "Выйти из канала" }
                aria-label=move || if direct.get() { "Завершить звонок" } else { "Выйти из канала" }
                on:click=move |_| app.act("leave_voice", json!({}))
            ><Glyph icon=Icon::Call /></button>
        </div>
    }
}
