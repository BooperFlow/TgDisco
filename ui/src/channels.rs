//! Каналы сервера, личные диалоги и панель голоса.

use leptos::prelude::*;
use serde_json::json;
use tgd_shared::{DirectChat, TextChannel, UpdateState, VoiceChannel, VoiceStatus};

use crate::sound::{MicTest, Microphone, Mixer, NoiseChoice, PresetChips, Speakers};
use crate::state::{Action, Channel, Dialog, OpenChat, Place, Screen, Tab, Target, app};
use crate::widgets::{Avatar, Glyph, Icon, IconButton, Popover, Unread, UserAvatar};

#[component]
pub fn Sidebar() -> impl IntoView {
    let app = app();
    view! {
        <aside class="sidebar">
            <div class="sidebar-scroll">
                {move || match app.place.get() {
                    Place::Home => view! { <Directs /> }.into_any(),
                    Place::Archive => view! { <ArchiveList /> }.into_any(),
                    Place::Server(id) => view! { <Channels id /> }.into_any(),
                }}
            </div>
            <CrashBar />
            <UpdateBar />
            <Show when=move || !app.link.get()>
                <p class="link-state" role="status">"Соединяемся с Telegram…"</p>
            </Show>
            <VoiceBar />
            <UserBar />
        </aside>
    }
}

#[component]
fn Directs() -> impl IntoView {
    let app = app();
    view! {
        <header class="side-title"><strong>"Личные сообщения"</strong></header>
        <Show when=move || !app.loaded.get()><div class="spinner"></div></Show>
        <For
            each=move || {
                let mut directs = app.overview.get().directs;
                directs.retain(|d| !d.archived);
                directs
            }
            key=direct_key
            let:direct
        >
            <DirectRow direct />
        </For>
    }
}

type DirectKey = (i64, i32, bool, String, Option<String>, bool);

fn direct_key(d: &DirectChat) -> DirectKey {
    (d.id, d.unread, d.user.online(), d.last_message.clone(), d.user.avatar.clone(), d.muted)
}

/// Архив Telegram: здесь то же, что и на остальных устройствах.
#[component]
fn ArchiveList() -> impl IntoView {
    let app = app();
    let servers = move || {
        let mut servers = app.overview.get().servers;
        servers.retain(|s| s.archived);
        servers
    };
    let directs = move || {
        let mut directs = app.overview.get().directs;
        directs.retain(|d| d.archived);
        directs
    };
    view! {
        <header class="side-title"><strong>"Архив"</strong></header>
        <Show when=move || !servers().is_empty()><h2>"Серверы"</h2></Show>
        <For each=servers key=|s| (s.id, s.title.clone(), s.unread, s.avatar.clone()) let:server>
            {
                let id = server.id;
                view! {
                    <button
                        class="direct"
                        on:click=move |_| app.go(Place::Server(id))
                        on:contextmenu=move |event| app.show_menu(&event, Target::Server(id))
                    >
                        <Avatar id name=server.title.clone() key=server.avatar />
                        <span class="direct-text"><span>{server.title}</span></span>
                        <Unread count=server.unread mentions=server.mentions />
                    </button>
                }
            }
        </For>
        <Show when=move || !directs().is_empty()><h2>"Личные сообщения"</h2></Show>
        <For each=directs key=direct_key let:direct>
            <DirectRow direct />
        </For>
        <Show when=move || servers().is_empty() && directs().is_empty()>
            <p class="hint">"Архив пуст. Убрать сюда чат можно правым кликом или долгим нажатием."</p>
        </Show>
    }
}

#[component]
fn DirectRow(direct: DirectChat) -> impl IntoView {
    let app = app();
    let id = direct.id;
    let title = direct.user.name.clone();
    view! {
        <button
            class="direct"
            class:unread={direct.unread > 0 && !direct.muted}
            class:selected=move || matches!(app.screen.get(), Screen::Chat(chat) if chat.chat_id == id)
            class:muted=direct.muted
            on:contextmenu=move |event| app.show_menu(&event, Target::Direct(id))
            on:click=move |_| app.open(OpenChat {
                chat_id: id,
                topic_id: None,
                title: title.clone(),
                direct: true,
                closed: false,
            })
        >
            <span class="with-status" class:online=direct.user.online()>
                <UserAvatar user=direct.user.clone() />
            </span>
            <span class="direct-text">
                <span>{direct.user.name}</span>
                <small>{direct.last_message}</small>
            </span>
            {direct.muted.then(|| view! { <Glyph icon=Icon::BellOff /> })}
            <Unread count=direct.unread />
        </button>
    }
}

#[component]
fn Channels(id: i64) -> impl IntoView {
    let app = app();
    let menu = RwSignal::new(false);
    let server =
        Memo::new(move |_| app.overview.with(|o| o.servers.iter().find(|s| s.id == id).cloned()));
    let can_manage = Memo::new(move |_| server.with(|s| s.as_ref().is_some_and(|s| s.can_manage)));
    let forum = Memo::new(move |_| server.with(|s| s.as_ref().is_some_and(|s| s.forum)));
    view! {
        <header class="side-title menu-anchor">
            <button
                class="server-menu"
                on:click=move |_| menu.update(|open| *open = !*open)
                on:contextmenu=move |event| app.show_menu(&event, Target::Server(id))
            >
                <strong>{move || server.get().map(|s| s.title)}</strong>
                <Glyph icon=Icon::Chevron />
            </button>
            <Popover open=menu class="menu">
                <button on:click=move |_| {
                    menu.set(false);
                    app.dialog.set(Some(Dialog::Group(id)));
                }>
                    <Glyph icon=Icon::Settings /> "Настройки группы"
                </button>
                <button on:click=move |_| {
                    menu.set(false);
                    app.fetch("invite_link", json!({ "chatId": id }), move |link: String| app.copy(link));
                }>
                    <Glyph icon=Icon::Link /> "Скопировать приглашение"
                </button>
                <Show when=move || can_manage.get() && forum.get()>
                    <button on:click=move |_| {
                        menu.set(false);
                        app.dialog.set(Some(Dialog::AddChannel { server_id: id }));
                    }>
                        <Glyph icon=Icon::Plus /> "Создать канал"
                    </button>
                </Show>
                <button class="danger" on:click=move |_| {
                    menu.set(false);
                    let title = server.with_untracked(|s| s.as_ref().map(|s| s.title.clone()));
                    let title = title.unwrap_or_default();
                    app.dialog.set(Some(Dialog::Confirm(Action::Leave { id, title })));
                }>
                    <Glyph icon=Icon::Leave /> "Выйти с сервера"
                </button>
            </Popover>
        </header>
        <Show when=move || app.channels.with(Option::is_none)><div class="spinner"></div></Show>
        <Show when=move || app.channels.with(Option::is_some)>
            <h2>"Текстовые каналы"</h2>
            <For
                each=move || app.channels.get().map(|c| c.text).unwrap_or_default()
                key=|c| (c.topic_id, c.name.clone(), c.unread, c.mentions, c.closed, c.muted)
                let:channel
            >
                <TextRow channel />
            </For>
            <h2>"Голосовые каналы"</h2>
            <For
                each=move || app.channels.get().map(|c| c.voice).unwrap_or_default()
                key=|c| (c.topic_id, c.name.clone(), c.room_id)
                let:channel
            >
                <VoiceRow channel />
            </For>
            <Show when=move || !forum.get() && can_manage.get()>
                <p class="hint">
                    "Чтобы завести больше каналов, включите в настройках группы Telegram темы."
                </p>
            </Show>
        </Show>
    }
}

#[component]
fn TextRow(channel: TextChannel) -> impl IntoView {
    let app = app();
    let (server_id, topic_id) = (channel.server_id, channel.topic_id);
    let opened = channel.clone();
    let menu = Channel {
        server_id,
        topic_id,
        voice: false,
        name: channel.name.clone(),
        muted: channel.muted,
    };
    view! {
        <button
            class="channel"
            class:unread={channel.unread != 0 && !channel.muted}
            class:muted=channel.muted
            class:selected=move || {
                matches!(app.screen.get(), Screen::Chat(chat) if chat.same(server_id, topic_id))
            }
            on:contextmenu=move |event| app.show_menu(&event, Target::Channel(menu.clone()))
            on:click=move |_| app.open_channel(&opened)
        >
            <span class="hash">"#"</span>
            <span class="channel-name">{channel.name}</span>
            {channel.muted.then(|| view! { <Glyph icon=Icon::BellOff /> })}
            <Unread
                count=if channel.muted { channel.mentions } else { channel.unread }
                mentions=channel.mentions
            />
        </button>
    }
}

#[component]
fn VoiceRow(channel: VoiceChannel) -> impl IntoView {
    let app = app();
    let (server_id, topic_id) = (channel.server_id, channel.topic_id);
    let mine = Memo::new(move |_| {
        app.voice.with(|v| {
            v.status != VoiceStatus::Idle
                && v.server_id == Some(server_id)
                && v.topic_id == topic_id
        })
    });
    // В своём канале список точный и мгновенный, в чужих — из периодического опроса.
    let people = Memo::new(move |_| {
        if mine.get() {
            return app.voice.with(|v| {
                v.participants
                    .iter()
                    .map(|p| (p.user.clone(), p.muted, p.screen.is_some()))
                    .collect::<Vec<_>>()
            });
        }
        app.channels.with(|channels| {
            channels
                .iter()
                .flat_map(|c| &c.voice)
                .filter(|c| c.topic_id == topic_id)
                .flat_map(|c| c.participants.iter().map(|user| (user.clone(), false, false)))
                .collect()
        })
    });
    let joined = channel.clone();
    let menu =
        Channel { server_id, topic_id, voice: true, name: channel.name.clone(), muted: false };
    view! {
        <button
            class="channel voice"
            class:selected=move || mine.get()
            on:contextmenu=move |event| app.show_menu(&event, Target::Channel(menu.clone()))
            on:click=move |_| app.join(&joined)
        >
            <Glyph icon=Icon::Speaker />
            <span class="channel-name">{channel.name}</span>
        </button>
        <div class="voice-people">
            <For each=move || people.get() key=|(user, muted, live)| (user.id, *muted, *live) let:person>
                {
                    let (user, muted, live) = person;
                    let id = user.id;
                    let clicked = user.clone();
                    view! {
                        <button
                            class="voice-person"
                            on:contextmenu=move |event| app.show_menu(&event, Target::Person {
                                user: clicked.clone(),
                                group: Some(server_id),
                            })
                            class:speaking=move || mine.get() && app.speaking.with(|s| s.contains(&id))
                            on:click=move |_| app.dialog.set(Some(Dialog::Profile(id)))
                        >
                            <UserAvatar user=user.clone() />
                            <span>{user.name}</span>
                            {live.then(|| view! { <span class="on-air">"в эфире"</span> })}
                            {muted.then(|| view! { <Glyph icon=Icon::MicOff /> })}
                        </button>
                    }
                }
            </For>
        </div>
    }
}

/// Прошлый запуск закончился сбоем: предлагаем отчёт, но не настаиваем.
#[component]
fn CrashBar() -> impl IntoView {
    let app = app();
    let hidden = RwSignal::new(false);
    view! {
        <Show when=move || app.platform.with(|p| p.crashed) && !hidden.get()>
            <div class="update-bar crash" role="status">
                <span>"В прошлый раз случился сбой"</span>
                <button on:click=move |_| {
                    hidden.set(true);
                    app.dialog.set(Some(Dialog::Report));
                }>"Сообщить"</button>
                <IconButton icon=Icon::Close label="Скрыть" on_press=move || hidden.set(true) />
            </div>
        </Show>
    }
}

/// Появляется, только когда есть что обновить.
#[component]
pub fn UpdateBar() -> impl IntoView {
    let app = app();
    let install = move |label: &'static str| {
        view! { <button on:click=move |_| app.act("install_update", json!({}))>{label}</button> }
    };
    let in_call = move || app.voice.with(|v| v.status != VoiceStatus::Idle);
    move || {
        let (text, button) = match app.update.get() {
            UpdateState::None => return None,
            UpdateState::Available { version } => {
                (format!("Вышла версия {version}"), Some(install("Обновить")))
            }
            UpdateState::Downloading { version } => (format!("Скачиваем версию {version}…"), None),
            UpdateState::Installing { version } => (format!("Ставим версию {version}…"), None),
            UpdateState::Ready { version } => {
                let label = if app.platform.get().mobile {
                    "Установить"
                } else {
                    "Перезапустить"
                };
                (format!("Версия {version} готова"), Some(install(label)))
            }
        };
        let warn = button.is_some() && in_call();
        Some(view! {
            <div class="update-bar" role="status">
                <span>{text}{warn.then_some(". Разговор прервётся")}</span>
                {button}
            </div>
        })
    }
}

/// Полоса текущего разговора: статус, камера, стрим, выход.
#[component]
fn VoiceBar() -> impl IntoView {
    let app = app();
    let voice = app.voice;
    let connected = move || voice.with(|v| v.status == VoiceStatus::Connected);
    view! {
        <Show when=move || voice.with(|v| v.status != VoiceStatus::Idle)>
            <div class="voice-bar">
                <button class="voice-status" class:ok=connected on:click=move |_| app.show_stage()>
                    <strong>{move || voice.with(crate::calls::status)}</strong>
                    <small>{move || voice.with(|v| v.channel_name.clone())}</small>
                </button>
                <IconButton
                    icon=Signal::derive(move || if voice.with(|v| v.camera) { Icon::Camera } else { Icon::CameraOff })
                    label="Камера"
                    active=Signal::derive(move || voice.with(|v| v.camera))
                    on_press=move || crate::stage::toggle_camera(app)
                />
                <IconButton
                    icon=Signal::derive(move || if voice.with(|v| v.screen) { Icon::ScreenOff } else { Icon::Screen })
                    label=Signal::derive(move || {
                        if voice.with(|v| v.screen) { "Закончить стрим" } else { "Начать стрим" }.to_owned()
                    })
                    active=Signal::derive(move || voice.with(|v| v.screen))
                    on_press=move || crate::stage::toggle_stream(app)
                />
                <IconButton
                    icon=Icon::Leave
                    label=Signal::derive(move || {
                        if voice.with(|v| v.direct.is_some()) { "Завершить звонок" } else { "Выйти из канала" }.to_owned()
                    })
                    class="danger"
                    on_press=move || app.act("leave_voice", json!({}))
                />
            </div>
        </Show>
    }
}

/// Своя карточка: у микрофона и у наушников по стрелке со списком устройств.
#[component]
fn UserBar() -> impl IntoView {
    let app = app();
    let (mic, sound) = (RwSignal::new(false), RwSignal::new(false));
    let muted = Memo::new(move |_| app.voice.with(|v| v.muted));
    let deafened = Memo::new(move |_| app.voice.with(|v| v.deafened));
    let me = Memo::new(move |_| app.me());
    let choose = move |list: RwSignal<bool>| {
        app.load_devices();
        list.set(true);
    };
    // Правый клик по самой кнопке ведёт туда же, куда и стрелка рядом.
    let right_click = move |event: web_sys::MouseEvent, list| {
        event.prevent_default();
        choose(list);
    };
    view! {
        <div class="user-bar menu-anchor">
            {move || me.get().map(|user| {
                let id = user.id;
                view! {
                    <button
                        class="user-card"
                        title="Мой аккаунт"
                        on:click=move |_| app.dialog.set(Some(Dialog::Settings(None)))
                    >
                        <span class="with-status online" class:speaking=move || app.speaking.with(|s| s.contains(&id))>
                            <UserAvatar user=user.clone() />
                        </span>
                        <span class="user-name">{user.name}</span>
                    </button>
                }
            })}
            <span class="split" on:contextmenu=move |event| right_click(event, mic)>
                <IconButton
                    icon=Signal::derive(move || if muted.get() { Icon::MicOff } else { Icon::Mic })
                    label=Signal::derive(move || {
                        if muted.get() { "Включить микрофон" } else { "Выключить микрофон" }.to_owned()
                    })
                    active=muted
                    class="off"
                    on_press=move || app.act("set_muted", json!({ "muted": !muted.get_untracked() }))
                />
                <button class="split-arrow" title="Выбрать микрофон" on:click=move |_| choose(mic)>
                    <Glyph icon=Icon::Chevron />
                </button>
            </span>
            <span class="split" on:contextmenu=move |event| right_click(event, sound)>
                <IconButton
                    icon=Signal::derive(move || if deafened.get() { Icon::HeadphonesOff } else { Icon::Headphones })
                    label=Signal::derive(move || {
                        if deafened.get() { "Включить звук" } else { "Выключить звук" }.to_owned()
                    })
                    active=deafened
                    class="off"
                    on_press=move || app.act("set_deafened", json!({ "deafened": !deafened.get_untracked() }))
                />
                <button class="split-arrow" title="Выбрать наушники или колонки" on:click=move |_| choose(sound)>
                    <Glyph icon=Icon::Chevron />
                </button>
            </span>
            <IconButton
                icon=Icon::Settings
                label="Настройки"
                on_press=move || app.dialog.set(Some(Dialog::Settings(None)))
            />
            <Popover open=mic class="quick">
                <h3>"Микрофон"</h3>
                <Microphone />
                <MicTest />
                <h3>"Шумодав"</h3>
                <NoiseChoice />
                <h3>"Пресет голоса"</h3>
                <PresetChips />
                <button class="link" on:click=move |_| {
                    mic.set(false);
                    app.dialog.set(Some(Dialog::Settings(Some(Tab::Voice))));
                }>"Все настройки звука"</button>
            </Popover>
            <Popover open=sound class="quick">
                <h3>"Наушники и колонки"</h3>
                <Speakers />
                <Mixer />
                <button class="link" on:click=move |_| {
                    sound.set(false);
                    app.dialog.set(Some(Dialog::Settings(Some(Tab::Voice))));
                }>"Все настройки звука"</button>
            </Popover>
        </div>
    }
}
