use serde::{Deserialize, Serialize};

use crate::User;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceStatus {
    #[default]
    Idle,
    /// Вызываем человека и ждём, пока он ответит.
    Calling,
    Connecting,
    Connected,
    Reconnecting,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VoiceState {
    pub status: VoiceStatus,
    pub server_id: Option<i64>,
    pub topic_id: Option<i32>,
    pub room_id: Option<i64>,
    pub channel_name: String,
    pub muted: bool,
    pub deafened: bool,
    /// Админ запретил говорить.
    pub muted_by_admin: bool,
    pub camera: bool,
    pub screen: bool,
    pub participants: Vec<VoiceParticipant>,
    /// Личный звонок, а не голосовой канал.
    #[serde(default)]
    pub direct: Option<DirectCall>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirectCall {
    pub user: User,
    /// Вызов уже дошёл до устройства человека.
    pub ringing: bool,
    /// Четыре эмодзи: совпали у обоих — разговор никто не подслушивает.
    pub emojis: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IncomingCall {
    pub user: User,
    pub video: bool,
}

/// Числа для обмена ключами личного звонка; выдаёт Telegram.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyNumbers {
    pub g: i32,
    pub p: Vec<u8>,
    pub random: Vec<u8>,
}

/// Что умеет сторона личного звонка.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhoneProtocol {
    pub min_layer: i32,
    pub max_layer: i32,
    pub udp_p2p: bool,
    pub udp_reflector: bool,
    pub versions: Vec<String>,
}

/// Сервер, через который собеседники находят друг друга.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhoneServer {
    pub id: i64,
    pub ipv4: String,
    pub ipv6: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub turn: bool,
    pub stun: bool,
    pub tcp: bool,
    /// Метка ретранслятора Telegram.
    pub peer_tag: Option<Vec<u8>>,
}

/// Всё, что нужно для соединения, когда ключи уже есть.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhoneRoute {
    pub servers: Vec<PhoneServer>,
    pub versions: Vec<String>,
    /// Можно ли соединяться напрямую: тогда собеседник узнаёт IP-адрес.
    pub direct: bool,
    pub parameters: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceParticipant {
    pub user: User,
    pub me: bool,
    pub muted: bool,
    /// Потоки, которые можно смотреть; ключ передаётся в команду `video_frame`.
    pub camera: Option<VideoStream>,
    pub screen: Option<VideoStream>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoStream {
    pub endpoint: String,
    pub paused: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamQuality {
    P480F30,
    P720F30,
    P720F60,
    P1080F30,
    P1080F60,
}

impl StreamQuality {
    pub const ALL: [Self; 5] =
        [Self::P480F30, Self::P720F30, Self::P720F60, Self::P1080F30, Self::P1080F60];

    /// Ширина, высота, кадров в секунду.
    pub fn dimensions(self) -> (i16, i16, u8) {
        match self {
            Self::P480F30 => (854, 480, 30),
            Self::P720F30 => (1280, 720, 30),
            Self::P720F60 => (1280, 720, 60),
            Self::P1080F30 => (1920, 1080, 30),
            Self::P1080F60 => (1920, 1080, 60),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::P480F30 => "480p · 30 к/с",
            Self::P720F30 => "720p · 30 к/с",
            Self::P720F60 => "720p · 60 к/с",
            Self::P1080F30 => "1080p · 30 к/с",
            Self::P1080F60 => "1080p · 60 к/с",
        }
    }
}

/// Экран, окно или камера, которые можно показать.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoSource {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VideoSources {
    pub screens: Vec<VideoSource>,
    pub cameras: Vec<VideoSource>,
    /// Почему список камер может быть неполным.
    #[serde(default)]
    pub problem: Option<String>,
}

/// Кадр в ответе команды `video_frame`: заголовок и плоскости I420 подряд.
///
/// Заголовок — четыре `u32` little-endian: номер кадра, ширина, высота, поворот в градусах.
pub const FRAME_HEADER: usize = 16;

pub fn i420_len(width: usize, height: usize) -> usize {
    let chroma = width.div_ceil(2) * height.div_ceil(2);
    width * height + 2 * chroma
}
