//! Типы, которыми обмениваются бэкенд (Tauri) и интерфейс (Leptos/WASM).

pub mod audio;
pub mod chat;
pub mod overlay;
pub mod plugin;
pub mod update;
pub mod voice;

pub use audio::*;
pub use chat::*;
pub use overlay::*;
pub use plugin::*;
pub use update::*;
pub use voice::*;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Событие, которое бэкенд отправляет интерфейсу.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum AppEvent {
    Auth(AuthState),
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
    UserStatus {
        user_id: i64,
        online: bool,
    },
    Voice(VoiceState),
    /// Кто сейчас говорит (id пользователей).
    Speaking(Vec<i64>),
    /// Уровень микрофона после обработки.
    MicLevel(MicLevel),
    /// Настройки поменялись не из интерфейса: горячей клавишей или плагином.
    SettingsChanged(Settings),
    PluginsChanged,
    Update(UpdateState),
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
    pub overlay: OverlaySettings,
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
            overlay: OverlaySettings::default(),
            plugins: BTreeMap::new(),
            auto_update: true,
        }
    }
}

/// Глобальные горячие клавиши в формате `Ctrl+Shift+M`; пустая строка — выключено.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    pub mute: String,
    pub deafen: String,
    pub push_to_talk: String,
    pub overlay: String,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            mute: "Ctrl+Shift+M".into(),
            deafen: "Ctrl+Shift+D".into(),
            push_to_talk: String::new(),
            overlay: "Ctrl+Shift+O".into(),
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
    /// Вшиты ли в сборку api_id/api_hash.
    pub has_builtin_api: bool,
    /// Прошлый запуск закончился сбоем — стоит предложить отчёт.
    pub crashed: bool,
}
