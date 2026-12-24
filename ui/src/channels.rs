//! Левая часть окна: серверы, каналы и панель голоса.

use leptos::prelude::*;
use serde_json::{Value, json};
use tgd_shared::{
    AudioDevice, DirectChat, NoiseSuppression, Preset, Server, TextChannel, UpdateState,
    VoiceChannel, VoiceStatus,
};

use crate::state::{Dialog, OpenChat, Place, Screen, Tab, app};
use crate::widgets::{
    Avatar, Badge, Glyph, Icon, IconButton, Popover, Slider, UserAvatar, percent,
};

#[component]
pub fn Rail() -> impl IntoView {
    let app = app();
    let unread =
        Memo::new(move |_| app.overview.with(|o| o.directs.iter().map(|d| d.unread).sum::<i32>()));
    view! {
        <nav class="rail" aria-label="Серверы">
            <button
                class="rail-item home"
                class:selected=move || app.place.get() == Place::Home
                title="Личные сообщения"
                on:click=move |_| app.go(Place::Home)
            >
                <Glyph icon=Icon::Chat />
                {move || view! { <Badge count=unread.get() /> }}
            </button>
            <hr />
            <For
                each=move || app.overview.get().servers
                key=|s| (s.id, s.title.clone(), s.unread > 0, s.mentions, s.avatar.clone(), s.call_active)
                let:server
            >
                <ServerButton server />
            </For>
            <button
                class="rail-item add"
                title="Добавить сервер"
                on:click=move |_| app.dialog.set(Some(Dialog::AddServer))
            >
                <Glyph icon=Icon::Plus />
            </button>
        </nav>
    }
}

#[component]
fn ServerButton(server: Server) -> impl IntoView {
    let app = app();
    let place = Place::Server(server.id);
    view! {
        <button
            class="rail-item"
            class:selected=move || app.place.get() == place
            class:unread={server.unread > 0}
            title=server.title.clone()
            on:click=move |_| app.go(place)
        >
            <Avatar id=server.id name=server.title.clone() key=server.avatar.clone() />
            <Badge count=server.mentions />
            {server.call_active.then(|| view! {
                <span class="live-mark" title="Идёт голосовой чат"><Glyph icon=Icon::Speaker /></span>
            })}
        </button>
    }
}

#[component]
pub fn Sidebar() -> impl IntoView {
    let app = app();
    view! {
        <aside class="sidebar">
            <div class="sidebar-scroll">
                {move || match app.place.get() {
                    Place::Home => view! { <Directs /> }.into_any(),
                    Place::Server(id) => view! { <Channels id /> }.into_any(),
                }}
            </div>
            <CrashBar />
            <UpdateBar />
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
            each=move || app.overview.get().directs
            key=|d| (d.id, d.unread, d.user.online, d.last_message.clone(), d.user.avatar.clone())
            let:direct
        >
            <DirectRow direct />
        </For>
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
            class:selected=move || matches!(app.screen.get(), Screen::Chat(chat) if chat.chat_id == id)
            on:click=move |_| app.open(OpenChat {
                chat_id: id,
                topic_id: None,
                title: title.clone(),
                direct: true,
                closed: false,
            })
        >
            <span class="with-status" class:online=direct.user.online>
                <UserAvatar user=direct.user.clone() />
            </span>
            <span class="direct-text">
                <span>{direct.user.name}</span>
                <small>{direct.last_message}</small>
            </span>
            <Badge count=direct.unread />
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
            <button class="server-menu" on:click=move |_| menu.update(|open| *open = !*open)>
                <strong>{move || server.get().map(|s| s.title)}</strong>
                <Glyph icon=Icon::Chevron />
            </button>
            <Popover open=menu class="menu">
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
                    app.fetch("leave_server", json!({ "serverId": id }), move |_: Value| {
                        app.go(Place::Home);
                        app.reload();
                    });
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
                key=|c| (c.topic_id, c.name.clone(), c.unread, c.closed)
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
    view! {
        <button
            class="channel"
            class:unread=channel.unread != 0
            class:selected=move || {
                matches!(app.screen.get(), Screen::Chat(chat) if chat.same(server_id, topic_id))
            }
            on:click=move |_| app.open_channel(&opened)
        >
            <span class="hash">"#"</span>
            <span class="channel-name">{channel.name}</span>
            <Badge count=channel.unread />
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
    view! {
        <button class="channel voice" class:selected=move || mine.get() on:click=move |_| app.join(&joined)>
            <Glyph icon=Icon::Speaker />
            <span class="channel-name">{channel.name}</span>
        </button>
        <div class="voice-people">
            <For each=move || people.get() key=|(user, muted, live)| (user.id, *muted, *live) let:person>
                {
                    let (user, muted, live) = person;
                    let id = user.id;
                    view! {
                        <div class="voice-person" class:speaking=move || mine.get() && app.speaking.with(|s| s.contains(&id))>
                            <UserAvatar user=user.clone() />
                            <span>{user.name}</span>
                            {live.then(|| view! { <span class="on-air">"в эфире"</span> })}
                            {muted.then(|| view! { <Glyph icon=Icon::MicOff /> })}
                        </div>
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
fn UpdateBar() -> impl IntoView {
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
                <button class="voice-status" class:ok=connected on:click=move |_| {
                    app.screen.set(Screen::Stage);
                    app.detail_open.set(true);
                }>
                    <strong>{move || match voice.with(|v| v.status) {
                        VoiceStatus::Connected => "Голос подключён",
                        VoiceStatus::Reconnecting => "Восстанавливаем связь…",
                        _ => "Подключаемся…",
                    }}</strong>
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
                    label="Выйти из канала"
                    class="danger"
                    on_press=move || app.act("leave_voice", json!({}))
                />
            </div>
        </Show>
    }
}

/// Своя карточка с микрофоном и наушниками. Стрелки рядом с ними меняют устройства в два клика.
#[component]
fn UserBar() -> impl IntoView {
    let app = app();
    let (inputs, outputs) = (RwSignal::new(false), RwSignal::new(false));
    let muted = Memo::new(move |_| app.voice.with(|v| v.muted));
    let deafened = Memo::new(move |_| app.voice.with(|v| v.deafened));
    let me = Memo::new(move |_| app.me());
    view! {
        <div class="user-bar">
            {move || me.get().map(|user| {
                let id = user.id;
                view! {
                    <span class="with-status online" class:speaking=move || app.speaking.with(|s| s.contains(&id))>
                        <UserAvatar user=user.clone() />
                    </span>
                    <span class="user-name">{user.name}</span>
                }
            })}
            <div class="split menu-anchor">
                <IconButton
                    icon=Signal::derive(move || if muted.get() { Icon::MicOff } else { Icon::Mic })
                    label=Signal::derive(move || {
                        if muted.get() { "Включить микрофон" } else { "Выключить микрофон" }.to_owned()
                    })
                    active=muted
                    class="off"
                    on_press=move || app.act("set_muted", json!({ "muted": !muted.get_untracked() }))
                />
                <button class="split-arrow" title="Микрофон и шумодав" on:click=move |_| {
                    app.load_devices();
                    inputs.set(true);
                }><Glyph icon=Icon::Chevron /></button>
                <Popover open=inputs class="quick">
                    <QuickInput />
                </Popover>
            </div>
            <div class="split menu-anchor">
                <IconButton
                    icon=Signal::derive(move || if deafened.get() { Icon::HeadphonesOff } else { Icon::Headphones })
                    label=Signal::derive(move || {
                        if deafened.get() { "Включить звук" } else { "Выключить звук" }.to_owned()
                    })
                    active=deafened
                    class="off"
                    on_press=move || app.act("set_deafened", json!({ "deafened": !deafened.get_untracked() }))
                />
                <button class="split-arrow" title="Куда выводить звук" on:click=move |_| {
                    app.load_devices();
                    outputs.set(true);
                }><Glyph icon=Icon::Chevron /></button>
                <Popover open=outputs class="quick">
                    <QuickOutput />
                </Popover>
            </div>
            <IconButton
                icon=Icon::Settings
                label="Настройки"
                on_press=move || app.dialog.set(Some(Dialog::Settings(Tab::Voice)))
            />
        </div>
    }
}

/// Список устройств радиокнопками. `None` — «как в системе».
#[component]
pub fn DeviceList(
    #[prop(into)] devices: Signal<Vec<AudioDevice>>,
    #[prop(into)] chosen: Signal<Option<String>>,
    on_choose: impl Fn(Option<String>) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let options = move || {
        let devices = devices.get();
        let default = devices.iter().find(|d| d.is_default).map(|d| d.name.clone());
        let system = match default {
            Some(name) => format!("Как в системе — {name}"),
            None => "Как в системе".into(),
        };
        let mut options = vec![(None, system)];
        options.extend(devices.into_iter().map(|d| (Some(d.id), d.name)));
        // Выбранное, но отключённое устройство не должно молча исчезнуть.
        if let Some(id) = chosen.get()
            && options.iter().all(|(known, _)| known.as_ref() != Some(&id))
        {
            options.push((Some(id), "Выбранное устройство отключено".into()));
        }
        options
    };
    view! {
        <div class="devices" role="radiogroup">
            <For each=options key=Clone::clone let:option>
                {
                    let (id, name) = option;
                    let choice = id.clone();
                    let current = id.clone();
                    let selected = Signal::derive(move || chosen.get() == current);
                    view! {
                        <button
                            role="radio"
                            class:selected=move || selected.get()
                            aria-checked=move || selected.get().to_string()
                            on:click=move |_| on_choose(choice.clone())
                        >{name}</button>
                    }
                }
            </For>
        </div>
    }
}

#[component]
fn QuickInput() -> impl IntoView {
    let app = app();
    view! {
        <h3>"Микрофон"</h3>
        <DeviceList
            devices=Signal::derive(move || app.devices.get().inputs)
            chosen=Signal::derive(move || app.settings.with(|s| s.audio.input.clone()))
            on_choose=move |id| app.change(|s| s.audio.input = id)
        />
        <h3>"Шумодав"</h3>
        <NoiseChoice />
        <h3>"Пресет"</h3>
        <PresetChips />
    }
}

#[component]
fn QuickOutput() -> impl IntoView {
    let app = app();
    view! {
        <h3>"Наушники и колонки"</h3>
        <DeviceList
            devices=Signal::derive(move || app.devices.get().outputs)
            chosen=Signal::derive(move || app.settings.with(|s| s.audio.output.clone()))
            on_choose=move |id| app.change(|s| s.audio.output = id)
        />
        <Slider
            label="Общая громкость"
            value=Signal::derive(move || app.settings.with(|s| s.audio.output_volume))
            min=0.0
            max=2.0
            step=0.05
            format=percent
            on_change=move |value| app.change(|s| s.audio.output_volume = value)
        />
    }
}

#[component]
pub fn NoiseChoice() -> impl IntoView {
    let app = app();
    view! {
        <div class="segments">
            {NoiseSuppression::ALL.map(|noise| view! {
                <button
                    class:selected=move || app.settings.with(|s| s.audio.processing.noise == noise)
                    on:click=move |_| app.change(|s| s.audio.processing.noise = noise)
                >{noise.label()}</button>
            }).collect_view()}
        </div>
    }
}

#[component]
pub fn PresetChips() -> impl IntoView {
    let app = app();
    view! {
        <div class="chips">
            {Preset::ALL.map(|preset| view! {
                <button
                    title=preset.description()
                    class:selected=move || app.settings.with(|s| s.audio.processing == preset.processing())
                    on:click=move |_| app.change(|s| s.audio.processing = preset.processing())
                >{preset.label()}</button>
            }).collect_view()}
            <For
                each=move || app.settings.get().audio.custom_presets
                key=|p| (p.name.clone(), format!("{:?}", p.processing))
                let:preset
            >
                {
                    let (shown, applied) = (preset.processing.clone(), preset.processing);
                    view! {
                        <button
                            class:selected=move || app.settings.with(|s| s.audio.processing == shown)
                            on:click=move |_| {
                                let processing = applied.clone();
                                app.change(|s| s.audio.processing = processing);
                            }
                        >{preset.name}</button>
                    }
                }
            </For>
        </div>
    }
}
