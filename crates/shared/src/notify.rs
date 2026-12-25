use serde::{Deserialize, Serialize};

/// Уведомления этого устройства. Какие чаты молчат, хранит сам Telegram — см. [`ScopeRules`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationSettings {
    pub enabled: bool,
    /// Показывать, от кого сообщение. Без имени не показываем и текст.
    pub names: bool,
    /// Показывать текст, а не только «Новое сообщение».
    pub preview: bool,
    pub sound: bool,
    /// Уведомлять о закреплённых сообщениях.
    pub pinned: bool,
    /// Android: оставаться на связи, когда приложение закрыто.
    pub background: bool,
    /// Числа непрочитанных в списках чатов. Без них чат просто выделен, а упоминания остаются.
    pub counters: bool,
    /// Число непрочитанных на значке и в заголовке окна.
    pub badge: bool,
    /// Считать и чаты без звука.
    pub count_muted: bool,
    /// Звонить на этом устройстве, когда вас вызывают лично.
    pub calls: bool,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            names: true,
            preview: true,
            sound: true,
            pinned: true,
            background: true,
            counters: true,
            badge: true,
            count_muted: false,
            calls: true,
        }
    }
}

/// Разделы уведомлений, как в Telegram.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotifyScope {
    People,
    Groups,
    Channels,
}

impl NotifyScope {
    pub const ALL: [Self; 3] = [Self::People, Self::Groups, Self::Channels];

    pub fn label(self) -> &'static str {
        match self {
            Self::People => "Личные чаты",
            Self::Groups => "Группы",
            Self::Channels => "Каналы",
        }
    }
}

/// Правила раздела. Хранятся в Telegram и общие для всех устройств.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScopeRules {
    pub scope: NotifyScope,
    pub enabled: bool,
    pub preview: bool,
    pub sound: bool,
    pub exceptions: Vec<NotifyException>,
}

/// Чат, у которого уведомления настроены отдельно.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotifyException {
    pub chat_id: i64,
    pub name: String,
    pub muted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountNotifications {
    pub scopes: Vec<ScopeRules>,
    /// Сообщать, что человек из контактов появился в Telegram.
    pub contact_joined: bool,
}
