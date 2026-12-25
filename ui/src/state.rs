//! Состояние интерфейса и реакция на события бэкенда.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tgd_shared::*;
use wasm_bindgen::prelude::Closure;

use crate::api;
use crate::outgoing::Outgoing;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Home,
    Archive,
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
    /// Личный чат с человеком.
    pub fn person(id: i64, name: String) -> Self {
        Self { chat_id: id, topic_id: None, title: name, direct: true, closed: false }
    }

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
    Account,
    Notifications,
    Privacy,
    Devices,
    Chats,
    Storage,
    Voice,
    Stream,
    Hotkeys,
    Overlay,
    System,
    Plugins,
    About,
}

/// То, что нельзя вернуть одним нажатием: сначала спрашиваем.
#[derive(Clone, PartialEq)]
pub enum Action {
    Leave {
        id: i64,
        title: String,
    },
    Remove {
        group: i64,
        user: User,
        ban: bool,
    },
    Block(User),
    DeleteMessage {
        chat: i64,
        id: i32,
    },
    /// `None` — все сеансы, кроме этого.
    EndSession(Option<Device>),
    DisconnectSites,
    RemovePhoto,
    ResetNotifications,
    ResetSettings,
    LogOut,
}

/// На чём открыли контекстное меню.
#[derive(Clone, PartialEq)]
pub enum Target {
    Server(i64),
    Folder(u32),
    Direct(i64),
    Person { user: User, group: Option<i64> },
    Channel(Channel),
}

/// Канал сервера, с которым что-то делают.
#[derive(Clone, PartialEq)]
pub struct Channel {
    pub server_id: i64,
    pub topic_id: Option<i32>,
    pub voice: bool,
    pub name: String,
    pub muted: bool,
}

#[derive(Clone, PartialEq)]
pub struct Menu {
    pub x: i32,
    pub y: i32,
    pub target: Target,
}

#[derive(Clone, PartialEq)]
pub enum Dialog {
    AddServer,
    AddChannel {
        server_id: i64,
    },
    RenameChannel(Channel),
    /// Файл перед отправкой; сам он лежит в `App::outgoing`.
    SendFile,
    Stream,
    /// Камер несколько — надо выбрать.
    Cameras(Vec<VideoSource>),
    /// `None` — с начала: на телефоне это список разделов.
    Settings(Option<Tab>),
    Proxy,
    ApprovePlugin(PluginManifest),
    Report,
    /// Фото или видео во всё окно; `id` — сообщение, чтобы листать соседние.
    Viewer {
        id: i32,
        attachment: Attachment,
    },
    Profile(i64),
    Group(i64),
    Folder(u32),
    Confirm(Action),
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
    pub context: RwSignal<Option<Menu>>,
    /// Ключ голосового или трека, который сейчас звучит: одновременно играет один.
    pub playing: RwSignal<Option<String>>,
    /// Проигрыватель Android; на компьютерах всегда пуст.
    pub player: RwSignal<Option<PlayerState>>,
    /// Тема, которую надо открыть, как только загрузятся каналы сервера.
    wanted: RwSignal<Option<Option<i32>>>,
    pub update: RwSignal<UpdateState>,
    pub dialog: RwSignal<Option<Dialog>>,
    pub toasts: RwSignal<Vec<Toast>>,
    /// На телефоне список каналов и чат показываются по очереди.
    pub detail_open: RwSignal<bool>,
    /// Платный ли сейчас интернет.
    metered: RwSignal<bool>,
    unsaved: RwSignal<u32>,
    reloading: RwSignal<bool>,
    /// Недописанное: чат можно свернуть и вернуться к тексту.
    pub drafts: StoredValue<HashMap<(i64, Option<i32>), String>>,
    /// Есть ли связь с Telegram.
    pub link: RwSignal<bool>,
    /// Связь вернулась, пока окно было в стороне: перечитаем, когда на него посмотрят.
    stale: RwSignal<bool>,
    /// Чаты, где что-то случилось, пока шёл свежий список: он мог этого не застать.
    touched: StoredValue<HashSet<i64>>,
    counter: RwSignal<u64>,
    /// Кто сейчас звонит нам.
    pub ringing: RwSignal<Option<IncomingCall>>,
    /// Когда люди были в сети, самое свежее.
    pub seen: RwSignal<HashMap<i64, Seen>>,
    /// Тикает раз в полминуты: «5 минут назад» должно стареть само.
    pub clock: RwSignal<u32>,
    pub outgoing: StoredValue<Option<Outgoing>, LocalStorage>,
    /// Эмодзи из наборов Telegram, о которых уже известно, чем их рисовать.
    pub emoji: RwSignal<HashMap<String, CustomEmoji>>,
    /// Те, о которых спросили, и те, о которых спросим через мгновение, все разом.
    emoji_asked: StoredValue<(HashSet<String>, Vec<String>)>,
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

/// Учитывает новое сообщение в списке чатов: строка с ним поднимается наверх, как в Telegram.
/// `false` — оно там уже учтено.
fn take_in(overview: &mut Overview, message: &Message, unread: bool) -> bool {
    let directs = &mut overview.directs;
    if let Some(at) = directs.iter().position(|d| d.id == message.chat_id) {
        let direct = &mut directs[at];
        if message.id <= direct.last_id {
            return false;
        }
        direct.last_id = message.id;
        direct.last_message = preview(message);
        direct.unread += i32::from(unread);
        raise(directs, at);
    }
    if let Some(server) = overview.servers.iter_mut().find(|s| s.id == message.chat_id) {
        if message.id <= server.last_id {
            return false;
        }
        server.last_id = message.id;
        server.unread += i32::from(unread);
        server.mentions += i32::from(unread && message.mentioned);
    }
    true
}

/// Поднимает диалог к закреплённым; сами они стоят там, где их поставили.
fn raise(directs: &mut Vec<DirectChat>, at: usize) {
    if directs[at].pinned {
        return;
    }
    let direct = directs.remove(at);
    let top = directs.iter().position(|d| !d.pinned).unwrap_or(directs.len());
    directs.insert(top, direct);
}

/// Свежий список мог выйти из Telegram раньше, чем случилось то, что мы уже показали.
fn keep_newer(new: &mut Overview, old: &Overview, touched: &HashSet<i64>) {
    for known in old.directs.iter().rev().filter(|d| touched.contains(&d.id)) {
        let Some(at) = new.directs.iter().position(|d| d.id == known.id) else { continue };
        let direct = &mut new.directs[at];
        if known.last_id < direct.last_id {
            continue;
        }
        let newer = known.last_id > direct.last_id;
        direct.unread = known.unread;
        direct.last_id = known.last_id;
        direct.last_message = known.last_message.clone();
        if newer {
            raise(&mut new.directs, at);
        }
    }
    for known in old.servers.iter().filter(|s| touched.contains(&s.id)) {
        let server = new.servers.iter_mut().find(|s| s.id == known.id);
        if let Some(server) = server.filter(|s| known.last_id >= s.last_id) {
            server.unread = known.unread;
            server.mentions = known.mentions;
            server.last_id = known.last_id;
        }
    }
}

/// Дополняет открытую историю свежей страницей. `false` — между ними пробел, и показанное
/// раньше пришлось убрать.
fn catch_up(messages: &mut Vec<Message>, page: Vec<Message>) -> bool {
    let (Some(first), Some(last)) = (page.first().map(|m| m.id), page.last().map(|m| m.id)) else {
        return true;
    };
    let joined = messages.last().is_none_or(|m| m.id >= first);
    let newer = messages.split_off(messages.partition_point(|m| m.id <= last));
    messages.retain(|m| joined && m.id < first);
    messages.extend(page);
    messages.extend(newer);
    joined
}

/// Сколько всего непрочитанного.
fn unread(overview: &Overview, with_muted: bool) -> i32 {
    let servers = overview.servers.iter().map(|s| (s.unread, s.muted));
    let directs = overview.directs.iter().map(|d| (d.unread, d.muted));
    let counted = servers.chain(directs).filter(|(_, muted)| with_muted || !muted);
    counted.map(|(unread, _)| unread.max(0)).sum()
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
            context: RwSignal::new(None),
            playing: RwSignal::new(None),
            player: RwSignal::new(None),
            wanted: RwSignal::new(None),
            update: RwSignal::new(UpdateState::None),
            dialog: RwSignal::new(None),
            toasts: RwSignal::default(),
            detail_open: RwSignal::new(false),
            metered: RwSignal::new(false),
            unsaved: RwSignal::new(0),
            reloading: RwSignal::new(false),
            drafts: StoredValue::default(),
            link: RwSignal::new(true),
            stale: RwSignal::new(false),
            touched: StoredValue::default(),
            counter: RwSignal::new(0),
            ringing: RwSignal::new(None),
            seen: RwSignal::default(),
            clock: RwSignal::new(0),
            outgoing: StoredValue::new_local(None),
            emoji: RwSignal::default(),
            emoji_asked: StoredValue::default(),
        }
    }

    /// Читает всё, что нужно любому окну, и подписывается на события.
    pub fn start(self) {
        api::listen(EVENT_NAME, move |text| match serde_json::from_str(&text) {
            Ok(event) => self.handle(event),
            Err(error) => leptos::logging::error!("событие {text}: {error}"),
        });
        self.fetch("platform", json!({}), move |v: PlatformInfo| {
            let mobile = v.mobile;
            self.platform.set(v);
            if mobile {
                self.fetch("player_state", json!({}), move |v| self.player.set(v));
            }
        });
        self.fetch("settings", json!({}), move |v| self.settings.set(v));
        self.fetch("voice_state", json!({}), move |v| self.hear(v));
        self.fetch("auth_state", json!({}), move |v| self.signed(v));
        self.fetch("linked", json!({}), move |v| self.link.set(v));
    }

    /// Дополнительная работа главного окна: оверлею она не нужна.
    pub fn start_main(self) {
        self.load_devices();
        self.load_plugins();
        self.fetch("update_state", json!({}), move |state| self.update.set(state));
        self.fetch("incoming_call", json!({}), move |call| self.ringing.set(call));
        set_interval(move || self.poll_presence(), Duration::from_secs(10));
        set_interval(
            move || self.clock.update(|n| *n = n.wrapping_add(1)),
            Duration::from_secs(30),
        );
        // Бэкенду надо знать, что сейчас перед глазами: об этом чате он не уведомляет.
        Effect::new(move |_| {
            let hidden = api::narrow() && !self.detail_open.get();
            let chat = match self.screen.get() {
                Screen::Chat(chat) if !hidden => Some(chat),
                _ => None,
            };
            let (chat_id, topic_id) = chat.map_or((None, None), |c| (Some(c.chat_id), c.topic_id));
            spawn_local(async move {
                let args = json!({ "chatId": chat_id, "topicId": topic_id });
                let _ = api::call::<Value>("viewing", args).await;
            });
        });
        Effect::new(move |_| {
            let settings = self.settings.with(|s| s.notifications.clone());
            let count = match settings.badge && !self.platform.with(|p| p.mobile) {
                true => self.overview.with(|o| unread(o, settings.count_muted)),
                false => 0,
            };
            spawn_local(async move {
                let _ = api::call::<Value>("set_unread", json!({ "count": count })).await;
            });
        });
        let _ = window_event_listener(leptos::ev::focus, move |_| {
            if self.stale.get_untracked() {
                self.refresh();
            }
            // Сообщения, пришедшие, пока окно было в стороне, прочитаны только теперь.
            if matches!(self.screen.get_untracked(), Screen::Chat(_)) && self.visible_chat() {
                self.read();
            }
        });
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

    /// Узнаёт, чем нарисован эмодзи из набора. В чате их бывают десятки, поэтому спрашиваем пачкой.
    pub fn learn_emoji(self, id: &str) {
        let first = self.emoji_asked.try_update_value(|(asked, waiting)| {
            if !asked.insert(id.to_owned()) {
                return false;
            }
            waiting.push(id.to_owned());
            waiting.len() == 1
        });
        if first != Some(true) {
            return;
        }
        let ask = move || {
            let ids = self.emoji_asked.try_update_value(|(_, waiting)| std::mem::take(waiting));
            let ids = ids.unwrap_or_default();
            spawn_local(async move {
                match api::call::<Vec<CustomEmoji>>("custom_emoji", json!({ "ids": ids })).await {
                    Ok(found) => {
                        self.emoji.update(|known| {
                            known.extend(found.into_iter().map(|emoji| (emoji.id.clone(), emoji)));
                        });
                    }
                    // Без них виден обычный эмодзи, поэтому не жалуемся, а спросим в другой раз.
                    Err(_) => self.emoji_asked.update_value(|(asked, _)| {
                        ids.iter().for_each(|id| {
                            asked.remove(id);
                        });
                    }),
                }
            });
        };
        set_timeout(ask, Duration::from_millis(40));
    }

    /// Команда, от которой нужен только успех; ошибка появится всплывающим сообщением.
    pub fn act(self, command: &'static str, args: Value) {
        self.fetch(command, args, |_: Value| {});
    }

    pub fn next_id(self) -> u64 {
        let id = self.counter.get_untracked() + 1;
        self.counter.set(id);
        id
    }

    pub fn toast(self, error: bool, text: impl Into<String>) {
        let id = self.next_id();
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
        if self.context.with_untracked(Option::is_some) {
            self.context.set(None);
            return true;
        }
        let menu = self.menu.get_untracked();
        if let Some(open) = menu {
            open.try_set(false);
            self.menu.set(None);
        }
        menu.is_some()
    }

    /// Поверх чата что-то открыто: меню или окно.
    pub fn busy(self) -> bool {
        self.menu.with_untracked(Option::is_some)
            || self.context.with_untracked(Option::is_some)
            || self.dialog.with_untracked(Option::is_some)
    }

    /// Закрывает верхнее из открытого: меню, окно, панель плагина, чат. `false` — закрывать нечего.
    pub fn close_top(self) -> bool {
        if self.close_menu() {
            return true;
        }
        if self.dialog.with_untracked(Option::is_some) {
            self.dialog.set(None);
        } else if self.panel.with_untracked(Option::is_some) {
            self.panel.set(None);
        } else if api::narrow() {
            let open = self.detail_open.get_untracked();
            self.detail_open.set(false);
            return open;
        } else if matches!(self.screen.get_untracked(), Screen::Chat(_)) {
            self.screen.set(Screen::Empty);
            self.detail_open.set(false);
        } else {
            return false;
        }
        true
    }

    pub fn show_menu(self, event: &web_sys::MouseEvent, target: Target) {
        event.prevent_default();
        event.stop_propagation();
        self.context.set(Some(Menu { x: event.client_x(), y: event.client_y(), target }));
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

    /// Загружать ли фото, не дожидаясь нажатия.
    pub fn loads_photos(self) -> bool {
        match self.settings.with_untracked(|s| s.storage.photos) {
            AutoLoad::Always => true,
            AutoLoad::Free => !self.metered.get_untracked(),
            AutoLoad::Never => false,
        }
    }

    fn check_metered(self) {
        if self.platform.with_untracked(|p| p.mobile) {
            self.fetch("metered", json!({}), move |now| self.metered.set(now));
        }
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
            self.drafts.update_value(HashMap::clear);
        }
    }

    pub fn reload(self) {
        // События о переменах приходят пачками; одного запроса на пачку достаточно.
        if self.reloading.get_untracked() || api::in_overlay() {
            return;
        }
        self.reloading.set(true);
        let delay = if self.loaded.get_untracked() { 800 } else { 0 };
        set_timeout(
            move || {
                spawn_local(async move {
                    self.reloading.set(false);
                    if !self.loaded.get_untracked() {
                        // Свежий список идёт из Telegram секунды; пока показываем прошлый.
                        let known =
                            api::call::<Option<Overview>>("known_overview", json!({})).await;
                        if let Ok(Some(known)) = known {
                            self.show_first(known).await;
                        }
                    }
                    self.touched.update_value(HashSet::clear);
                    match api::call("overview", json!({})).await {
                        Ok(mut overview) if self.loaded.get_untracked() => {
                            self.touched.with_value(|touched| {
                                self.overview.with_untracked(|old| {
                                    keep_newer(&mut overview, old, touched);
                                });
                            });
                            self.overview.set(overview);
                        }
                        Ok(overview) => self.show_first(overview).await,
                        Err(error) => {
                            // Без связи список перечитается сам, когда она вернётся.
                            if self.link.get_untracked() {
                                self.toast(true, error);
                            }
                            if !self.loaded.get_untracked() {
                                self.show_first(Overview::default()).await;
                            }
                        }
                    }
                });
            },
            Duration::from_millis(delay),
        );
    }

    /// Перечитывает то, что могло измениться без нас: список, каналы и открытый чат.
    fn refresh(self) {
        self.stale.set(false);
        self.reload();
        if let Place::Server(server_id) = self.place.get_untracked() {
            self.load_channels(server_id, false);
        }
        let Some(chat) = self.current_chat() else { return };
        spawn_local(async move {
            let args = json!({ "chatId": chat.chat_id, "topicId": chat.topic_id, "before": null });
            let Ok(page) = api::call::<Vec<Message>>("history", args).await else { return };
            if self.current_chat().as_ref() != Some(&chat) {
                return;
            }
            let full = page.len() >= 20;
            let joined = self.messages.try_update(|messages| catch_up(messages, page));
            if joined == Some(false) {
                self.history_state.set(if full { History::More } else { History::Full });
            }
            if self.visible_chat() {
                self.read();
            }
        });
    }

    async fn show_first(self, overview: Overview) {
        self.overview.set(overview);
        self.loaded.set(true);
        self.open_requested().await;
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
            let wanted = self.wanted.get_untracked();
            self.wanted.set(None);
            let first = match wanted {
                Some(topic) => new
                    .text
                    .iter()
                    .find(|c| c.topic_id.is_none_or(|known| known == topic.unwrap_or(1)))
                    .cloned(),
                None => new.text.first().cloned(),
            };
            self.retitle(&new.text);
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
            if wanted.is_some()
                && let Some(channel) = &first
            {
                self.open_channel(channel);
            } else if open_first
                && !self.platform.get_untracked().mobile
                && let Some(channel) = first
            {
                self.open_channel(&channel);
                // В узком окне первым делом нужен список каналов, а не чат.
                self.detail_open.set(false);
            }
        });
    }

    /// Открытый канал могли переименовать.
    fn retitle(self, channels: &[TextChannel]) {
        let Some(chat) = self.current_chat() else { return };
        // Когда в группе включают темы, её единственный канал становится темой General.
        let same = |c: &&TextChannel| {
            c.server_id == chat.chat_id
                && (c.topic_id == chat.topic_id || chat.topic_id.is_none() && c.topic_id == Some(1))
        };
        if let Some(channel) = channels.iter().find(same)
            && (channel.name != chat.title || channel.topic_id != chat.topic_id)
        {
            let (title, topic_id) = (channel.name.clone(), channel.topic_id);
            self.screen.set(Screen::Chat(OpenChat { title, topic_id, ..chat }));
        }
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
        self.check_metered();
        self.messages.set(Vec::new());
        self.screen.set(Screen::Chat(chat.clone()));
        self.load_history(chat, None);
    }

    /// Открывает личный диалог, даже если его ещё нет в списке.
    pub fn write_to(self, chat: OpenChat) {
        self.dialog.set(None);
        self.go(Place::Home);
        self.open(chat);
    }

    /// Нажали на уведомление.
    fn show_chat(self, chat_id: i64, topic_id: Option<i32>) {
        self.dialog.set(None);
        if chat_id > 0 {
            let name = self.overview.with_untracked(|o| {
                o.directs.iter().find(|d| d.id == chat_id).map(|d| d.user.name.clone())
            });
            self.write_to(OpenChat::person(chat_id, name.unwrap_or_else(|| "Личный чат".into())));
            return;
        }
        self.wanted.set(Some(topic_id));
        if self.place.get_untracked() == Place::Server(chat_id) {
            self.load_channels(chat_id, true);
        } else {
            self.go(Place::Server(chat_id));
        }
    }

    /// Уведомление могли нажать ещё до того, как интерфейс загрузился.
    async fn open_requested(self) {
        let requested = api::call::<Option<(i64, Option<i32>)>>("requested_chat", json!({})).await;
        if let Ok(Some((chat_id, topic_id))) = requested {
            self.show_chat(chat_id, topic_id);
        }
    }

    pub fn mute(self, chat: i64, topic: Option<i32>, seconds: Option<i32>) {
        self.act("mute_chat", json!({ "chatId": chat, "topicId": topic, "seconds": seconds }));
    }

    pub fn archive(self, chat: i64, archived: bool) {
        self.fetch(
            "set_archived",
            json!({ "chatId": chat, "archived": archived }),
            move |_: Value| {
                self.overview.update(|o| {
                    o.servers
                        .iter_mut()
                        .filter(|s| s.id == chat)
                        .for_each(|s| s.archived = archived);
                    o.directs
                        .iter_mut()
                        .filter(|d| d.id == chat)
                        .for_each(|d| d.archived = archived);
                });
                let text = if archived {
                    "Теперь в архиве"
                } else {
                    "Возвращено из архива"
                };
                self.toast(false, text);
            },
        );
    }

    /// Виден ли сейчас чат человеку.
    fn visible_chat(self) -> bool {
        api::focused() && (!api::narrow() || self.detail_open.get_untracked())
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
        self.touch(chat.chat_id);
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
        let (mut known, mut read) = (false, false);
        if open.is_some() {
            self.messages.update(|messages| {
                known = messages.iter().any(|m| m.id == message.id);
                if !known {
                    let mut message = message.clone();
                    fill_reply(&mut message, messages);
                    // Пропущенное может прийти позже нового.
                    let place = messages.partition_point(|m| m.id < message.id);
                    messages.insert(place, message);
                }
            });
            read = known || self.visible_chat();
        }
        // Чат открыт, но окно в стороне: сообщение ещё не прочитано.
        let unread = !read && !outgoing && !message.service;
        self.touch(message.chat_id);
        let mut fresh = false;
        self.overview.update(|overview| fresh = take_in(overview, &message, unread));
        if read && !known && !outgoing {
            self.read();
        }
        if !unread || !fresh {
            return;
        }
        self.channels.update(|channels| {
            let channel = channels
                .iter_mut()
                .flat_map(|c| &mut c.text)
                .filter(|c| c.server_id == message.chat_id)
                .find(|c| c.topic_id.is_none_or(|t| message.topic_id.unwrap_or(1) == t));
            if let Some(channel) = channel {
                channel.unread += 1;
                channel.mentions += i32::from(message.mentioned);
            }
        });
    }

    fn touch(self, chat_id: i64) {
        self.touched.update_value(|touched| {
            touched.insert(chat_id);
        });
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
            title: Option<String>,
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
                            // У главного канала темы нет: его имя знает только сам видеочат.
                            if let Some(title) =
                                room.title.as_ref().filter(|_| channel.topic_id.is_none())
                            {
                                channel.name.clone_from(title);
                            }
                        }
                    }
                }
            });
        });
    }

    pub fn show_stage(self) {
        self.screen.set(Screen::Stage);
        self.detail_open.set(true);
    }

    /// Разговор начался, изменился или закончился.
    fn hear(self, state: VoiceState) {
        let old = self.voice.get_untracked();
        let person = |v: &VoiceState| v.direct.as_ref().map(|direct| direct.user.id);
        let began = person(&state).is_some_and(|id| Some(id) != person(&old));
        let idle = state.status == VoiceStatus::Idle;
        self.voice.set(state);
        if api::in_overlay() {
            return;
        }
        if began {
            // Ответить могли и из уведомления, а звонок в любом случае должен быть перед глазами.
            self.dialog.set(None);
            self.go(Place::Home);
            self.show_stage();
        }
        if idle && self.screen.get_untracked() == Screen::Stage {
            self.screen.set(Screen::Empty);
            self.detail_open.set(false);
            if let Some(direct) = old.direct
                && self.place.get_untracked() == Place::Home
            {
                self.open(OpenChat::person(direct.user.id, direct.user.name));
            }
        }
        if idle && old.status != VoiceStatus::Idle {
            // Иначе после выхода своё имя висело бы в канале до следующего опроса.
            self.poll_presence();
        }
    }

    /// Спрашивает, когда человек был в сети; ответ придёт событием.
    pub fn ask_seen(self, user: i64) {
        spawn_local(async move {
            let _ = api::call::<Value>("refresh_seen", json!({ "userId": user })).await;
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
            AppEvent::Link(link) => {
                self.link.set(link);
                if link && !matches!(self.auth.get_untracked(), AuthState::Ready { .. }) {
                    return;
                }
                if link && api::focused() {
                    self.refresh();
                } else if link {
                    self.stale.set(true);
                }
            }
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
            AppEvent::MessageEdited(message) => {
                self.overview.update(|overview| {
                    let mut directs = overview.directs.iter_mut();
                    let last =
                        |d: &&mut DirectChat| d.id == message.chat_id && d.last_id == message.id;
                    if let Some(direct) = directs.find(last) {
                        direct.last_message = preview(&message);
                    }
                });
                self.messages.update(|messages| {
                    if let Some(index) = messages
                        .iter()
                        .position(|m| m.id == message.id && m.chat_id == message.chat_id)
                    {
                        let mut message = message;
                        fill_reply(&mut message, messages);
                        messages[index] = message;
                    }
                });
            }
            AppEvent::MessagesDeleted { chat_id, ids } => {
                // Удалили последнее: что теперь последнее и сколько непрочитано, знает Telegram.
                let mut last_gone = false;
                self.overview.update(|overview| {
                    let gone = |id: i64, last: i32| {
                        ids.contains(&last)
                            && chat_id.map_or(id > -1_000_000_000_000, |chat| chat == id)
                    };
                    for direct in &mut overview.directs {
                        if gone(direct.id, direct.last_id) {
                            direct.last_id = 0;
                            last_gone = true;
                        }
                    }
                    for server in &mut overview.servers {
                        if gone(server.id, server.last_id) {
                            server.last_id = 0;
                            last_gone = true;
                        }
                    }
                });
                if last_gone {
                    self.reload();
                }
                // У лички и простых групп номера сообщений общие, поэтому чат не указан.
                let here = self.current_chat().is_some_and(|chat| match chat_id {
                    Some(id) => chat.chat_id == id,
                    None => chat.chat_id > -1_000_000_000_000,
                });
                if here {
                    self.messages.update(|m| m.retain(|m| !ids.contains(&m.id)));
                }
            }
            AppEvent::Read { chat_id, topic_id, unread, .. } => {
                self.mark_read(chat_id, topic_id, unread)
            }
            AppEvent::MuteChanged { chat_id, topic_id, muted } => {
                self.muted(chat_id, topic_id, muted)
            }
            AppEvent::OpenChat { chat_id, topic_id } => {
                self.show_chat(chat_id, topic_id);
                // Просьба исполнена, при следующей загрузке повторять её не надо.
                self.fetch("requested_chat", json!({}), |_: Value| {});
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
            AppEvent::UserStatus { user_id, seen } => {
                self.seen.update(|known| {
                    known.insert(user_id, seen);
                });
                self.members.update(|members| {
                    members.iter_mut().filter(|u| u.id == user_id).for_each(|u| u.seen = seen);
                });
                self.overview.update(|overview| {
                    overview
                        .directs
                        .iter_mut()
                        .filter(|d| d.id == user_id)
                        .for_each(|d| d.user.seen = seen);
                });
            }
            AppEvent::Voice(state) => self.hear(state),
            AppEvent::IncomingCall(call) => self.ringing.set(call),
            AppEvent::Speaking(ids) => self.speaking.set(ids),
            AppEvent::MicLevel(level) => self.level.set(level),
            AppEvent::SettingsChanged(settings) => {
                // Свои же правки возвращаются эхом; более свежие им не перебить.
                if self.unsaved.get_untracked() == 0 {
                    self.settings.set(settings);
                }
            }
            AppEvent::PluginsChanged => {
                if !api::in_overlay() {
                    self.load_plugins();
                }
            }
            AppEvent::Update(state) => self.update.set(state),
            AppEvent::Player(state) => self.player.set(state),
            AppEvent::DevicesChanged => self.load_devices(),
            AppEvent::Notice { error, text } => self.toast(error, text),
        }
    }

    fn mark_read(self, chat_id: i64, topic_id: Option<i32>, unread: i32) {
        self.touch(chat_id);
        let forum =
            self.overview.with_untracked(|o| o.servers.iter().any(|s| s.id == chat_id && s.forum));
        let mut left = None;
        self.channels.update(|channels| {
            let channels = channels.iter_mut().flat_map(|c| &mut c.text);
            for channel in channels.filter(|c| c.server_id == chat_id) {
                if channel.topic_id == topic_id || (!forum && topic_id.is_none()) {
                    channel.unread = unread;
                    channel.mentions = channel.mentions.min(unread);
                }
                *left.get_or_insert(0) += channel.unread;
            }
        });
        self.overview.update(|overview| {
            overview.directs.iter_mut().filter(|d| d.id == chat_id).for_each(|d| d.unread = unread);
            if let Some(server) = overview.servers.iter_mut().find(|s| s.id == chat_id) {
                // У группы с темами остаток известен, только когда открыт список её каналов.
                if let Some(now) = left.or((!forum).then_some(unread)) {
                    server.unread = now;
                    server.mentions = server.mentions.min(now);
                }
            }
        });
    }

    fn muted(self, chat_id: i64, topic_id: Option<i32>, muted: bool) {
        self.channels.update(|channels| {
            let channels = channels.iter_mut().flat_map(|c| &mut c.text);
            channels
                .filter(|c| c.server_id == chat_id)
                .filter(|c| topic_id.is_none_or(|topic| c.topic_id == Some(topic)))
                .for_each(|c| c.muted = muted);
        });
        if topic_id.is_none() {
            self.overview.update(|o| {
                o.servers.iter_mut().filter(|s| s.id == chat_id).for_each(|s| s.muted = muted);
                o.directs.iter_mut().filter(|d| d.id == chat_id).for_each(|d| d.muted = muted);
            });
        }
    }

    /// Молчит ли открытый чат.
    pub fn is_muted(self, chat: &OpenChat) -> bool {
        if chat.direct {
            return self
                .overview
                .with(|o| o.directs.iter().any(|d| d.id == chat.chat_id && d.muted));
        }
        self.channels.with(|channels| {
            let mut channels = channels.iter().flat_map(|c| &c.text);
            channels.any(|c| chat.same(c.server_id, c.topic_id) && c.muted)
        })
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

/// Одна строка о сообщении — для списка диалогов.
pub fn preview(message: &Message) -> String {
    if !message.text.is_empty() {
        return message.text.lines().next().unwrap_or_default().into();
    }
    let kind = message.attachment.as_ref().map(|a| a.kind);
    match kind {
        Some(AttachmentKind::Photo) => "Фото",
        Some(AttachmentKind::Video) => "Видео",
        Some(AttachmentKind::Audio) => "Аудио",
        Some(AttachmentKind::Voice) => "Голосовое сообщение",
        Some(AttachmentKind::Round) => "Видеосообщение",
        Some(AttachmentKind::Sticker) => "Стикер",
        Some(AttachmentKind::File) => "Файл",
        None => "Сообщение",
    }
    .into()
}

fn fill_reply(message: &mut Message, known: &[Message]) {
    if let Some(reply) = &mut message.reply_to
        && let Some(original) = known.iter().find(|m| m.id == reply.id)
    {
        reply.author.clone_from(&original.author.name);
        reply.text = preview(original);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(chat_id: i64, topic_id: Option<i32>) -> Message {
        serde_json::from_value(json!({
            "id": 1, "chat_id": chat_id, "topic_id": topic_id, "text": "", "entities": [],
            "author": { "id": 5, "name": "A", "username": null, "bot": false,
                        "avatar": null },
            "date": 0, "edited": false, "outgoing": false, "reply_to": null,
            "attachment": null, "reactions": [], "service": false,
        }))
        .unwrap()
    }

    fn overview(directs: &[(i64, bool)]) -> Overview {
        let direct = |(id, pinned): &(i64, bool)| {
            json!({
                "id": id, "unread": 0, "last_message": "было", "last_id": 10, "pinned": pinned,
                "user": { "id": id, "name": "A", "username": null, "bot": false,
                          "avatar": null },
            })
        };
        let server = json!({
            "id": -100, "title": "Г", "avatar": null, "unread": 0, "mentions": 0, "forum": false,
            "can_manage": false, "call_active": false, "last_id": 10,
        });
        let directs: Vec<_> = directs.iter().map(direct).collect();
        serde_json::from_value(json!({ "servers": [server], "directs": directs })).unwrap()
    }

    fn numbered(chat_id: i64, id: i32, text: &str) -> Message {
        Message { id, text: text.into(), ..message(chat_id, None) }
    }

    fn order(overview: &Overview) -> Vec<i64> {
        overview.directs.iter().map(|d| d.id).collect()
    }

    #[test]
    fn fresh_dialogs_rise_below_the_pinned_ones() {
        let mut list = overview(&[(1, true), (2, false), (3, false), (4, false)]);
        assert!(take_in(&mut list, &numbered(4, 11, "привет"), true));
        assert_eq!(order(&list), [1, 4, 2, 3]);
        assert_eq!((list.directs[1].unread, list.directs[1].last_message.as_str()), (1, "привет"));
        assert!(!take_in(&mut list, &numbered(4, 11, "привет"), true), "второй раз не считаем");
        assert_eq!(list.directs[1].unread, 1);
        assert!(take_in(&mut list, &numbered(3, 12, "сам написал"), false));
        assert_eq!((order(&list), list.directs[1].unread), (vec![1, 3, 4, 2], 0));
        take_in(&mut list, &numbered(1, 13, "в закреплённом"), true);
        assert_eq!(order(&list), [1, 3, 4, 2], "закреплённые стоят на месте");
        take_in(&mut list, &numbered(-100, 11, "в группе"), true);
        assert_eq!(list.servers[0].unread, 1);
    }

    #[test]
    fn a_late_list_does_not_undo_what_has_just_happened() {
        let mut shown = overview(&[(1, false), (2, false), (3, false)]);
        take_in(&mut shown, &numbered(3, 11, "новое"), true);
        let mut late = overview(&[(1, false), (2, false), (3, false)]);
        late.directs[1].unread = 5;
        keep_newer(&mut late, &shown, &HashSet::from([3]));
        assert_eq!(order(&late), [3, 1, 2]);
        assert_eq!((late.directs[0].unread, late.directs[0].last_message.as_str()), (1, "новое"));
        assert_eq!(late.directs[2].unread, 5, "остальное берём из свежего списка");
        // Последнее сообщение удалили, пока нас не было: верим Telegram.
        let mut fresh = overview(&[(3, false)]);
        fresh.directs[0].last_id = 9;
        keep_newer(&mut fresh, &shown, &HashSet::new());
        assert_eq!(fresh.directs[0].last_id, 9);
    }

    #[test]
    fn missed_history_is_filled_in() {
        let messages =
            |ids: &[i32]| -> Vec<Message> { ids.iter().map(|id| numbered(1, *id, "")).collect() };
        let ids = |list: &[Message]| list.iter().map(|m| m.id).collect::<Vec<_>>();
        let mut shown = messages(&[1, 2, 3, 9]);
        assert!(catch_up(&mut shown, messages(&[3, 4, 5])));
        assert_eq!(ids(&shown), [1, 2, 3, 4, 5, 9]);
        let mut old = messages(&[1, 2]);
        assert!(!catch_up(&mut old, messages(&[50, 51])), "между ними пробел");
        assert_eq!(ids(&old), [50, 51]);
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
