//! Медиачасть групповых звонков Telegram.
//!
//! На компьютере NTgCalls подключается напрямую, на Android — через его Java-обёртку:
//! C-интерфейс из мобильной сборки не экспортируется. Наружу обе дороги выглядят одинаково.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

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

/// Если за 10 секунд связи нет, библиотека сообщает об этом сама. Молчит дольше — связь есть.
const SILENCE: Duration = Duration::from_secs(12);

/// Передаёт события приложению и досылает потерянное «соединено».
///
/// Библиотека подписывается на него последним шагом подключения. На загруженном компьютере
/// связь устанавливается раньше, и событие пропадает, хотя разговор уже идёт.
struct Reporter {
    handler: EventHandler,
    /// Подключения, о которых библиотека ещё ничего не сказала: группа и показ ли это экрана.
    silent: Mutex<HashMap<(i64, bool), u64>>,
}

impl Reporter {
    fn new(handler: EventHandler) -> Arc<Self> {
        Arc::new(Self { handler, silent: Mutex::default() })
    }

    fn emit(&self, event: EngineEvent) {
        if let EngineEvent::Connection { chat, presentation, state } = &event
            && *state != ConnectionState::Connecting
        {
            self.silent.lock().unwrap().remove(&(*chat, *presentation));
        }
        (self.handler)(event);
    }

    /// Начинается подключение; номер нужен для [`Self::settle`].
    fn expect(&self, chat: i64, presentation: bool) -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        self.silent.lock().unwrap().insert((chat, presentation), id);
        id
    }

    fn forget(&self, chat: i64, presentation: bool) {
        self.silent.lock().unwrap().remove(&(chat, presentation));
    }

    /// Соединение точно есть. Сообщает о нём, если библиотека промолчала.
    fn settle(&self, chat: i64, presentation: bool, id: u64) {
        {
            let mut silent = self.silent.lock().unwrap();
            if silent.get(&(chat, presentation)) != Some(&id) {
                return;
            }
            silent.remove(&(chat, presentation));
        }
        tracing::warn!("библиотека не сообщила о соединении");
        let state = ConnectionState::Connected;
        (self.handler)(EngineEvent::Connection { chat, presentation, state });
    }
}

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
    /// Личный звонок: служебные данные для второй стороны, уже зашифрованные.
    Signal {
        chat: i64,
        data: Vec<u8>,
    },
    /// Личный звонок: собеседник включил или выключил микрофон, камеру или показ экрана.
    PeerMedia {
        chat: i64,
        media: PeerMedia,
        active: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerMedia {
    Microphone,
    Camera,
    Screen,
}

/// Номер, под которым приходят звук и видео собеседника в личном звонке. Настоящие номера
/// источников там случайны, а собеседник один: камера и экран идут по очереди.
pub const PEER: u32 = 1;

/// Личный звонок отличается знаком: у людей номера положительные, у групп отрицательные.
pub fn is_direct(chat: i64) -> bool {
    chat > 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallControl {
    ToggleMute,
    Leave,
    /// Ответить на входящий звонок.
    Answer,
    Decline,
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
    bytes.as_chunks().0.iter().map(|b| i16::from_le_bytes(*b)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lost_connection_event_is_sent_once() {
        let (events, received) = std::sync::mpsc::channel();
        let reporter = Reporter::new(Box::new(move |event| {
            if let EngineEvent::Connection { chat, state, .. } = event {
                events.send((chat, state)).unwrap();
            }
        }));
        let say = |chat, state| {
            reporter.emit(EngineEvent::Connection { chat, presentation: false, state });
        };
        let all = || received.try_iter().collect::<Vec<_>>();

        // Библиотека сказала только «соединяюсь».
        let id = reporter.expect(1, false);
        say(1, ConnectionState::Connecting);
        reporter.settle(1, false, id);
        reporter.settle(1, false, id);
        assert_eq!(all(), [(1, ConnectionState::Connecting), (1, ConnectionState::Connected)]);

        // Библиотека сама сообщила об отказе.
        let id = reporter.expect(2, false);
        say(2, ConnectionState::Failed);
        reporter.settle(2, false, id);
        assert_eq!(all(), [(2, ConnectionState::Failed)]);

        // Из канала вышли и тут же вошли снова: прошлое подключение уже ничего не решает.
        let old = reporter.expect(3, false);
        reporter.forget(3, false);
        let new = reporter.expect(3, false);
        reporter.settle(3, false, old);
        assert_eq!(all(), []);
        reporter.settle(3, false, new);
        assert_eq!(all(), [(3, ConnectionState::Connected)]);
    }
}
