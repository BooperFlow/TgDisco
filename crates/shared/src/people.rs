use serde::{Deserialize, Serialize};

use crate::User;

/// Когда человек был в сети. Точное время Telegram отдаёт не всегда.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "k", content = "v", rename_all = "snake_case")]
pub enum Seen {
    Online,
    At(i64),
    Recently,
    Week,
    Month,
    #[default]
    Hidden,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub user: User,
    pub about: String,
    pub phone: Option<String>,
    pub seen: Seen,
    pub common_groups: i32,
    pub contact: bool,
    pub blocked: bool,
    pub muted: bool,
}

/// Свой профиль — то, что можно поправить в настройках.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OwnProfile {
    pub first_name: String,
    pub last_name: String,
    pub about: String,
    pub username: String,
    pub phone: String,
}

/// Устройство, на котором открыт аккаунт.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
    /// Строкой: число не помещается в JavaScript без потерь.
    pub id: String,
    pub app: String,
    pub device: String,
    pub place: String,
    pub active: i64,
    pub current: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrivacyTopic {
    Phone,
    LastSeen,
    Photo,
    About,
    Forwards,
    Calls,
    Groups,
}

impl PrivacyTopic {
    pub const ALL: [Self; 7] = [
        Self::Phone,
        Self::LastSeen,
        Self::Photo,
        Self::About,
        Self::Forwards,
        Self::Calls,
        Self::Groups,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Phone => "Номер телефона",
            Self::LastSeen => "Время захода",
            Self::Photo => "Фото профиля",
            Self::About => "О себе",
            Self::Forwards => "Ссылка на меня при пересылке",
            Self::Calls => "Звонки",
            Self::Groups => "Приглашения в группы",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Audience {
    Everyone,
    Contacts,
    Nobody,
}

impl Audience {
    pub const ALL: [Self; 3] = [Self::Everyone, Self::Contacts, Self::Nobody];

    pub fn label(self) -> &'static str {
        match self {
            Self::Everyone => "Все",
            Self::Contacts => "Контакты",
            Self::Nobody => "Никто",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivacyRule {
    pub topic: PrivacyTopic,
    pub audience: Audience,
    /// Сколько людей и групп — исключения из правила.
    pub exceptions: usize,
}

/// Что разрешено обычным участникам.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupPermissions {
    pub text: bool,
    pub media: bool,
    pub stickers: bool,
    pub links: bool,
    pub polls: bool,
    pub invite: bool,
    pub pin: bool,
    pub info: bool,
    pub topics: bool,
}

/// Всё, что показывают настройки группы. `can_*` — на что хватает прав.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GroupInfo {
    pub id: i64,
    pub title: String,
    pub about: String,
    pub username: Option<String>,
    pub avatar: Option<String>,
    pub members: i32,
    pub muted: bool,
    pub forum: bool,
    pub slow_mode: i32,
    pub permissions: GroupPermissions,
    pub owner: bool,
    pub can_edit: bool,
    pub can_restrict: bool,
    pub can_promote: bool,
    pub can_invite: bool,
    /// Темы и медленный режим есть только у супергрупп.
    pub supergroup: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Owner,
    Admin,
    Member,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GroupMember {
    pub user: User,
    pub role: Role,
    /// Подпись, которую дали админы.
    pub title: Option<String>,
}
