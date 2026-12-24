use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use anyhow::Result;
use ntgcalls::{
    AudioDescription, Codec, Format, FrameData, MediaDescription, MediaSegmentPartStatus,
    MediaSource, NTgCalls, SsrcGroup, StreamDevice, StreamMode, VideoDescription, VideoRotation,
};
use tgd_shared::{VideoSource, VideoSources};

use crate::*;

pub struct CallEngine(NTgCalls);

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

        let handler = std::sync::Arc::new(handler);
        let mut calls = NTgCalls::new();

        let emit = handler.clone();
        calls.on_connection_change(move |chat, info| {
            use ntgcalls::ConnectionState::*;
            let state = match info.state {
                Connecting => ConnectionState::Connecting,
                Connected => ConnectionState::Connected,
                Failed | Timeout => ConnectionState::Failed,
                Closed => ConnectionState::Closed,
            };
            let presentation = info.kind == ntgcalls::ConnectionKind::Presentation;
            emit(EngineEvent::Connection { chat, presentation, state });
        });

        let emit = handler.clone();
        calls.on_frames(move |_, mode, device, frames| {
            let source = |ssrc: i64| match (mode, device) {
                (StreamMode::Playback, _) => FrameSource::Remote(ssrc as u32),
                (StreamMode::Capture, StreamDevice::Camera) => FrameSource::OwnCamera,
                (StreamMode::Capture, _) => FrameSource::OwnScreen,
            };
            match device {
                StreamDevice::Microphone | StreamDevice::Speaker => {
                    if mode == StreamMode::Playback {
                        let audio = frames
                            .into_iter()
                            .filter(|f| f.frame_data.codec == Codec::Pcm)
                            .map(|f| (f.ssrc as u32, bytes_to_pcm(&f.data)))
                            .collect();
                        emit(EngineEvent::Audio(audio));
                    }
                }
                StreamDevice::Camera | StreamDevice::Screen => {
                    for frame in frames {
                        if frame.frame_data.codec != Codec::I420 {
                            continue;
                        }
                        emit(EngineEvent::Video(VideoFrame {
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

        let emit = handler.clone();
        calls.on_stream_end(move |chat, _, device| match device {
            StreamDevice::Screen => emit(EngineEvent::CaptureEnded { chat, screen: true }),
            StreamDevice::Camera => emit(EngineEvent::CaptureEnded { chat, screen: false }),
            StreamDevice::Microphone | StreamDevice::Speaker => {}
        });

        let emit = handler.clone();
        calls.on_request_participants(move |chat, _| emit(EngineEvent::UnknownSpeaker { chat }));

        let emit = handler.clone();
        calls.on_request_broadcast_timestamp(move |chat| emit(EngineEvent::BroadcastTime { chat }));

        calls.on_request_broadcast_part(move |chat, r| {
            handler(EngineEvent::BroadcastPart {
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

        Ok(Self(calls))
    }

    /// Начинает звонок и возвращает параметры для `phone.joinGroupCall`.
    pub async fn create(&self, chat: i64) -> Result<String> {
        Ok(Portable(self.0.create_call(chat)).await?)
    }

    pub async fn connect(&self, chat: i64, params: &str, presentation: bool) -> Result<()> {
        Ok(Portable(self.0.connect(chat, params, presentation)).await?)
    }

    pub async fn init_presentation(&self, chat: i64) -> Result<String> {
        Ok(Portable(self.0.init_presentation(chat)).await?)
    }

    pub async fn stop_presentation(&self, chat: i64) -> Result<()> {
        Ok(Portable(self.0.stop_presentation(chat)).await?)
    }

    pub async fn stop(&self, chat: i64) -> Result<()> {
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
        tokio::task::spawn_blocking(|| {
            let devices = NTgCalls::get_media_devices()?;
            let convert = |list: Vec<ntgcalls::DeviceInfo>| {
                list.into_iter().map(|d| VideoSource { id: d.metadata, name: d.name }).collect()
            };
            Ok(VideoSources { screens: convert(devices.screen), cameras: convert(devices.camera) })
        })
        .await?
    }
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

    /// Две стороны прямого звонка: сервер не нужен, а кодеки и сеть настоящие.
    async fn pair() -> [(Arc<CallEngine>, Events); 2] {
        let side = || {
            let (events, received) = mpsc::unbounded_channel();
            let (signal, signals) = mpsc::unbounded_channel();
            let mut engine =
                CallEngine::new(Box::new(move |event| drop(events.send(event)))).unwrap();
            engine.0.on_signaling_data(move |_, data| drop(signal.send(data)));
            (Arc::new(engine), received, signals)
        };
        let ((a, mut a_events, a_signals), (b, mut b_events, b_signals)) = (side(), side());
        for (engine, outgoing) in [(&a, true), (&b, false)] {
            Portable(engine.0.create_p2p_call(CHAT)).await.unwrap();
            Portable(engine.0.skip_exchange(CHAT, &[7; 256], outgoing)).await.unwrap();
        }
        for (target, mut signals) in [(b.clone(), a_signals), (a.clone(), b_signals)] {
            tokio::spawn(async move {
                while let Some(data) = signals.recv().await {
                    let _ = Portable(target.0.send_signaling_data(CHAT, &data)).await;
                }
            });
        }
        for engine in [&b, &a] {
            let versions = ["8.0.0".to_owned()];
            Portable(engine.0.connect_p2p(CHAT, &[], &versions, true, None)).await.unwrap();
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
        for (engine, _) in &sides {
            engine.set_capture(CHAT, &Capture::default()).await.unwrap();
            engine.enable_playback(CHAT).await.unwrap();
        }
        let voices: Vec<_> = sides.iter().map(|(engine, _)| hum(engine.clone())).collect();
        for (_, events) in &mut sides {
            let mut heard = Vec::new();
            let clear = wait(events, |event| {
                let EngineEvent::Audio(people) = event else { return None };
                for (_, stereo) in people {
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
        let [(sender, _sent), (viewer, mut seen)] = pair().await;
        viewer.enable_playback(CHAT).await.unwrap();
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
            EngineEvent::Video(frame) if matches!(frame.source, FrameSource::Remote(_)) => {
                Some(frame)
            }
            _ => None,
        })
        .await;
        show.abort();
        let (width, height) = (frame.width as usize, frame.height as usize);
        assert_eq!(frame.data.len(), width * height * 3 / 2, "{width}×{height}");
        let middle = frame.data[width * height / 2 + width / 2];
        assert!(middle.abs_diff(GREY) < 12, "яркость {middle} вместо {GREY}");
    }
}
