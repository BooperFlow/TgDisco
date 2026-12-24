//! Медиачасть групповых звонков Telegram.
//!
//! На компьютере NTgCalls подключается напрямую, на Android — через его Java-обёртку:
//! C-интерфейс из мобильной сборки не экспортируется. Наружу обе дороги выглядят одинаково.

#[cfg(not(target_os = "android"))]
#[path = "desktop.rs"]
mod backend;
#[cfg(target_os = "android")]
#[path = "android.rs"]
mod backend;

pub use backend::CallEngine;
#[cfg(target_os = "android")]
pub use backend::platform;

/// Обработчик событий; вызывается из потоков WebRTC и не должен надолго блокироваться.
pub type EventHandler = Box<dyn Fn(EngineEvent) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Connecting,
    Connected,
    Failed,
    Closed,
}

#[derive(Debug)]
pub enum EngineEvent {
    Connection {
        chat: i64,
        presentation: bool,
        state: ConnectionState,
    },
    /// Звук участников: SSRC и 10 мс стерео 48 кГц.
    Audio(Vec<(u32, Vec<i16>)>),
    Video(VideoFrame),
    /// Крупный звонок отдаётся как трансляция — нужно время её последнего фрагмента.
    BroadcastTime {
        chat: i64,
    },
    BroadcastPart {
        chat: i64,
        request: PartRequest,
    },
    /// Слышно кого-то, кого нет в известном списке участников.
    UnknownSpeaker {
        chat: i64,
    },
    /// Захват прервался сам: закрыли окно, отменили выбор экрана, выдернули камеру.
    CaptureEnded {
        chat: i64,
        screen: bool,
    },
    /// Нажали кнопку в уведомлении о разговоре (Android).
    Control(CallControl),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallControl {
    ToggleMute,
    Leave,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FrameSource {
    Remote(u32),
    OwnCamera,
    OwnScreen,
}

/// Кадр I420 без выравнивания строк.
#[derive(Debug, Clone)]
pub struct VideoFrame {
    pub source: FrameSource,
    pub width: u32,
    pub height: u32,
    /// Градусы по часовой стрелке.
    pub rotation: u32,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct PartRequest {
    pub segment_id: i64,
    pub part_id: i32,
    pub limit: i32,
    pub timestamp: i64,
    pub quality_update: bool,
    pub channel_id: i32,
    pub quality: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartStatus {
    NotReady,
    ResyncNeeded,
    Success,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionMode {
    None,
    Rtc,
    /// Режим зрителя: говорить нельзя, пока сервер не разрешит.
    Stream,
}

/// Что участник отправляет в звонок. Микрофон есть всегда, глушится отдельно.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Capture {
    /// Звук, который идёт вместе с показом экрана.
    pub system_audio: bool,
    pub camera: Option<VideoInput>,
    pub screen: Option<VideoInput>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VideoInput {
    /// Идентификатор из [`CallEngine::video_sources`].
    pub device: String,
    pub width: i16,
    pub height: i16,
    pub fps: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioTrack {
    /// Моно, 480 сэмплов на кадр.
    Microphone,
    /// Стерео, 960 сэмплов на кадр.
    System,
}

#[derive(Debug, Clone)]
pub struct SourceGroup {
    pub semantics: String,
    pub ssrcs: Vec<u32>,
}

#[cfg(not(target_os = "android"))]
pub(crate) const SAMPLE_RATE: u32 = 48_000;
pub(crate) const VOICE_BITRATE: u32 = 64_000;
pub(crate) const SYSTEM_BITRATE: u32 = 128_000;

pub(crate) fn pcm_to_bytes(samples: &[i16]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_le_bytes()).collect()
}

pub(crate) fn bytes_to_pcm(bytes: &[u8]) -> Vec<i16> {
    bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect()
}
