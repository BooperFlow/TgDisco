use serde::{Deserialize, Serialize};

/// Уведомления о сообщениях. Какие чаты молчат, хранит сам Telegram — общее для всех устройств.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationSettings {
    pub enabled: bool,
    /// Показывать текст, а не только «Новое сообщение».
    pub preview: bool,
    pub sound: bool,
    /// Android: оставаться на связи, когда приложение закрыто.
    pub background: bool,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self { enabled: true, preview: true, sound: true, background: true }
    }
}
