//! Типы, которыми обмениваются бэкенд (Tauri) и интерфейс (Leptos/WASM).

pub mod app;
pub mod audio;
pub mod chat;
pub mod notify;
pub mod overlay;
pub mod people;
pub mod player;
pub mod plugin;
pub mod stickers;
pub mod update;
pub mod voice;

pub use app::*;
pub use audio::*;
pub use chat::*;
pub use notify::*;
pub use overlay::*;
pub use people::*;
pub use player::*;
pub use plugin::*;
pub use stickers::*;
pub use update::*;
pub use voice::*;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Событие, которое бэкенд отправляет интерфейсу.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum AppEvent {
    Auth(AuthState),
    /// Есть ли связь с Telegram. Когда она вернулась, показанное стоит перечитать.
    Link(bool),
    /// Список серверов/личек изменился — интерфейсу стоит его перечитать.
    ServersChanged,
    /// Каналы сервера изменились.
    ChannelsChanged {
        server_id: i64,
    },
    NewMessage(Message),
    MessageEdited(Message),
    MessagesDeleted {
        chat_id: Option<i64>,
        ids: Vec<i32>,
    },
    Typing {
        chat_id: i64,
        topic_id: Option<i32>,
        user_id: i64,
        name: String,
    },
    /// Прочитано — здесь или на другом устройстве; `unread` — сколько ещё осталось.
    Read {
        chat_id: i64,
        topic_id: Option<i32>,
        up_to: i32,
        unread: i32,
    },
    MuteChanged {
        chat_id: i64,
        topic_id: Option<i32>,
        muted: bool,
    },
    /// Нажали на уведомление: пора показать этот чат.
    OpenChat {
        chat_id: i64,
        topic_id: Option<i32>,
    },
    UserStatus {
        user_id: i64,
        seen: Seen,
    },
    /// Нам звонят; `None` — уже нет.
    IncomingCall(Option<IncomingCall>),
    Voice(VoiceState),
    /// Кто сейчас говорит (id пользователей).
    Speaking(Vec<i64>),
    /// Уровень микрофона после обработки.
    MicLevel(MicLevel),
    /// Настройки поменялись не из интерфейса: горячей клавишей или плагином.
    SettingsChanged(Settings),
    PluginsChanged,
    Update(UpdateState),
    /// Что играет проигрыватель Android; `None` — его закрыли.
    Player(Option<PlayerState>),
    /// Набор аудиоустройств изменился (подключили/отключили наушники и т.п.).
    DevicesChanged,
    /// Сообщение для всплывающего уведомления.
    Notice {
        error: bool,
        text: String,
    },
}

/// Имя события Tauri, под которым рассылается [`AppEvent`].
pub const EVENT_NAME: &str = "tgdisco";

/// Настройки приложения, которые переживают перезапуск.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub audio: AudioSettings,
    pub hotkeys: Hotkeys,
    pub stream: StreamQuality,
    /// Громкость конкретных людей, 1.0 = 100 %.
    pub user_volumes: BTreeMap<i64, f32>,
    /// Громкость звука их стримов: музыка и игра почти всегда громче голоса.
    pub stream_volumes: BTreeMap<i64, f32>,
    /// Начинать стрим со звуком. В Linux система отдаёт весь звук разом, и зрители слышали бы себя.
    pub stream_sound: bool,
    pub overlay: OverlaySettings,
    pub notifications: NotificationSettings,
    /// Папки серверов в левой полосе, как в Discord. С папками Telegram не связаны.
    pub folders: Vec<ServerFolder>,
    /// Порядок серверов, если его меняли; пустой — как в Telegram, по свежести.
    pub server_order: Vec<i64>,
    pub appearance: Appearance,
    pub storage: StorageSettings,
    pub proxy: ProxySettings,
    pub system: SystemSettings,
    /// Включённые плагины и то, что им разрешил пользователь.
    pub plugins: BTreeMap<String, PluginGrant>,
    /// Скачивать новые версии самому; ставятся они всё равно по кнопке.
    pub auto_update: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            audio: AudioSettings::default(),
            hotkeys: Hotkeys::default(),
            stream: StreamQuality::P720F30,
            user_volumes: BTreeMap::new(),
            stream_volumes: BTreeMap::new(),
            stream_sound: !cfg!(target_os = "linux"),
            overlay: OverlaySettings::default(),
            notifications: NotificationSettings::default(),
            folders: Vec::new(),
            server_order: Vec::new(),
            appearance: Appearance::default(),
            storage: StorageSettings::default(),
            proxy: ProxySettings::default(),
            system: SystemSettings::default(),
            plugins: BTreeMap::new(),
            auto_update: true,
        }
    }
}

/// Папка серверов. Стоит там, где был первый из них.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerFolder {
    pub id: u32,
    pub name: String,
    /// Оттенок в градусах.
    pub hue: u16,
    pub open: bool,
    pub servers: Vec<i64>,
}

/// Глобальные горячие клавиши в формате `Ctrl+Shift+M`; пустая строка — выключено.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    pub mute: String,
    pub deafen: String,
    pub push_to_talk: String,
    pub overlay: String,
    pub leave: String,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            mute: "Ctrl+Shift+M".into(),
            deafen: "Ctrl+Shift+D".into(),
            push_to_talk: String::new(),
            overlay: "Ctrl+Shift+O".into(),
            leave: String::new(),
        }
    }
}

/// Что умеет текущая платформа — интерфейс прячет недоступное.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlatformInfo {
    pub os: String,
    pub mobile: bool,
    pub version: String,
    pub global_hotkeys: bool,
    /// Можно ли закрепить оверлей поверх всех окон; на чистом Wayland — нет.
    pub overlay_on_top: bool,
    /// Есть ли куда прятать окно: в Linux значок у часов показывает не каждый рабочий стол.
    #[serde(default)]
    pub tray: bool,
    /// Вшиты ли в сборку api_id/api_hash.
    pub has_builtin_api: bool,
    /// Прошлый запуск закончился сбоем — стоит предложить отчёт.
    pub crashed: bool,
}
