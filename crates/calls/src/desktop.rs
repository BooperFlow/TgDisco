use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use anyhow::Result;
use ntgcalls::{
    AudioDescription, Codec, FrameData, MediaDescription, MediaSegmentPartStatus, MediaSource,
    NTgCalls, SsrcGroup, StreamDevice, StreamMode, VideoDescription, VideoRotation,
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
            format: None,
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
        format: None,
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
