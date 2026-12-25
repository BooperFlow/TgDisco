//! Мост к `app.tgdisco.CallBridge` (Kotlin), который держит Java-обёртку NTgCalls.

use std::sync::OnceLock;

use anyhow::{Context, Result, anyhow};
use jni::objects::{
    GlobalRef, JByteArray, JClass, JLongArray, JObject, JObjectArray, JString, JValue,
};
use jni::sys::{jboolean, jint, jlong};
use jni::{JNIEnv, JavaVM};
use tgd_shared::{KeyNumbers, PhoneProtocol, PhoneRoute, VideoSources};

use crate::*;

struct Java {
    vm: JavaVM,
    /// Класс сохранён из потока Java: загрузчик классов нативного потока его не нашёл бы.
    bridge: GlobalRef,
}

static JAVA: OnceLock<Java> = OnceLock::new();
static REPORTER: OnceLock<Arc<Reporter>> = OnceLock::new();

pub struct CallEngine(());

/// Вызывает статический метод моста; исключение Java превращается в ошибку Rust.
fn call<T>(action: impl FnOnce(&mut JNIEnv, &JClass) -> jni::errors::Result<T>) -> Result<T> {
    let java = JAVA.get().context("мост Android ещё не готов")?;
    // Звук идёт сто раз в секунду, поэтому поток не отсоединяется после каждого вызова.
    let mut env = java.vm.attach_current_thread_permanently()?;
    env.with_local_frame(32, |env| -> Result<T> {
        // SAFETY: в `bridge` лежит глобальная ссылка именно на класс.
        let class = unsafe { JClass::from_raw(java.bridge.as_obj().as_raw()) };
        action(env, &class).map_err(|error| describe_error(env, error))
    })
}

/// Текст исключения Java вместо «исключение было».
fn describe_error(env: &mut JNIEnv, error: jni::errors::Error) -> anyhow::Error {
    if !env.exception_check().unwrap_or(false) {
        return error.into();
    }
    let thrown = env.exception_occurred();
    let _ = env.exception_clear();
    let text = thrown.and_then(|thrown| {
        let text = env.call_method(&thrown, "toString", "()Ljava/lang/String;", &[])?.l()?;
        Ok(String::from(env.get_string(&JString::from(text))?))
    });
    anyhow!(text.unwrap_or_else(|_| error.to_string()))
}

async fn blocking<T: Send + 'static>(
    action: impl FnOnce(&mut JNIEnv, &JClass) -> jni::errors::Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(move || call(action)).await?
}

fn string(env: &mut JNIEnv, value: JObject) -> jni::errors::Result<String> {
    Ok(env.get_string(&JString::from(value))?.into())
}

impl CallEngine {
    pub fn new(handler: EventHandler) -> Result<Self> {
        REPORTER.set(Reporter::new(handler)).map_err(|_| anyhow!("движок звонков уже создан"))?;
        Ok(Self(()))
    }

    // ---------------------------------------------------------------- личные звонки

    pub async fn protocol() -> Result<PhoneProtocol> {
        let json = blocking(|env, bridge| {
            let value =
                env.call_static_method(bridge, "protocol", "()Ljava/lang/String;", &[])?.l()?;
            string(env, value)
        })
        .await?;
        Ok(serde_json::from_str(&json)?)
    }

    /// Готовит личный звонок. Звонящему возвращает отпечаток его половины ключа, а тому, кому
    /// звонят, — саму половину; `key_hash` — присланный звонящим отпечаток.
    pub async fn create_direct(
        &self,
        user: i64,
        numbers: KeyNumbers,
        key_hash: Option<&[u8]>,
    ) -> Result<Vec<u8>> {
        let key_hash = key_hash.map(<[u8]>::to_vec);
        blocking(move |env, bridge| {
            let p = env.byte_array_from_slice(&numbers.p)?;
            let random = env.byte_array_from_slice(&numbers.random)?;
            let hash = match key_hash {
                Some(hash) => JObject::from(env.byte_array_from_slice(&hash)?),
                None => JObject::null(),
            };
            let args = [
                user.into(),
                JValue::Int(numbers.g),
                (&p).into(),
                (&random).into(),
                (&hash).into(),
            ];
            let answer = env.call_static_method(bridge, "createDirect", "(JI[B[B[B)[B", &args)?;
            env.convert_byte_array(JByteArray::from(answer.l()?))
        })
        .await
    }

    /// Складывает ключ из половин. Возвращает свою половину и отпечаток готового ключа; если
    /// чужая половина или отпечаток не те, что обещаны, — ошибка.
    pub async fn exchange(
        &self,
        user: i64,
        key: &[u8],
        fingerprint: i64,
    ) -> Result<(Vec<u8>, i64)> {
        let key = key.to_vec();
        let answer = blocking(move |env, bridge| {
            let key = env.byte_array_from_slice(&key)?;
            let args = [user.into(), (&key).into(), fingerprint.into()];
            let answer = env.call_static_method(bridge, "exchange", "(J[BJ)[B", &args)?;
            env.convert_byte_array(JByteArray::from(answer.l()?))
        })
        .await?;
        // Первые восемь байт — отпечаток, дальше половина ключа.
        let (fingerprint, key) = answer.split_first_chunk().context("короткий ответ")?;
        Ok((key.to_vec(), i64::from_be_bytes(*fingerprint)))
    }

    pub async fn connect_direct(&self, user: i64, route: &PhoneRoute) -> Result<()> {
        let route = serde_json::to_string(route)?;
        blocking(move |env, bridge| {
            let route = env.new_string(route)?;
            let args = [user.into(), (&route).into()];
            env.call_static_method(bridge, "connectDirect", "(JLjava/lang/String;)V", &args)?.v()
        })
        .await
    }

    pub async fn signal(&self, user: i64, data: &[u8]) -> Result<()> {
        let data = data.to_vec();
        blocking(move |env, bridge| {
            let data = env.byte_array_from_slice(&data)?;
            env.call_static_method(bridge, "signal", "(J[B)V", &[user.into(), (&data).into()])?.v()
        })
        .await
    }

    /// Четыре эмодзи, по которым собеседники сверяют ключ.
    pub async fn emojis(&self, user: i64) -> Result<String> {
        blocking(move |env, bridge| {
            let value = env
                .call_static_method(bridge, "emojis", "(J)Ljava/lang/String;", &[user.into()])?
                .l()?;
            string(env, value)
        })
        .await
    }

    // ---------------------------------------------------------------- голосовые каналы

    pub async fn create(&self, chat: i64) -> Result<String> {
        blocking(move |env, bridge| {
            let value = env
                .call_static_method(bridge, "create", "(J)Ljava/lang/String;", &[chat.into()])?
                .l()?;
            string(env, value)
        })
        .await
    }

    pub async fn connect(&self, chat: i64, params: &str, presentation: bool) -> Result<()> {
        let params = params.to_owned();
        let reporter = REPORTER.get().context("движок звонков ещё не создан")?;
        let id = reporter.expect(chat, presentation);
        blocking(move |env, bridge| {
            let params = env.new_string(params)?;
            env.call_static_method(
                bridge,
                "connect",
                "(JLjava/lang/String;Z)V",
                &[chat.into(), (&params).into(), presentation.into()],
            )?
            .v()
        })
        .await?;
        tokio::spawn(async move {
            tokio::time::sleep(SILENCE).await;
            reporter.settle(chat, presentation, id);
        });
        Ok(())
    }

    pub async fn init_presentation(&self, chat: i64) -> Result<String> {
        blocking(move |env, bridge| {
            let value = env
                .call_static_method(
                    bridge,
                    "initPresentation",
                    "(J)Ljava/lang/String;",
                    &[chat.into()],
                )?
                .l()?;
            string(env, value)
        })
        .await
    }

    pub async fn stop_presentation(&self, chat: i64) -> Result<()> {
        forget(chat, true);
        self.simple("stopPresentation", chat).await
    }

    pub async fn stop(&self, chat: i64) -> Result<()> {
        forget(chat, false);
        forget(chat, true);
        self.simple("stop", chat).await
    }

    async fn simple(&self, method: &'static str, chat: i64) -> Result<()> {
        blocking(move |env, bridge| {
            env.call_static_method(bridge, method, "(J)V", &[chat.into()])?.v()
        })
        .await
    }

    pub async fn set_muted(&self, chat: i64, muted: bool) -> Result<()> {
        blocking(move |env, bridge| {
            env.call_static_method(bridge, "setMuted", "(JZ)V", &[chat.into(), muted.into()])?.v()
        })
        .await
    }

    pub async fn mode(&self, chat: i64) -> Result<ConnectionMode> {
        let mode = blocking(move |env, bridge| {
            env.call_static_method(bridge, "mode", "(J)I", &[chat.into()])?.i()
        })
        .await?;
        Ok(match mode {
            0 => ConnectionMode::None,
            1 => ConnectionMode::Rtc,
            _ => ConnectionMode::Stream,
        })
    }

    pub async fn set_capture(&self, chat: i64, capture: &Capture) -> Result<()> {
        let video = |input: &Option<VideoInput>| {
            input.as_ref().map(|v| {
                serde_json::json!({
                    "device": v.device, "width": v.width, "height": v.height, "fps": v.fps,
                })
            })
        };
        let config = serde_json::json!({
            "voiceBitrate": VOICE_BITRATE,
            "systemBitrate": SYSTEM_BITRATE,
            "systemAudio": capture.system_audio,
            "camera": video(&capture.camera),
            "screen": video(&capture.screen),
        })
        .to_string();
        blocking(move |env, bridge| {
            let config = env.new_string(config)?;
            env.call_static_method(
                bridge,
                "setCapture",
                "(JLjava/lang/String;)V",
                &[chat.into(), (&config).into()],
            )?
            .v()
        })
        .await
    }

    pub async fn enable_playback(&self, chat: i64) -> Result<()> {
        self.simple("enablePlayback", chat).await
    }

    pub async fn add_video(
        &self,
        chat: i64,
        user: i64,
        endpoint: &str,
        groups: &[SourceGroup],
    ) -> Result<u32> {
        let endpoint = endpoint.to_owned();
        // SSRC хранится в Java как знаковый int.
        let groups = serde_json::Value::from_iter(groups.iter().map(|g| {
            let ssrcs: Vec<i32> = g.ssrcs.iter().map(|s| *s as i32).collect();
            serde_json::json!({ "semantics": g.semantics, "ssrcs": ssrcs })
        }))
        .to_string();
        let ssrc = blocking(move |env, bridge| {
            let endpoint = env.new_string(endpoint)?;
            let groups = env.new_string(groups)?;
            env.call_static_method(
                bridge,
                "addVideo",
                "(JJLjava/lang/String;Ljava/lang/String;)I",
                &[chat.into(), user.into(), (&endpoint).into(), (&groups).into()],
            )?
            .i()
        })
        .await?;
        Ok(ssrc as u32)
    }

    pub async fn remove_video(&self, chat: i64, endpoint: &str) -> Result<()> {
        let endpoint = endpoint.to_owned();
        blocking(move |env, bridge| {
            let endpoint = env.new_string(endpoint)?;
            env.call_static_method(
                bridge,
                "removeVideo",
                "(JLjava/lang/String;)V",
                &[chat.into(), (&endpoint).into()],
            )?
            .v()
        })
        .await
    }

    pub async fn send_audio(&self, chat: i64, track: AudioTrack, samples: &[i16]) -> Result<()> {
        let data = pcm_to_bytes(samples);
        blocking(move |env, bridge| {
            let data = env.byte_array_from_slice(&data)?;
            env.call_static_method(
                bridge,
                "sendAudio",
                "(JZ[B)V",
                &[chat.into(), (track == AudioTrack::System).into(), (&data).into()],
            )?
            .v()
        })
        .await
    }

    pub async fn send_broadcast_time(&self, chat: i64, time: i64) -> Result<()> {
        blocking(move |env, bridge| {
            env.call_static_method(bridge, "sendTime", "(JJ)V", &[chat.into(), time.into()])?.v()
        })
        .await
    }

    pub async fn send_broadcast_part(
        &self,
        chat: i64,
        request: &PartRequest,
        status: PartStatus,
        data: Option<&[u8]>,
    ) -> Result<()> {
        let status = match status {
            PartStatus::NotReady => 0,
            PartStatus::ResyncNeeded => 1,
            PartStatus::Success => 2,
        };
        let data = data.map(<[u8]>::to_vec);
        let PartRequest { segment_id, part_id, quality_update, .. } = *request;
        blocking(move |env, bridge| {
            let data = match data {
                Some(data) => JObject::from(env.byte_array_from_slice(&data)?),
                None => JObject::null(),
            };
            env.call_static_method(
                bridge,
                "sendPart",
                "(JJIIZ[B)V",
                &[
                    chat.into(),
                    segment_id.into(),
                    part_id.into(),
                    JValue::Int(status),
                    quality_update.into(),
                    (&data).into(),
                ],
            )?
            .v()
        })
        .await
    }

    pub async fn video_sources() -> Result<VideoSources> {
        let json = blocking(|env, bridge| {
            let value =
                env.call_static_method(bridge, "videoSources", "()Ljava/lang/String;", &[])?.l()?;
            string(env, value)
        })
        .await?;
        Ok(serde_json::from_str(&json)?)
    }
}

/// Действия, которые есть только у Android: сервис звонка, маршрут звука, показ поверх окон.
pub mod platform {
    use super::*;

    pub fn describe(env: &mut JNIEnv, error: jni::errors::Error) -> anyhow::Error {
        describe_error(env, error)
    }

    /// Разговор для сервиса и уведомления (JSON); `None` — разговор окончен.
    pub async fn set_call_state(state: Option<String>) -> Result<()> {
        nullable("setCallState", state).await
    }

    async fn nullable(method: &'static str, text: Option<String>) -> Result<()> {
        blocking(move |env, bridge| {
            let text = match text {
                Some(text) => JObject::from(env.new_string(text)?),
                None => JObject::null(),
            };
            env.call_static_method(bridge, method, "(Ljava/lang/String;)V", &[(&text).into()])?.v()
        })
        .await
    }

    /// Запрашивает разрешение и ждёт ответа пользователя.
    /// `kind`: `microphone`, `camera`, `screen` или `overlay`.
    pub async fn request_permission(kind: &'static str) -> Result<bool> {
        blocking(move |env, bridge| {
            let kind = env.new_string(kind)?;
            env.call_static_method(
                bridge,
                "requestPermission",
                "(Ljava/lang/String;)Z",
                &[(&kind).into()],
            )?
            .z()
        })
        .await
    }

    /// Окошко поверх других приложений (JSON); `None` убирает его.
    pub async fn set_overlay(content: Option<String>) -> Result<()> {
        nullable("setOverlay", content).await
    }

    /// Платный ли сейчас интернет.
    pub async fn is_metered() -> Result<bool> {
        blocking(|env, bridge| env.call_static_method(bridge, "isMetered", "()Z", &[])?.z()).await
    }

    /// Небольшой текст по HTTPS.
    pub async fn fetch_text(url: String) -> Result<String> {
        convert("fetchText", url).await
    }

    /// Скачивает APK и возвращает путь к нему.
    pub async fn download_update(url: String) -> Result<String> {
        convert("downloadUpdate", url).await
    }

    /// Передаёт APK системе; дальше решает пользователь.
    pub async fn install_update(path: String) -> Result<()> {
        nullable("installUpdate", Some(path)).await
    }

    async fn convert(method: &'static str, text: String) -> Result<String> {
        blocking(move |env, bridge| {
            let text = env.new_string(text)?;
            let answer = env
                .call_static_method(
                    bridge,
                    method,
                    "(Ljava/lang/String;)Ljava/lang/String;",
                    &[(&text).into()],
                )?
                .l()?;
            string(env, answer)
        })
        .await
    }

    /// Переносит файл в «Загрузки» и возвращает его путь для показа.
    pub async fn save_download(path: String, name: String) -> Result<String> {
        blocking(move |env, bridge| {
            let (path, name) = (env.new_string(path)?, env.new_string(name)?);
            let saved = env
                .call_static_method(
                    bridge,
                    "saveDownload",
                    "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                    &[(&path).into(), (&name).into()],
                )?
                .l()?;
            string(env, saved)
        })
        .await
    }
}

fn forget(chat: i64, presentation: bool) {
    if let Some(reporter) = REPORTER.get() {
        reporter.forget(chat, presentation);
    }
}

fn emit(event: EngineEvent) {
    if let Some(reporter) = REPORTER.get() {
        reporter.emit(event);
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_CallBridge_nativeInit(env: JNIEnv, bridge: JClass) {
    let java =
        env.get_java_vm().and_then(|vm| Ok(Java { vm, bridge: env.new_global_ref(bridge)? }));
    match java {
        // Повторная инициализация (Activity пересоздана) ничего не меняет.
        Ok(java) => drop(JAVA.set(java)),
        Err(error) => tracing::error!("мост Android: {error}"),
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_CallBridge_nativeConnection(
    _env: JNIEnv,
    _bridge: JClass,
    chat: jlong,
    presentation: jboolean,
    state: jint,
) {
    let state = match state {
        0 => ConnectionState::Connecting,
        1 => ConnectionState::Connected,
        2 => ConnectionState::Failed,
        _ => ConnectionState::Closed,
    };
    emit(EngineEvent::Connection { chat, presentation: presentation != 0, state });
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_CallBridge_nativeAudio(
    mut env: JNIEnv,
    _bridge: JClass,
    ssrcs: JLongArray,
    frames: JObjectArray,
) {
    let read = |env: &mut JNIEnv| -> jni::errors::Result<Vec<(u32, Vec<i16>)>> {
        let mut ids = vec![0; env.get_array_length(&ssrcs)? as usize];
        env.get_long_array_region(&ssrcs, 0, &mut ids)?;
        ids.iter()
            .enumerate()
            .map(|(i, ssrc)| {
                let data = JByteArray::from(env.get_object_array_element(&frames, i as i32)?);
                let bytes = env.convert_byte_array(&data)?;
                env.delete_local_ref(data)?;
                Ok((*ssrc as u32, bytes_to_pcm(&bytes)))
            })
            .collect()
    };
    match read(&mut env) {
        Ok(audio) => emit(EngineEvent::Audio(audio)),
        Err(error) => tracing::warn!("звук из Java: {error}"),
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_CallBridge_nativeVideo(
    env: JNIEnv,
    _bridge: JClass,
    source: jint,
    ssrc: jlong,
    width: jint,
    height: jint,
    rotation: jint,
    data: JByteArray,
) {
    let source = match source {
        0 => FrameSource::Remote(ssrc as u32),
        1 => FrameSource::OwnCamera,
        _ => FrameSource::OwnScreen,
    };
    match env.convert_byte_array(&data) {
        Ok(data) => emit(EngineEvent::Video(VideoFrame {
            source,
            width: width as u32,
            height: height as u32,
            rotation: rotation as u32,
            data,
        })),
        Err(error) => tracing::warn!("видео из Java: {error}"),
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_CallBridge_nativeBroadcastTime(
    _env: JNIEnv,
    _bridge: JClass,
    chat: jlong,
) {
    emit(EngineEvent::BroadcastTime { chat });
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_CallBridge_nativeBroadcastPart(
    _env: JNIEnv,
    _bridge: JClass,
    chat: jlong,
    segment_id: jlong,
    part_id: jint,
    limit: jint,
    timestamp: jlong,
    quality_update: jboolean,
    channel_id: jint,
    quality: jint,
) {
    emit(EngineEvent::BroadcastPart {
        chat,
        request: PartRequest {
            segment_id,
            part_id,
            limit,
            timestamp,
            quality_update: quality_update != 0,
            channel_id,
            quality,
        },
    });
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_CallBridge_nativeUnknownSpeaker(
    _env: JNIEnv,
    _bridge: JClass,
    chat: jlong,
) {
    emit(EngineEvent::UnknownSpeaker { chat });
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_CallBridge_nativeCaptureEnded(
    _env: JNIEnv,
    _bridge: JClass,
    chat: jlong,
    screen: jboolean,
) {
    emit(EngineEvent::CaptureEnded { chat, screen: screen != 0 });
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_CallBridge_nativeControl(
    _env: JNIEnv,
    _bridge: JClass,
    action: jint,
) {
    emit(EngineEvent::Control(match action {
        0 => CallControl::ToggleMute,
        2 => CallControl::Answer,
        3 => CallControl::Decline,
        _ => CallControl::Leave,
    }));
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_CallBridge_nativeSignal(
    env: JNIEnv,
    _bridge: JClass,
    chat: jlong,
    data: JByteArray,
) {
    match env.convert_byte_array(&data) {
        Ok(data) => emit(EngineEvent::Signal { chat, data }),
        Err(error) => tracing::warn!("данные звонка из Java: {error}"),
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_CallBridge_nativePeerMedia(
    _env: JNIEnv,
    _bridge: JClass,
    chat: jlong,
    media: jint,
    active: jboolean,
) {
    let media = match media {
        0 => PeerMedia::Microphone,
        1 => PeerMedia::Camera,
        _ => PeerMedia::Screen,
    };
    emit(EngineEvent::PeerMedia { chat, media, active: active != 0 });
}
