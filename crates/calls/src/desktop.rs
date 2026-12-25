use std::borrow::Cow;
use std::ffi::{CStr, c_char, c_void};
use std::future::Future;
use std::pin::Pin;
use std::sync::LazyLock;
use std::sync::atomic::AtomicU32;
use std::task::{Context, Poll};

use anyhow::Result;
use ntgcalls::{
    AudioDescription, Codec, Format, FrameData, MediaDescription, MediaSegmentPartStatus,
    MediaSource, NTgCalls, SsrcGroup, StreamDevice, StreamMode, VideoDescription, VideoRotation,
};
use ntgcalls_sys as sys;
use tgd_shared::{KeyNumbers, PhoneProtocol, PhoneRoute, VideoSource, VideoSources};
use tokio::sync::watch;
use tokio::time::{sleep, timeout};

use crate::*;

pub struct CallEngine(NTgCalls, Arc<Reporter>);

/// Сколько раз открывался канал данных: он открывается сразу после соединения.
static OPENED: LazyLock<watch::Sender<u64>> = LazyLock::new(|| watch::Sender::new(0));

/// Записи библиотеки уходят в `log`: по ним видно, почему не устанавливается связь.
unsafe extern "C" fn log_line(message: sys::ntg_log_message, _: *mut c_void) {
    let text = |text: *const c_char| match text.is_null() {
        true => Cow::Borrowed(""),
        // SAFETY: библиотека передаёт строки C, которые живут до конца вызова.
        false => unsafe { CStr::from_ptr(text) }.to_string_lossy(),
    };
    let line = text(message.message);
    if line.starts_with("Data channel opened") {
        OPENED.send_modify(|count| *count += 1);
    }
    let level = match message.level {
        sys::NTG_LOG_ERROR => log::Level::Error,
        sys::NTG_LOG_WARNING => log::Level::Warn,
        sys::NTG_LOG_INFO => log::Level::Info,
        _ => log::Level::Debug,
    };
    log::log!(target: "ntgcalls", level, "{}:{} {line}", text(message.file), message.line);
}

// SAFETY: каждый метод `NTgCalls` принимает `&self`, копирует указатель на экземпляр и
// выполняет вызов C в `spawn_blocking`; сам экземпляр защищён мьютексами библиотеки.
// Обработчики, единственное изменяемое поле, задаются в `new` до передачи между потоками.
unsafe impl Sync for CallEngine {}

/// Будущее метода `NTgCalls`: держит `&NTgCalls`, и потому без обёртки не `Send`.
struct Portable<F>(F);

// SAFETY: по той же причине, что и `Sync` для `CallEngine`.
unsafe impl<F> Send for Portable<F> {}

impl<F: Future> Future for Portable<F> {
    type Output = F::Output;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
        // SAFETY: структурное закрепление единственного поля, из-под которого ничего не двигают.
        unsafe { self.map_unchecked_mut(|s| &mut s.0) }.poll(cx)
    }
}

impl CallEngine {
    pub fn new(handler: EventHandler) -> Result<Self> {
        // Главный цикл GLib уже крутит GTK; второй дал бы гонку за контекст.
        #[cfg(target_os = "linux")]
        NTgCalls::enable_glib_loop(false)?;

        // SAFETY: функция живёт всё время программы и не ждёт данных.
        unsafe { sys::ntg_set_log_callback(Some(log_line), std::ptr::null_mut()) };
        let reporter = Reporter::new(handler);
        let mut calls = NTgCalls::new();

        let events = reporter.clone();
        calls.on_connection_change(move |chat, info| {
            use ntgcalls::ConnectionState::*;
            let state = match info.state {
                Connecting => ConnectionState::Connecting,
                Connected => ConnectionState::Connected,
                Failed | Timeout => ConnectionState::Failed,
                Closed => ConnectionState::Closed,
            };
            let presentation = info.kind == ntgcalls::ConnectionKind::Presentation;
            events.emit(EngineEvent::Connection { chat, presentation, state });
        });

        let events = reporter.clone();
        calls.on_frames(move |chat, mode, device, frames| {
            let number = |ssrc: i64| if is_direct(chat) { PEER } else { ssrc as u32 };
            let source = |ssrc: i64| match (mode, device) {
                (StreamMode::Playback, _) => FrameSource::Remote(number(ssrc)),
                (StreamMode::Capture, StreamDevice::Camera) => FrameSource::OwnCamera,
                (StreamMode::Capture, _) => FrameSource::OwnScreen,
            };
            match device {
                StreamDevice::Microphone | StreamDevice::Speaker => {
                    if mode == StreamMode::Playback {
                        let audio = frames
                            .into_iter()
                            .filter(|f| f.frame_data.codec == Codec::Pcm)
                            .map(|f| (number(f.ssrc), bytes_to_pcm(&f.data)))
                            .collect();
                        events.emit(EngineEvent::Audio(audio));
                    }
                }
                StreamDevice::Camera | StreamDevice::Screen => {
                    for frame in frames {
                        if frame.frame_data.codec != Codec::I420 {
                            continue;
                        }
                        events.emit(EngineEvent::Video(VideoFrame {
                            source: source(frame.ssrc),
                            width: frame.frame_data.width.into(),
                            height: frame.frame_data.height.into(),
                            rotation: degrees(frame.frame_data.rotation),
                            data: frame.data,
                        }));
                    }
                }
            }
        });

        let events = reporter.clone();
        calls.on_stream_end(move |chat, _, device| match device {
            StreamDevice::Screen => events.emit(EngineEvent::CaptureEnded { chat, screen: true }),
            StreamDevice::Camera => events.emit(EngineEvent::CaptureEnded { chat, screen: false }),
            StreamDevice::Microphone | StreamDevice::Speaker => {}
        });

        let events = reporter.clone();
        calls.on_request_participants(move |chat, _| {
            events.emit(EngineEvent::UnknownSpeaker { chat })
        });

        let events = reporter.clone();
        calls.on_request_broadcast_timestamp(move |chat| {
            events.emit(EngineEvent::BroadcastTime { chat });
        });

        let events = reporter.clone();
        calls.on_request_broadcast_part(move |chat, r| {
            events.emit(EngineEvent::BroadcastPart {
                chat,
                request: PartRequest {
                    segment_id: r.segment_id,
                    part_id: r.part_id,
                    limit: r.limit,
                    timestamp: r.timestamp,
                    quality_update: r.quality_update,
                    channel_id: r.channel_id,
                    quality: match r.quality {
                        ntgcalls::MediaSegmentQuality::Full => 2,
                        ntgcalls::MediaSegmentQuality::Medium => 1,
                        _ => 0,
                    },
                },
            })
        });

        let events = reporter.clone();
        calls.on_signaling_data(move |chat, data| events.emit(EngineEvent::Signal { chat, data }));

        let events = reporter.clone();
        calls.on_remote_source_change(move |chat, source| {
            let media = match source.device {
                StreamDevice::Microphone => PeerMedia::Microphone,
                StreamDevice::Camera => PeerMedia::Camera,
                StreamDevice::Screen => PeerMedia::Screen,
                StreamDevice::Speaker => return,
            };
            let active = source.state == ntgcalls::StreamStatus::Active;
            if is_direct(chat) {
                events.emit(EngineEvent::PeerMedia { chat, media, active });
            }
        });

        Ok(Self(calls, reporter))
    }

    // ---------------------------------------------------------------- личные звонки

    pub async fn protocol() -> Result<PhoneProtocol> {
        let ours = NTgCalls::get_protocol()?;
        Ok(PhoneProtocol {
            min_layer: ours.min_layer,
            max_layer: ours.max_layer,
            udp_p2p: ours.udp_p2p,
            udp_reflector: ours.udp_reflector,
            versions: ours.library_versions,
        })
    }

    /// Готовит личный звонок. Звонящему возвращает отпечаток его половины ключа, а тому, кому
    /// звонят, — саму половину; `key_hash` — присланный звонящим отпечаток.
    pub async fn create_direct(
        &self,
        user: i64,
        numbers: KeyNumbers,
        key_hash: Option<&[u8]>,
    ) -> Result<Vec<u8>> {
        let KeyNumbers { g, p, random } = numbers;
        Portable(self.0.create_p2p_call(user)).await?;
        let config = ntgcalls::DhConfig { g, p, random };
        Ok(Portable(self.0.init_exchange(user, &config, key_hash)).await?)
    }

    /// Складывает ключ из половин. Возвращает свою половину и отпечаток готового ключа; если
    /// чужая половина или отпечаток не те, что обещаны, — ошибка.
    pub async fn exchange(
        &self,
        user: i64,
        key: &[u8],
        fingerprint: i64,
    ) -> Result<(Vec<u8>, i64)> {
        let ready = Portable(self.0.exchange_keys(user, key, fingerprint)).await?;
        Ok((ready.g_a_or_b, ready.key_fingerprint))
    }

    pub async fn connect_direct(&self, user: i64, route: &PhoneRoute) -> Result<()> {
        let servers: Vec<_> = route
            .servers
            .iter()
            .map(|s| ntgcalls::RTCServer {
                id: s.id as u64,
                ipv4: s.ipv4.clone(),
                ipv6: s.ipv6.clone(),
                port: s.port,
                username: s.username.clone(),
                password: s.password.clone(),
                turn: s.turn,
                stun: s.stun,
                tcp: s.tcp,
                peer_tag: s.peer_tag.clone(),
            })
            .collect();
        let parameters = route.parameters.as_deref();
        let connect = self.0.connect_p2p(user, &servers, &route.versions, route.direct, parameters);
        Ok(Portable(connect).await?)
    }

    pub async fn signal(&self, user: i64, data: &[u8]) -> Result<()> {
        Ok(Portable(self.0.send_signaling_data(user, data)).await?)
    }

    /// Четыре эмодзи, по которым собеседники сверяют ключ.
    pub async fn emojis(&self, user: i64) -> Result<String> {
        Ok(Portable(self.0.get_emojis_fingerprint(user)).await?)
    }

    // ---------------------------------------------------------------- голосовые каналы

    /// Начинает звонок и возвращает параметры для `phone.joinGroupCall`.
    pub async fn create(&self, chat: i64) -> Result<String> {
        Ok(Portable(self.0.create_call(chat)).await?)
    }

    pub async fn connect(&self, chat: i64, params: &str, presentation: bool) -> Result<()> {
        let mut opened = OPENED.subscribe();
        let id = self.1.expect(chat, presentation);
        Portable(self.0.connect(chat, params, presentation)).await?;
        let reporter = self.1.clone();
        tokio::spawn(async move {
            let opened = async {
                let _ = opened.changed().await;
                // Обычно библиотека успевает сказать сама.
                sleep(Duration::from_millis(500)).await;
            };
            let _ = timeout(SILENCE, opened).await;
            reporter.settle(chat, presentation, id);
        });
        Ok(())
    }

    pub async fn init_presentation(&self, chat: i64) -> Result<String> {
        Ok(Portable(self.0.init_presentation(chat)).await?)
    }

    pub async fn stop_presentation(&self, chat: i64) -> Result<()> {
        self.1.forget(chat, true);
        Ok(Portable(self.0.stop_presentation(chat)).await?)
    }

    pub async fn stop(&self, chat: i64) -> Result<()> {
        self.1.forget(chat, false);
        self.1.forget(chat, true);
        Ok(Portable(self.0.stop(chat)).await?)
    }

    pub async fn set_muted(&self, chat: i64, muted: bool) -> Result<()> {
        if muted {
            Portable(self.0.mute(chat)).await?;
        } else {
            Portable(self.0.unmute(chat)).await?;
        }
        Ok(())
    }

    pub async fn mode(&self, chat: i64) -> Result<ConnectionMode> {
        Ok(match Portable(self.0.get_connection_mode(chat)).await? {
            ntgcalls::ConnectionMode::None => ConnectionMode::None,
            ntgcalls::ConnectionMode::Rtc => ConnectionMode::Rtc,
            ntgcalls::ConnectionMode::Stream | ntgcalls::ConnectionMode::Rtmp => {
                ConnectionMode::Stream
            }
        })
    }

    pub async fn set_capture(&self, chat: i64, capture: &Capture) -> Result<()> {
        let media = MediaDescription {
            microphone: Some(external_audio(1, VOICE_BITRATE)),
            speaker: capture.system_audio.then(|| external_audio(2, SYSTEM_BITRATE)),
            camera: capture.camera.as_ref().map(|v| video(v, MediaSource::Device)),
            screen: capture.screen.as_ref().map(|v| video(v, MediaSource::Desktop)),
        };
        Ok(Portable(self.0.set_stream_sources(chat, StreamMode::Capture, &media)).await?)
    }

    /// Просит отдавать звук и видео участников в события.
    pub async fn enable_playback(&self, chat: i64) -> Result<()> {
        // Нулевой размер — кадры приходят в исходном разрешении.
        let native = VideoDescription {
            media_source: MediaSource::External,
            width: 0,
            height: 0,
            fps: 60,
            input: String::new(),
            keep_open: true,
            // Без явного формата библиотека отдаёт сжатые кадры как есть.
            format: Some(Format::I420),
            decoder: None,
            encoder: None,
            hdr: None,
            adaptive_fps: None,
        };
        let media = MediaDescription {
            microphone: Some(external_audio(2, VOICE_BITRATE)),
            speaker: None,
            camera: Some(native.clone()),
            screen: Some(native),
        };
        Ok(Portable(self.0.set_stream_sources(chat, StreamMode::Playback, &media)).await?)
    }

    /// Подписывается на видео участника; возвращает SSRC его кадров.
    pub async fn add_video(
        &self,
        chat: i64,
        user: i64,
        endpoint: &str,
        groups: &[SourceGroup],
    ) -> Result<u32> {
        let groups: Vec<_> = groups
            .iter()
            .map(|g| SsrcGroup { semantics: g.semantics.clone(), ssrcs: g.ssrcs.clone() })
            .collect();
        Ok(Portable(self.0.add_incoming_video(chat, user, endpoint, &groups)).await?)
    }

    pub async fn remove_video(&self, chat: i64, endpoint: &str) -> Result<()> {
        Portable(self.0.remove_incoming_video(chat, endpoint)).await?;
        Ok(())
    }

    /// Отправляет 10 мс звука. Вызовы должны идти строго один за другим.
    pub async fn send_audio(&self, chat: i64, track: AudioTrack, samples: &[i16]) -> Result<()> {
        let device = match track {
            AudioTrack::Microphone => StreamDevice::Microphone,
            AudioTrack::System => StreamDevice::Speaker,
        };
        let info = FrameData {
            absolute_capture_timestamp_ms: 0,
            rotation: VideoRotation::VideoRotation0,
            width: 0,
            height: 0,
            codec: Codec::Pcm,
            keyframe: false,
        };
        let data = pcm_to_bytes(samples);
        Ok(Portable(self.0.send_external_frame(chat, device, &data, &info)).await?)
    }

    pub async fn send_broadcast_time(&self, chat: i64, time: i64) -> Result<()> {
        Ok(Portable(self.0.send_broadcast_timestamp(chat, time)).await?)
    }

    pub async fn send_broadcast_part(
        &self,
        chat: i64,
        request: &PartRequest,
        status: PartStatus,
        data: Option<&[u8]>,
    ) -> Result<()> {
        let status = match status {
            PartStatus::NotReady => MediaSegmentPartStatus::NotReady,
            PartStatus::ResyncNeeded => MediaSegmentPartStatus::ResyncNeeded,
            PartStatus::Success => MediaSegmentPartStatus::Success,
        };
        let PartRequest { segment_id, part_id, quality_update, .. } = *request;
        let send =
            self.0.send_broadcast_part(chat, segment_id, part_id, status, quality_update, data);
        Ok(Portable(send).await?)
    }

    /// Экраны, окна и камеры. Опрос устройств медленный, поэтому уходит из рабочих потоков.
    pub async fn video_sources() -> Result<VideoSources> {
        let listed = tokio::task::spawn_blocking(NTgCalls::get_media_devices).await?;
        let convert = |list: Vec<ntgcalls::DeviceInfo>| {
            list.into_iter().map(|d| VideoSource { id: d.metadata, name: d.name }).collect()
        };
        // Библиотека опрашивает звук, экраны и камеры разом: не ответил звуковой сервер —
        // не отдаёт ничего. Показу экрана звук не нужен, поэтому его источник знаем сами.
        let mut sources = match listed {
            Ok(devices) => VideoSources {
                screens: name_screens(convert(devices.screen)),
                cameras: convert(devices.camera),
                problem: None,
            },
            Err(error) => {
                tracing::warn!("список экранов и камер: {error}");
                VideoSources {
                    screens: vec![whole_desktop()],
                    cameras: Vec::new(),
                    problem: Some(format!("Система не отдала список камер: {error}")),
                }
            }
        };
        if under_wayland() {
            sources.screens = vec![portal_choice()];
        }
        Ok(sources)
    }
}

/// Библиотека называет безымянные мониторы одинаково — «Screen», и не понять, какой где.
fn name_screens(mut screens: Vec<VideoSource>) -> Vec<VideoSource> {
    let only = screens.len() == 1;
    for (number, screen) in (1..).zip(&mut screens) {
        if screen.name.is_empty() || screen.name == "Screen" {
            screen.name =
                if only { "Весь экран".into() } else { format!("Экран {number}") };
        }
    }
    screens
}

/// Все мониторы одной картинкой: этот номер WebRTC понимает на любой системе.
fn whole_desktop() -> VideoSource {
    VideoSource {
        id: r#"{"id":-1,"display_id":-1}"#.into(), name: "Весь рабочий стол".into()
    }
}

/// В Wayland программа не видит ни экранов, ни окон: выбор показывает сама система.
///
/// Номер каждый раз новый, потому что по нему WebRTC помнит прошлый выбор: со старым номером
/// система молча показала бы то же окно, что и раньше.
fn portal_choice() -> VideoSource {
    static NEXT: AtomicU32 = AtomicU32::new(1_000_000);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    VideoSource {
        id: format!(r#"{{"id":{id},"display_id":0}}"#),
        name: "Экран или окно — система спросит, что показать".into(),
    }
}

/// Тот же признак, по которому WebRTC выбирает способ захвата.
fn under_wayland() -> bool {
    let set = |name| std::env::var(name).unwrap_or_default();
    cfg!(target_os = "linux")
        && set("XDG_SESSION_TYPE").starts_with("wayland")
        && !set("WAYLAND_DISPLAY").is_empty()
}

fn external_audio(channels: u8, bitrate: u32) -> AudioDescription {
    AudioDescription {
        media_source: MediaSource::External,
        sample_rate: SAMPLE_RATE,
        channel_count: channels,
        input: String::new(),
        keep_open: true,
        bitrate: Some(bitrate),
        // Без явного формата библиотека считает внешний звук уже сжатым в Opus.
        format: Some(Format::Pcm),
        max_delay_ms: None,
    }
}

fn video(input: &VideoInput, source: MediaSource) -> VideoDescription {
    VideoDescription {
        media_source: source,
        width: input.width,
        height: input.height,
        fps: input.fps,
        input: input.device.clone(),
        // Иначе включение камеры посреди стрима открывало бы захват экрана заново.
        keep_open: true,
        format: None,
        decoder: None,
        encoder: None,
        hdr: None,
        adaptive_fps: Some(true),
    }
}

fn degrees(rotation: VideoRotation) -> u32 {
    match rotation {
        VideoRotation::VideoRotation0 => 0,
        VideoRotation::VideoRotation90 => 90,
        VideoRotation::VideoRotation180 => 180,
        VideoRotation::VideoRotation270 => 270,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use tokio::sync::mpsc;
    use tokio::time::{Instant, interval, timeout};

    use super::*;

    const CHAT: i64 = 1;
    const TONE: f32 = 440.0;
    const SIZE: (u16, u16) = (320, 180);
    const GREY: u8 = 180;

    type Events = mpsc::UnboundedReceiver<EngineEvent>;

    /// Известное простое число Telegram: тем же оно приходит и с сервера.
    const PRIME: &str = "c71caeb9c6b1c9048e6c522f70f13f73980d40238e3e21c14934d037563d930f\
        48198a0aa7c14058229493d22530f4dbfa336f6e0ac925139543aed44cce7c37\
        20fd51f69458705ac68cd4fe6b6b13abdc9746512969328454f18faf8c595f64\
        2477fe96bb2a941d5bcd1d4ac8cc49880708fa9b378e3c4f3a9060bee67cf9a4\
        a4a695811051907e162753b56b0f6b410dba74d8a84b2a14b3144e0ef1284754\
        fd17ed950d5965b4b9dd46582db1178d169c6bc465b0d6ff9ca3928fef5b9ae4\
        e418fc15e83ebea0f87fa9ff5eed70050ded2849f47bf959d956850ce929851f\
        0d8115f635b105ee2e4e15d04b2454bf6f4fadf034b10403119cd8e3b92fcc5b";

    fn numbers(random: u8) -> KeyNumbers {
        let digits = PRIME.as_bytes().as_chunks::<2>().0;
        let byte =
            |pair: &[u8; 2]| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap();
        KeyNumbers { g: 3, p: digits.iter().map(byte).collect(), random: vec![random; 256] }
    }

    /// Две стороны личного звонка. Telegram заменяет передача сообщений напрямую, а ключи,
    /// кодеки и сеть настоящие.
    async fn pair() -> [(Arc<CallEngine>, Events); 2] {
        let side = || {
            let (events, received) = mpsc::unbounded_channel();
            let (signal, signals) = mpsc::unbounded_channel();
            let engine = CallEngine::new(Box::new(move |event| match event {
                EngineEvent::Signal { data, .. } => drop(signal.send(data)),
                event => drop(events.send(event)),
            }));
            (Arc::new(engine.unwrap()), received, signals)
        };
        let ((a, mut a_events, a_signals), (b, mut b_events, b_signals)) = (side(), side());
        let hash = a.create_direct(CHAT, numbers(1), None).await.unwrap();
        let answer = b.create_direct(CHAT, numbers(2), Some(&hash)).await.unwrap();
        let (key, fingerprint) = a.exchange(CHAT, &answer, 0).await.unwrap();
        assert_eq!(b.exchange(CHAT, &key, fingerprint).await.unwrap().1, fingerprint);
        let emojis = a.emojis(CHAT).await.unwrap();
        assert!(!emojis.is_empty());
        assert_eq!(emojis, b.emojis(CHAT).await.unwrap());

        for engine in [&a, &b] {
            engine.set_capture(CHAT, &Capture::default()).await.unwrap();
            engine.enable_playback(CHAT).await.unwrap();
        }
        for (target, mut signals) in [(b.clone(), a_signals), (a.clone(), b_signals)] {
            tokio::spawn(async move {
                while let Some(data) = signals.recv().await {
                    let _ = target.signal(CHAT, &data).await;
                }
            });
        }
        let versions = CallEngine::protocol().await.unwrap().versions;
        let route = PhoneRoute { servers: vec![], versions, direct: true, parameters: None };
        for engine in [&b, &a] {
            engine.connect_direct(CHAT, &route).await.unwrap();
        }
        for events in [&mut a_events, &mut b_events] {
            wait(events, |event| {
                let EngineEvent::Connection { state, .. } = event else { return None };
                (state == ConnectionState::Connected).then_some(())
            })
            .await;
        }
        [(a, a_events), (b, b_events)]
    }

    #[tokio::test]
    async fn a_swapped_key_is_noticed() {
        let engine = |_| CallEngine::new(Box::new(|_| {})).unwrap();
        let [a, b, thief] = [0, 1, 2].map(engine);
        let hash = a.create_direct(CHAT, numbers(1), None).await.unwrap();
        thief.create_direct(CHAT, numbers(3), None).await.unwrap();
        let answer = b.create_direct(CHAT, numbers(2), Some(&hash)).await.unwrap();
        let (key, fingerprint) = thief.exchange(CHAT, &answer, 0).await.unwrap();
        assert!(b.exchange(CHAT, &key, fingerprint).await.is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_other_side_knows_what_is_shown() {
        let [(sender, _sent), (_viewer, mut seen)] = pair().await;
        let external = VideoDescription {
            format: Some(Format::I420),
            ..video(
                &VideoInput { device: String::new(), width: 320, height: 180, fps: 30 },
                MediaSource::External,
            )
        };
        let show = async |camera, screen| {
            let media = MediaDescription {
                microphone: Some(external_audio(1, VOICE_BITRATE)),
                speaker: None,
                camera,
                screen,
            };
            let set = sender.0.set_stream_sources(CHAT, StreamMode::Capture, &media);
            Portable(set).await.unwrap();
        };
        let mut told = async |media, active| {
            wait(&mut seen, |event| match event {
                EngineEvent::PeerMedia { media: m, active: a, .. } => {
                    (m == media && a == active).then_some(())
                }
                _ => None,
            })
            .await;
        };
        // О включённом микрофоне узнают ещё до «соединено», поэтому здесь его не ждём.
        show(Some(external.clone()), None).await;
        told(PeerMedia::Camera, true).await;
        show(None, Some(external)).await;
        told(PeerMedia::Screen, true).await;
        show(None, None).await;
        told(PeerMedia::Screen, false).await;
        sender.set_muted(CHAT, true).await.unwrap();
        told(PeerMedia::Microphone, false).await;
        sender.set_muted(CHAT, false).await.unwrap();
        told(PeerMedia::Microphone, true).await;
    }

    async fn wait<T>(events: &mut Events, mut check: impl FnMut(EngineEvent) -> Option<T>) -> T {
        let search = async {
            loop {
                if let Some(found) = check(events.recv().await.expect("движок остановлен"))
                {
                    return found;
                }
            }
        };
        timeout(Duration::from_secs(15), search).await.expect("не дождались")
    }

    /// Говорит тоном, пока задачу не остановят.
    fn hum(engine: Arc<CallEngine>) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut tick = interval(Duration::from_millis(10));
            for start in (0..).step_by(480) {
                tick.tick().await;
                let samples: Vec<i16> = (start..start + 480)
                    .map(|i| {
                        let phase = i as f32 * TONE / SAMPLE_RATE as f32;
                        ((phase.fract() * std::f32::consts::TAU).sin() * 12_000.0) as i16
                    })
                    .collect();
                engine.send_audio(CHAT, AudioTrack::Microphone, &samples).await.unwrap();
            }
        })
    }

    /// Доля энергии звука, которая приходится на частоту тона: 1 — чистый тон, 0 — его нет.
    fn purity(samples: &[f32]) -> f32 {
        let (mut re, mut im, mut energy) = (0.0, 0.0, 0.0);
        for (i, sample) in samples.iter().enumerate() {
            let phase = i as f32 * TONE / SAMPLE_RATE as f32;
            let (sin, cos) = (phase.fract() * std::f32::consts::TAU).sin_cos();
            re += sample * cos;
            im += sample * sin;
            energy += sample * sample;
        }
        2.0 * (re * re + im * im) / (samples.len() as f32 * energy.max(1.0))
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn people_hear_each_other() {
        let mut sides = pair().await;
        let voices: Vec<_> = sides.iter().map(|(engine, _)| hum(engine.clone())).collect();
        for (_, events) in &mut sides {
            let mut heard = Vec::new();
            let clear = wait(events, |event| {
                let EngineEvent::Audio(people) = event else { return None };
                for (source, stereo) in people {
                    assert_eq!(source, PEER);
                    assert_eq!(stereo.len(), 960, "ждём 10 мс стерео");
                    heard.extend(stereo.chunks(2).map(|pair| f32::from(pair[0])));
                }
                // Начало искажено подстройкой буферов, поэтому слушаем последние 200 мс.
                let last = &heard[heard.len().saturating_sub(9_600)..];
                let loud = last.iter().map(|s| s.abs()).fold(0.0, f32::max) > 6_000.0;
                let clear = purity(last);
                (last.len() == 9_600 && loud && clear > 0.95).then_some(clear)
            })
            .await;
            assert!(clear <= 1.01, "{clear}");
        }
        voices.iter().for_each(|voice| voice.abort());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn video_arrives_as_raw_pictures() {
        let [(sender, _sent), (_viewer, mut seen)] = pair().await;
        let input =
            VideoInput { device: String::new(), width: SIZE.0 as _, height: SIZE.1 as _, fps: 30 };
        // Так же описан показ экрана на Android: несжатые кадры от нас самих.
        let camera =
            VideoDescription { format: Some(Format::I420), ..video(&input, MediaSource::External) };
        let media = MediaDescription {
            microphone: Some(external_audio(1, VOICE_BITRATE)),
            speaker: None,
            camera: Some(camera),
            screen: None,
        };
        Portable(sender.0.set_stream_sources(CHAT, StreamMode::Capture, &media)).await.unwrap();
        let show = tokio::spawn(async move {
            let luma = usize::from(SIZE.0) * usize::from(SIZE.1);
            let mut picture = vec![GREY; luma];
            picture.resize(luma * 3 / 2, 128);
            let mut tick = interval(Duration::from_millis(33));
            let start = Instant::now();
            loop {
                tick.tick().await;
                let info = FrameData {
                    absolute_capture_timestamp_ms: start.elapsed().as_millis() as i64,
                    rotation: VideoRotation::VideoRotation0,
                    width: SIZE.0,
                    height: SIZE.1,
                    codec: Codec::I420,
                    keyframe: false,
                };
                let send =
                    sender.0.send_external_frame(CHAT, StreamDevice::Camera, &picture, &info);
                let _ = Portable(send).await;
            }
        });
        let frame = wait(&mut seen, |event| match event {
            EngineEvent::Video(frame) if frame.source == FrameSource::Remote(PEER) => Some(frame),
            _ => None,
        })
        .await;
        show.abort();
        let (width, height) = (frame.width as usize, frame.height as usize);
        assert_eq!(frame.data.len(), width * height * 3 / 2, "{width}×{height}");
        let middle = frame.data[width * height / 2 + width / 2];
        assert!(middle.abs_diff(GREY) < 12, "яркость {middle} вместо {GREY}");
    }

    /// Картинка с экрана через системный выбор Wayland. Звуковой сервер при этом не нужен.
    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "нужен портал показа экрана"]
    async fn the_screen_is_shown_without_a_sound_server() {
        let sources = CallEngine::video_sources().await.unwrap();
        println!("{sources:?}");
        let [(sender, _sent), (_viewer, mut seen)] = pair().await;
        // В программе этот цикл крутит GTK.
        NTgCalls::enable_glib_loop(true).unwrap();
        let screen =
            VideoInput { device: sources.screens[0].id.clone(), width: 1280, height: 720, fps: 30 };
        let media = MediaDescription {
            microphone: Some(external_audio(1, VOICE_BITRATE)),
            speaker: None,
            camera: Some(video(&screen, MediaSource::Desktop)),
            screen: None,
        };
        Portable(sender.0.set_stream_sources(CHAT, StreamMode::Capture, &media)).await.unwrap();
        let blue = wait(&mut seen, |event| match event {
            EngineEvent::Video(frame) if frame.source == FrameSource::Remote(PEER) => {
                let luma = (frame.width * frame.height) as usize;
                let (y, u) = (frame.data[luma / 2], frame.data[luma + luma / 8]);
                (y < 60 && u > 200).then_some((frame.width, frame.height, y, u))
            }
            _ => None,
        })
        .await;
        println!("картинка дошла: {blue:?}");
    }

    /// Голосовой сервер на одного: принимает параметры входа и отвечает, как Telegram.
    /// Возвращает ответ и канал, куда придёт номер источника первого звука.
    fn server(join: &str) -> (String, std::sync::mpsc::Receiver<u32>) {
        use std::net::UdpSocket;
        use std::time::Instant;

        use str0m::crypto::Fingerprint;
        use str0m::media::MediaKind;
        use str0m::net::{Protocol, Receive};
        use str0m::{Candidate, Event, IceCreds, Input, Output, Rtc};

        let join: serde_json::Value = serde_json::from_str(join).unwrap();
        // Сеть заворачивать на 127.0.0.1 WebRTC отказывается, нужен адрес настоящего адаптера.
        let route = UdpSocket::bind("0.0.0.0:0").unwrap();
        route.connect("192.0.2.1:9").unwrap();
        let socket = UdpSocket::bind((route.local_addr().unwrap().ip(), 0)).unwrap();
        let address = socket.local_addr().unwrap();

        let mut rtc = Rtc::builder().set_rtp_mode(true).build(Instant::now());
        rtc.add_local_candidate(Candidate::host(address, "udp").unwrap());
        let text = |value: &serde_json::Value| value.as_str().unwrap().to_owned();
        let print = &join["fingerprints"][0];
        let bytes = text(&print["fingerprint"])
            .split(':')
            .map(|byte| u8::from_str_radix(byte, 16).unwrap())
            .collect();
        assert_eq!(print["setup"], "passive");
        let mut api = rtc.direct_api();
        // Соединением управляет сервер, как у Telegram: путь выбирает он.
        api.set_ice_controlling(true);
        api.set_remote_ice_credentials(IceCreds {
            ufrag: text(&join["ufrag"]),
            pass: text(&join["pwd"]),
        });
        api.set_remote_fingerprint(Fingerprint { hash_func: text(&print["hash"]), bytes });
        api.start_dtls(true).unwrap();
        api.start_sctp(true);
        let ssrc = join["ssrc"].as_i64().unwrap() as u32;
        api.declare_media("0".into(), MediaKind::Audio);
        api.expect_stream_rx(ssrc.into(), None, "0".into(), None);
        let creds = api.local_ice_credentials();
        let own: Vec<String> =
            api.local_dtls_fingerprint().bytes.iter().map(|b| format!("{b:02X}")).collect();
        let answer = serde_json::json!({
            "transport": {
                "ufrag": creds.ufrag,
                "pwd": creds.pass,
                "fingerprints": [{ "hash": "sha-256", "setup": "active", "fingerprint": own.join(":") }],
                "candidates": [{
                    "id": "1", "component": "1", "foundation": "1", "generation": "0", "network": "0",
                    "priority": "2130706431", "protocol": "udp", "type": "host",
                    "ip": address.ip().to_string(), "port": address.port().to_string(),
                }],
            },
            "audio": {
                "payload-types": [{
                    "id": 111, "name": "opus", "clockrate": 48000, "channels": 2,
                    "parameters": { "minptime": 10, "useinbandfec": 1 },
                }],
                "rtp-hdrexts": [{ "id": 1, "uri": "urn:ietf:params:rtp-hdrext:ssrc-audio-level" }],
            },
            // Без видеокодеков библиотека аварийно завершает программу; Telegram присылает их всегда.
            "video": {
                "endpoint": "1",
                "payload-types": [
                    {
                        "id": 100, "name": "VP8", "clockrate": 90000,
                        "rtcp-fbs": [
                            { "type": "transport-cc" }, { "type": "ccm", "subtype": "fir" },
                            { "type": "nack" }, { "type": "nack", "subtype": "pli" },
                        ],
                    },
                    { "id": 101, "name": "rtx", "clockrate": 90000, "parameters": { "apt": 100 } },
                ],
                "rtp-hdrexts": [{ "id": 3, "uri": "http://www.ietf.org/id/draft-holmer-rmcat-transport-wide-cc-extensions-01" }],
            },
        });

        let (heard, first) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut buffer = vec![0; 2000];
            let end = Instant::now() + Duration::from_secs(25);
            while Instant::now() < end {
                let until = match rtc.poll_output() {
                    Ok(Output::Transmit(packet)) => {
                        let _ = socket.send_to(&packet.contents, packet.destination);
                        continue;
                    }
                    Ok(Output::Event(Event::RtpPacket(packet))) => {
                        let _ = heard.send(*packet.header.ssrc);
                        continue;
                    }
                    Ok(Output::Event(event)) => {
                        eprintln!("сервер: {event:?}");
                        continue;
                    }
                    Ok(Output::Timeout(until)) => until,
                    Err(error) => return eprintln!("сервер остановился: {error}"),
                };
                let pause = until.saturating_duration_since(Instant::now());
                let pause = pause.clamp(Duration::from_millis(1), Duration::from_millis(100));
                socket.set_read_timeout(Some(pause)).unwrap();
                let now = Instant::now();
                let fed = match socket.recv_from(&mut buffer) {
                    Ok((size, source)) => {
                        match Receive::new(Protocol::Udp, source, address, &buffer[..size]) {
                            Ok(packet) => rtc.handle_input(Input::Receive(now, packet)),
                            Err(_) => Ok(()),
                        }
                    }
                    Err(_) => rtc.handle_input(Input::Timeout(Instant::now())),
                };
                if let Err(error) = fed {
                    return eprintln!("сервер остановился: {error}");
                }
            }
        });
        (answer.to_string(), first)
    }

    /// Тот же порядок шагов, что в `Voice::connect`.
    #[tokio::test(flavor = "multi_thread")]
    async fn joins_a_channel_through_a_server() {
        let (events, mut received) = mpsc::unbounded_channel();
        let engine =
            Arc::new(CallEngine::new(Box::new(move |event| drop(events.send(event)))).unwrap());
        const ROOM: i64 = -1001;
        let params = engine.create(ROOM).await.unwrap();
        let (answer, heard) = server(&params);
        engine.set_capture(ROOM, &Capture::default()).await.unwrap();
        engine.enable_playback(ROOM).await.unwrap();
        let started = Instant::now();
        engine.connect(ROOM, &answer, false).await.unwrap();
        let state = wait(&mut received, |event| match event {
            EngineEvent::Connection { state: ConnectionState::Connecting, .. } => None,
            EngineEvent::Connection { state, .. } => Some(state),
            _ => None,
        })
        .await;
        assert_eq!(state, ConnectionState::Connected, "за {:?}", started.elapsed());

        let voice = tokio::spawn({
            let engine = engine.clone();
            async move {
                let mut tick = interval(Duration::from_millis(10));
                loop {
                    tick.tick().await;
                    let samples = [3_000; 480];
                    let _ = engine.send_audio(ROOM, AudioTrack::Microphone, &samples).await;
                }
            }
        });
        let ssrc: serde_json::Value = serde_json::from_str(&params).unwrap();
        let first = tokio::task::spawn_blocking(move || heard.recv_timeout(Duration::from_secs(8)));
        let first = first.await.unwrap().expect("сервер не услышал микрофон");
        assert_eq!(first, ssrc["ssrc"].as_i64().unwrap() as u32);
        voice.abort();
    }
}
