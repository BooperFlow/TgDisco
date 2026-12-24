//! Состояние интерфейса и реакция на события бэкенда.

use std::time::Duration;

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tgd_shared::*;
use wasm_bindgen::prelude::Closure;

use crate::api;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Home,
    Server(i64),
}

#[derive(Clone, PartialEq)]
pub struct OpenChat {
    pub chat_id: i64,
    pub topic_id: Option<i32>,
    pub title: String,
    pub direct: bool,
    pub closed: bool,
}

impl OpenChat {
    pub fn holds(&self, message: &Message) -> bool {
        // Сообщения темы «General» приходят без номера темы, а сама она — первая.
        message.chat_id == self.chat_id
            && self.topic_id.is_none_or(|topic| message.topic_id.unwrap_or(1) == topic)
    }

    pub fn same(&self, chat_id: i64, topic_id: Option<i32>) -> bool {
        self.chat_id == chat_id && self.topic_id == topic_id
    }
}

#[derive(Clone, PartialEq)]
pub enum Screen {
    Empty,
    Chat(OpenChat),
    Stage,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Voice,
    Stream,
    Hotkeys,
    Overlay,
    Plugins,
    Account,
}

#[derive(Clone, PartialEq)]
pub enum Dialog {
    AddServer,
    AddChannel {
        server_id: i64,
    },
    Stream,
    /// Камер несколько — надо выбрать.
    Cameras(Vec<VideoSource>),
    Settings(Tab),
    ApprovePlugin(PluginManifest),
    Report,
    Picture {
        key: String,
        mime: String,
    },
}

#[derive(Clone, PartialEq)]
pub struct Toast {
    pub id: u64,
    pub error: bool,
    pub text: String,
}

#[derive(Clone, PartialEq)]
pub struct SlashCommand {
    pub plugin: String,
    pub name: String,
    pub description: String,
}

#[derive(Clone, PartialEq)]
pub struct TypingUser {
    chat_id: i64,
    topic_id: Option<i32>,
    user_id: i64,
    pub name: String,
}

#[derive(Clone, Copy)]
pub struct App {
    pub platform: RwSignal<PlatformInfo>,
    pub auth: RwSignal<AuthState>,
    pub settings: RwSignal<Settings>,
    pub devices: RwSignal<AudioDevices>,
    pub overview: RwSignal<Overview>,
    pub loaded: RwSignal<bool>,
    pub place: RwSignal<Place>,
    pub channels: RwSignal<Option<ServerChannels>>,
    pub screen: RwSignal<Screen>,
    pub messages: RwSignal<Vec<Message>>,
    pub history_state: RwSignal<History>,
    pub members: RwSignal<Vec<User>>,
    pub voice: RwSignal<VoiceState>,
    pub speaking: RwSignal<Vec<i64>>,
    pub level: RwSignal<MicLevel>,
    pub typing: RwSignal<Vec<TypingUser>>,
    pub plugins: RwSignal<Vec<PluginInfo>>,
    pub commands: RwSignal<Vec<SlashCommand>>,
    pub panel: RwSignal<Option<String>>,
    /// Открытое всплывающее меню: его первым закрывают Esc и «Назад».
    pub menu: RwSignal<Option<RwSignal<bool>>>,
    pub update: RwSignal<UpdateState>,
    pub dialog: RwSignal<Option<Dialog>>,
    pub toasts: RwSignal<Vec<Toast>>,
    /// На телефоне список каналов и чат показываются по очереди.
    pub detail_open: RwSignal<bool>,
    unsaved: RwSignal<u32>,
    reloading: RwSignal<bool>,
    counter: RwSignal<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum History {
    Loading,
    More,
    Full,
}

pub fn app() -> App {
    expect_context()
}

impl App {
    pub fn new() -> Self {
        Self {
            platform: RwSignal::default(),
            auth: RwSignal::new(AuthState::Connecting),
            settings: RwSignal::default(),
            devices: RwSignal::default(),
            overview: RwSignal::default(),
            loaded: RwSignal::new(false),
            place: RwSignal::new(Place::Home),
            channels: RwSignal::new(None),
            screen: RwSignal::new(Screen::Empty),
            messages: RwSignal::default(),
            history_state: RwSignal::new(History::Full),
            members: RwSignal::default(),
            voice: RwSignal::default(),
            speaking: RwSignal::default(),
            level: RwSignal::default(),
            typing: RwSignal::default(),
            plugins: RwSignal::default(),
            commands: RwSignal::default(),
            panel: RwSignal::new(None),
            menu: RwSignal::new(None),
            update: RwSignal::new(UpdateState::None),
            dialog: RwSignal::new(None),
            toasts: RwSignal::default(),
            detail_open: RwSignal::new(false),
            unsaved: RwSignal::new(0),
            reloading: RwSignal::new(false),
            counter: RwSignal::new(0),
        }
    }

    /// Читает всё, что нужно любому окну, и подписывается на события.
    pub fn start(self) {
        api::listen(EVENT_NAME, move |text| match serde_json::from_str(&text) {
            Ok(event) => self.handle(event),
            Err(error) => leptos::logging::error!("событие {text}: {error}"),
        });
        self.fetch("platform", json!({}), move |v| self.platform.set(v));
        self.fetch("settings", json!({}), move |v| self.settings.set(v));
        self.fetch("voice_state", json!({}), move |v| self.voice.set(v));
        self.fetch("auth_state", json!({}), move |v| self.signed(v));
    }

    /// Дополнительная работа главного окна: оверлею она не нужна.
    pub fn start_main(self) {
        self.load_devices();
        self.load_plugins();
        self.fetch("update_state", json!({}), move |state| self.update.set(state));
        set_interval(move || self.poll_presence(), Duration::from_secs(10));
    }

    // ------------------------------------------------------------ помощники

    pub fn fetch<T: DeserializeOwned + 'static>(
        self,
        command: &'static str,
        args: Value,
        then: impl FnOnce(T) + 'static,
    ) {
        spawn_local(async move {
            match api::call(command, args).await {
                Ok(value) => then(value),
                Err(error) => self.toast(true, error),
            }
        });
    }

    /// Команда, от которой нужен только успех; ошибка появится всплывающим сообщением.
    pub fn act(self, command: &'static str, args: Value) {
        self.fetch(command, args, |_: Value| {});
    }

    pub fn toast(self, error: bool, text: impl Into<String>) {
        let id = self.counter.get_untracked() + 1;
        self.counter.set(id);
        let text = text.into();
        self.toasts.update(|toasts| {
            toasts.retain(|toast| toast.text != text);
            toasts.push(Toast { id, error, text });
            if toasts.len() > 4 {
                toasts.remove(0);
            }
        });
        let shown = Duration::from_secs(if error { 8 } else { 5 });
        set_timeout(move || self.toasts.update(|t| t.retain(|toast| toast.id != id)), shown);
    }

    /// Закрывает всплывающее меню, если оно открыто.
    pub fn close_menu(self) -> bool {
        let menu = self.menu.get_untracked();
        if let Some(open) = menu {
            open.try_set(false);
            self.menu.set(None);
        }
        menu.is_some()
    }

    pub fn copy(self, text: String) {
        let _ = api::copy_text(&text);
        self.toast(false, "Скопировано");
    }

    pub fn me(self) -> Option<User> {
        match self.auth.get() {
            AuthState::Ready { me } => Some(me),
            _ => None,
        }
    }

    // ------------------------------------------------------------ настройки

    /// Меняет настройки сразу на экране, а сохраняет после паузы: ползунки шлют десятки правок.
    pub fn change(self, edit: impl FnOnce(&mut Settings)) {
        self.settings.update(edit);
        self.unsaved.update(|n| *n += 1);
        let version = self.unsaved.get_untracked();
        set_timeout(
            move || {
                if self.unsaved.get_untracked() != version {
                    return;
                }
                let settings = self.settings.get_untracked();
                spawn_local(async move {
                    let saved =
                        api::call::<Value>("update_settings", json!({ "settings": settings }))
                            .await;
                    if self.unsaved.get_untracked() == version {
                        self.unsaved.set(0);
                    }
                    if let Err(error) = saved {
                        self.toast(true, error);
                        self.fetch("settings", json!({}), move |v| self.settings.set(v));
                    }
                });
            },
            Duration::from_millis(150),
        );
    }

    pub fn load_devices(self) {
        self.fetch("devices", json!({}), move |v| self.devices.set(v));
    }

    // ------------------------------------------------------------ серверы и чаты

    fn signed(self, state: AuthState) {
        let ready = matches!(state, AuthState::Ready { .. });
        self.auth.set(state);
        if ready {
            self.reload();
        } else {
            self.loaded.set(false);
            self.overview.set(Overview::default());
            self.channels.set(None);
            self.place.set(Place::Home);
            self.screen.set(Screen::Empty);
            self.detail_open.set(false);
        }
    }

    pub fn reload(self) {
        // События о переменах приходят пачками; одного запроса на пачку достаточно.
        if self.reloading.get_untracked() || api::window_label() != "main" {
            return;
        }
        self.reloading.set(true);
        let delay = if self.loaded.get_untracked() { 800 } else { 0 };
        set_timeout(
            move || {
                spawn_local(async move {
                    self.reloading.set(false);
                    match api::call("overview", json!({})).await {
                        Ok(overview) => self.overview.set(overview),
                        Err(error) => self.toast(true, error),
                    }
                    self.loaded.set(true);
                });
            },
            Duration::from_millis(delay),
        );
    }

    pub fn go(self, place: Place) {
        if self.place.get_untracked() == place {
            return;
        }
        self.place.set(place);
        self.channels.set(None);
        self.members.set(Vec::new());
        self.screen.set(Screen::Empty);
        self.detail_open.set(false);
        if let Place::Server(server_id) = place {
            self.load_channels(server_id, true);
            self.fetch("members", json!({ "serverId": server_id }), move |members| {
                if self.place.get_untracked() == place {
                    self.members.set(members);
                }
            });
        }
    }

    pub fn load_channels(self, server_id: i64, open_first: bool) {
        self.fetch("channels", json!({ "serverId": server_id }), move |new: ServerChannels| {
            if self.place.get_untracked() != Place::Server(server_id) {
                return;
            }
            let first = new.text.first().cloned();
            self.channels.update(|channels| {
                let mut new = new;
                // Список тех, кто в каналах, придёт позже — до тех пор держим прежний.
                for old in channels.iter().flat_map(|c| &c.voice) {
                    if let Some(channel) = new.voice.iter_mut().find(|c| c.topic_id == old.topic_id)
                    {
                        channel.participants.clone_from(&old.participants);
                        channel.active = old.active;
                    }
                }
                *channels = Some(new);
            });
            self.poll_presence();
            if open_first
                && !self.platform.get_untracked().mobile
                && let Some(channel) = first
            {
                self.open_channel(&channel);
                // В узком окне первым делом нужен список каналов, а не чат.
                self.detail_open.set(false);
            }
        });
    }

    /// Перечитывает каналы после создания нового. Telegram не всегда сразу отдаёт свежую тему
    /// в общем списке, поэтому спрашиваем, пока она там не появится.
    pub fn expect_channel(self, server_id: i64, topic_id: i32) {
        self.load_channels(server_id, false);
        for pause in [1_000, 3_000, 7_000] {
            set_timeout(
                move || {
                    let known = self.channels.with_untracked(|channels| {
                        channels.iter().any(|c| {
                            c.text.iter().any(|c| c.topic_id == Some(topic_id))
                                || c.voice.iter().any(|c| c.topic_id == Some(topic_id))
                        })
                    });
                    if !known && self.place.get_untracked() == Place::Server(server_id) {
                        self.load_channels(server_id, false);
                    }
                },
                Duration::from_millis(pause),
            );
        }
    }

    pub fn open_channel(self, channel: &TextChannel) {
        self.open(OpenChat {
            chat_id: channel.server_id,
            topic_id: channel.topic_id,
            title: channel.name.clone(),
            direct: false,
            closed: channel.closed,
        });
    }

    pub fn open(self, chat: OpenChat) {
        self.detail_open.set(true);
        if self.screen.get_untracked() == Screen::Chat(chat.clone()) {
            return;
        }
        self.messages.set(Vec::new());
        self.screen.set(Screen::Chat(chat.clone()));
        self.load_history(chat, None);
    }

    pub fn current_chat(self) -> Option<OpenChat> {
        match self.screen.get_untracked() {
            Screen::Chat(chat) => Some(chat),
            _ => None,
        }
    }

    pub fn load_older(self) {
        let Some(chat) = self.current_chat() else { return };
        if self.history_state.get_untracked() == History::More {
            let before = self.messages.with_untracked(|m| m.first().map(|m| m.id));
            self.load_history(chat, before);
        }
    }

    fn load_history(self, chat: OpenChat, before: Option<i32>) {
        self.history_state.set(History::Loading);
        spawn_local(async move {
            let args =
                json!({ "chatId": chat.chat_id, "topicId": chat.topic_id, "before": before });
            let page = api::call::<Vec<Message>>("history", args).await;
            // Пока грузилось, могли открыть другой чат.
            if self.current_chat().as_ref() != Some(&chat) {
                return;
            }
            match page {
                Ok(page) => {
                    let done = page.len() < 20;
                    self.history_state.set(if done { History::Full } else { History::More });
                    self.messages.update(|messages| {
                        let mut all = page;
                        all.retain(|m| messages.iter().all(|known| known.id != m.id));
                        all.append(messages);
                        *messages = all;
                    });
                    if before.is_none() {
                        self.read();
                    }
                }
                Err(error) => {
                    self.history_state.set(History::Full);
                    self.toast(true, error);
                }
            }
        });
    }

    /// Отмечает открытый чат прочитанным.
    pub fn read(self) {
        let Some(chat) = self.current_chat() else { return };
        let Some(last) = self.messages.with_untracked(|m| m.last().map(|m| m.id)) else { return };
        self.count_unread(&chat, |unread| *unread = 0);
        let args = json!({ "chatId": chat.chat_id, "topicId": chat.topic_id, "upTo": last });
        spawn_local(async move {
            let _ = api::call::<Value>("mark_read", args).await;
        });
    }

    fn count_unread(self, chat: &OpenChat, edit: impl Fn(&mut i32)) {
        if chat.direct {
            self.overview.update(|overview| {
                overview
                    .directs
                    .iter_mut()
                    .filter(|d| d.id == chat.chat_id)
                    .for_each(|d| edit(&mut d.unread));
            });
            return;
        }
        let mut left = 0;
        self.channels.update(|channels| {
            for channel in channels.iter_mut().flat_map(|c| &mut c.text) {
                if chat.same(channel.server_id, channel.topic_id) {
                    edit(&mut channel.unread);
                    channel.mentions = channel.mentions.min(channel.unread);
                }
                left += channel.unread;
            }
        });
        self.overview.update(|overview| {
            overview
                .servers
                .iter_mut()
                .filter(|s| s.id == chat.chat_id)
                .for_each(|s| s.unread = left);
        });
    }

    pub fn accept(self, message: Message) {
        let open = self.current_chat().filter(|chat| chat.holds(&message));
        let outgoing = message.outgoing;
        self.typing.update(|typing| typing.retain(|t| t.user_id != message.author.id));
        if open.is_some() {
            let mut known = false;
            self.messages.update(|messages| {
                known = messages.iter().any(|m| m.id == message.id);
                if !known {
                    let mut message = message.clone();
                    fill_reply(&mut message, messages);
                    messages.push(message);
                }
            });
            if !known && !outgoing {
                self.read();
            }
            return;
        }
        if outgoing || message.service {
            return;
        }
        let mut found = false;
        self.overview.update(|overview| {
            if let Some(direct) = overview.directs.iter_mut().find(|d| d.id == message.chat_id) {
                direct.unread += 1;
                direct.last_message = message.text.lines().next().unwrap_or_default().into();
                found = true;
            }
            if let Some(server) = overview.servers.iter_mut().find(|s| s.id == message.chat_id) {
                server.unread += 1;
                found = true;
            }
        });
        self.channels.update(|channels| {
            let channel = channels
                .iter_mut()
                .flat_map(|c| &mut c.text)
                .filter(|c| c.server_id == message.chat_id)
                .find(|c| c.topic_id.is_none_or(|t| message.topic_id.unwrap_or(1) == t));
            if let Some(channel) = channel {
                channel.unread += 1;
            }
        });
        if !found && message.chat_id > 0 {
            self.reload();
        }
    }

    // ------------------------------------------------------------ голос

    fn poll_presence(self) {
        let Place::Server(server_id) = self.place.get_untracked() else { return };
        let rooms: Vec<i64> = self.channels.with_untracked(|channels| {
            channels.iter().flat_map(|c| &c.voice).filter_map(|c| c.room_id).collect()
        });
        if rooms.is_empty() {
            return;
        }
        #[derive(serde::Deserialize)]
        struct Presence {
            room_id: i64,
            active: bool,
            users: Vec<User>,
        }
        spawn_local(async move {
            let answer =
                api::call::<Vec<Presence>>("voice_presence", json!({ "rooms": rooms })).await;
            let Ok(presence) = answer else { return };
            if self.place.get_untracked() != Place::Server(server_id) {
                return;
            }
            self.channels.update(|channels| {
                for room in presence {
                    for channel in channels.iter_mut().flat_map(|c| &mut c.voice) {
                        if channel.room_id == Some(room.room_id) {
                            channel.active = room.active;
                            channel.participants.clone_from(&room.users);
                        }
                    }
                }
            });
        });
    }

    pub fn join(self, channel: &VoiceChannel) {
        let voice = self.voice.get_untracked();
        let here = voice.status != VoiceStatus::Idle
            && voice.server_id == Some(channel.server_id)
            && voice.topic_id == channel.topic_id;
        self.screen.set(Screen::Stage);
        self.detail_open.set(true);
        if here {
            return;
        }
        let args = json!({
            "serverId": channel.server_id,
            "topicId": channel.topic_id,
            "name": channel.name,
        });
        let server_id = channel.server_id;
        let known = channel.room_id.is_some();
        self.fetch("join_voice", args, move |_: Value| {
            if !known {
                self.load_channels(server_id, false);
            }
        });
    }

    // ------------------------------------------------------------ плагины

    pub fn load_plugins(self) {
        self.fetch("plugins", json!({}), move |plugins: Vec<PluginInfo>| {
            let running: Vec<_> = plugins
                .iter()
                .filter(|p| p.enabled && p.manifest.main.is_some())
                .map(|p| json!({ "id": p.manifest.id, "version": p.manifest.version }))
                .collect();
            let themes: Vec<_> = plugins.iter().filter_map(|p| p.style.as_deref()).collect();
            api::apply_themes(&themes.join("\n"));
            self.commands.update(|commands| {
                commands.retain(|c| running.iter().any(|p| p["id"] == c.plugin.as_str()));
            });
            if let Some(panel) = self.panel.get_untracked()
                && running.iter().all(|p| p["id"] != panel.as_str())
            {
                self.panel.set(None);
            }
            let on_command = Closure::new(move |plugin, name: String, description| {
                self.commands.update(|commands| {
                    // Чужую команду перехватить нельзя: кто первый объявил, того и команда.
                    if commands.iter().all(|c| c.name != name) {
                        commands.push(SlashCommand { plugin, name, description });
                    }
                });
            });
            api::sync_plugins(&Value::from(running).to_string(), &on_command);
            on_command.forget();
            self.plugins.set(plugins);
        });
    }

    fn tell_plugins(self, event: &AppEvent) {
        self.plugins.with_untracked(|plugins| {
            for plugin in plugins.iter().filter(|p| p.enabled && p.manifest.main.is_some()) {
                if let Some(event) = plugin_event(event, &plugin.manifest.permissions)
                    && let Ok(event) = serde_json::to_string(&event)
                {
                    api::plugin_event(&plugin.manifest.id, &event);
                }
            }
        });
    }

    // ------------------------------------------------------------ события

    fn handle(self, event: AppEvent) {
        self.tell_plugins(&event);
        match event {
            AppEvent::Auth(state) => self.signed(state),
            AppEvent::ServersChanged => self.reload(),
            AppEvent::ChannelsChanged { server_id } => {
                let here = move || self.place.get_untracked() == Place::Server(server_id);
                if here() {
                    self.load_channels(server_id, false);
                    // Новость о теме бывает раньше, чем сама тема попадает в общий список.
                    set_timeout(
                        move || {
                            if here() {
                                self.load_channels(server_id, false);
                            }
                        },
                        Duration::from_secs(2),
                    );
                }
            }
            AppEvent::NewMessage(message) => self.accept(message),
            AppEvent::MessageEdited(message) => self.messages.update(|messages| {
                if let Some(index) =
                    messages.iter().position(|m| m.id == message.id && m.chat_id == message.chat_id)
                {
                    let mut message = message;
                    fill_reply(&mut message, messages);
                    messages[index] = message;
                }
            }),
            AppEvent::MessagesDeleted { chat_id, ids } => {
                // У лички и простых групп номера сообщений общие, поэтому чат не указан.
                let here = self.current_chat().is_some_and(|chat| match chat_id {
                    Some(id) => chat.chat_id == id,
                    None => chat.chat_id > -1_000_000_000_000,
                });
                if here {
                    self.messages.update(|m| m.retain(|m| !ids.contains(&m.id)));
                }
            }
            AppEvent::Typing { chat_id, topic_id, user_id, name } => {
                self.typing.update(|typing| {
                    typing.retain(|t| t.user_id != user_id);
                    typing.push(TypingUser { chat_id, topic_id, user_id, name });
                });
                set_timeout(
                    move || self.typing.update(|t| t.retain(|t| t.user_id != user_id)),
                    Duration::from_secs(6),
                );
            }
            AppEvent::UserStatus { user_id, online } => {
                self.members.update(|members| {
                    members.iter_mut().filter(|u| u.id == user_id).for_each(|u| u.online = online);
                });
                self.overview.update(|overview| {
                    overview
                        .directs
                        .iter_mut()
                        .filter(|d| d.id == user_id)
                        .for_each(|d| d.user.online = online);
                });
            }
            AppEvent::Voice(state) => {
                if state.status == VoiceStatus::Idle && self.screen.get_untracked() == Screen::Stage
                {
                    self.screen.set(Screen::Empty);
                    self.detail_open.set(false);
                }
                let left = state.status == VoiceStatus::Idle
                    && self.voice.with_untracked(|v| v.status != VoiceStatus::Idle);
                self.voice.set(state);
                if left {
                    // Иначе после выхода своё имя висело бы в канале до следующего опроса.
                    self.poll_presence();
                }
            }
            AppEvent::Speaking(ids) => self.speaking.set(ids),
            AppEvent::MicLevel(level) => self.level.set(level),
            AppEvent::SettingsChanged(settings) => {
                // Свои же правки возвращаются эхом; более свежие им не перебить.
                if self.unsaved.get_untracked() == 0 {
                    self.settings.set(settings);
                }
            }
            AppEvent::PluginsChanged => {
                if api::window_label() == "main" {
                    self.load_plugins();
                }
            }
            AppEvent::Update(state) => self.update.set(state),
            AppEvent::DevicesChanged => self.load_devices(),
            AppEvent::Notice { error, text } => self.toast(error, text),
        }
    }

    /// Кто печатает в открытом чате.
    pub fn typing_here(self) -> Vec<String> {
        let Screen::Chat(chat) = self.screen.get() else { return Vec::new() };
        self.typing
            .get()
            .into_iter()
            .filter(|t| t.chat_id == chat.chat_id && (chat.direct || t.topic_id == chat.topic_id))
            .map(|t| t.name)
            .collect()
    }
}

fn fill_reply(message: &mut Message, known: &[Message]) {
    if let Some(reply) = &mut message.reply_to
        && let Some(original) = known.iter().find(|m| m.id == reply.id)
    {
        reply.author.clone_from(&original.author.name);
        reply.text = original.text.lines().next().unwrap_or_default().into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(chat_id: i64, topic_id: Option<i32>) -> Message {
        serde_json::from_value(json!({
            "id": 1, "chat_id": chat_id, "topic_id": topic_id, "text": "", "entities": [],
            "author": { "id": 5, "name": "A", "username": null, "online": false, "bot": false,
                        "avatar": null },
            "date": 0, "edited": false, "outgoing": false, "reply_to": null,
            "attachment": null, "reactions": [], "service": false,
        }))
        .unwrap()
    }

    #[test]
    fn messages_land_in_their_topic() {
        let chat = |topic_id| OpenChat {
            chat_id: -100,
            topic_id,
            title: String::new(),
            direct: false,
            closed: false,
        };
        assert!(chat(Some(1)).holds(&message(-100, None)), "без темы — это General");
        assert!(chat(Some(7)).holds(&message(-100, Some(7))));
        assert!(!chat(Some(7)).holds(&message(-100, None)));
        assert!(chat(None).holds(&message(-100, None)));
        assert!(!chat(None).holds(&message(-200, None)));
    }

    #[test]
    fn settings_round_trip_inside_events() {
        let mut settings = Settings::default();
        settings.user_volumes.insert(123456789, 0.5);
        let text = serde_json::to_string(&AppEvent::SettingsChanged(settings.clone())).unwrap();
        let AppEvent::SettingsChanged(back) = serde_json::from_str(&text).unwrap() else {
            panic!("не то событие");
        };
        assert_eq!(back, settings);
    }
}
