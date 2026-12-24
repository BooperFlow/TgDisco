//! Проигрыватель Android. Играет `PlayerBridge.kt`, а здесь — связь с интерфейсом и файлы.

use std::collections::HashSet;
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use anyhow::{Context, Result};
use jni::JNIEnv;
use jni::objects::{JByteArray, JClass, JString, JValue};
use jni::sys::{jint, jlong};
use parking_lot::Mutex;
use serde_json::json;
use tgd_shared::{AppEvent, PlayerState, Track};

use crate::commands::{Answer, Shared, text};
use crate::core::Core;
use crate::java::Bridge;

/// Дольше этого кусок файла не ждём: проигрыватель сам решит, пробовать ли ещё раз.
const PATIENCE: Duration = Duration::from_secs(30);

static JAVA: Bridge = Bridge::new("проигрыватель");
static CORE: OnceLock<Weak<Core>> = OnceLock::new();
static STATE: Mutex<Option<PlayerState>> = Mutex::new(None);
static UNHEARD: Mutex<Option<HashSet<String>>> = Mutex::new(None);

pub fn start(core: &Arc<Core>) {
    let _ = CORE.set(Arc::downgrade(core));
}

fn core() -> Result<Arc<Core>> {
    CORE.get().and_then(Weak::upgrade).context("приложение ещё запускается")
}

/// `false` — играть перестаём, а не ставим на паузу.
async fn control(action: String, value: f64) -> Result<()> {
    JAVA.call(move |env, class| {
        let action = env.new_string(action)?;
        let args = [JValue::from(&action), JValue::Double(value)];
        env.call_static_method(class, "control", "(Ljava/lang/String;D)V", &args)?.v()
    })
    .await
}

/// Чужая музыка не должна играть после выхода из аккаунта.
pub async fn stop() {
    if STATE.lock().is_some()
        && let Err(error) = control("stop".into(), 0.0).await
    {
        tracing::warn!("{error:#}");
    }
}

async fn send(method: &'static str, value: serde_json::Value) -> Result<()> {
    let value = value.to_string();
    JAVA.call(move |env, class| {
        let value = env.new_string(value)?;
        env.call_static_method(class, method, "(Ljava/lang/String;)V", &[JValue::from(&value)])?.v()
    })
    .await
}

#[tauri::command]
pub async fn player_play(tracks: Vec<Track>, speed: f64) -> Answer<()> {
    let unheard = tracks.iter().filter(|track| track.unheard).map(|track| track.key.clone());
    *UNHEARD.lock() = Some(unheard.collect());
    send("play", json!({ "tracks": tracks, "speed": speed })).await.map_err(text)
}

#[tauri::command]
pub async fn player_control(action: String, value: Option<f64>) -> Answer<()> {
    control(action, value.unwrap_or(0.0)).await.map_err(text)
}

/// Что играет сейчас: окно могли открыть заново посреди песни.
#[tauri::command]
pub fn player_state() -> Option<PlayerState> {
    STATE.lock().clone()
}

/// Видео в отдельном окне на весь экран.
#[tauri::command]
pub async fn player_video(
    core: Shared<'_>,
    key: String,
    title: String,
    name: String,
) -> Answer<()> {
    // Без связи лучше сказать об этом сразу, чем открыть чёрное окно.
    core.telegram().map_err(text)?;
    send("video", json!({ "key": key, "title": title, "name": name })).await.map_err(text)
}

fn changed(state: Option<PlayerState>) {
    let Ok(core) = core() else { return };
    if let Some(state) = &state
        && state.playing
        && UNHEARD.lock().as_mut().is_some_and(|keys| keys.remove(&state.key))
    {
        let (core, key) = (core.clone(), state.key.clone());
        tauri::async_runtime::spawn(async move {
            let Ok(telegram) = core.telegram() else { return };
            if let Err(error) = telegram.mark_media_heard(&key).await {
                tracing::warn!("отметка о прослушивании: {error:#}");
            }
        });
    }
    STATE.lock().clone_from(&state);
    core.emit(AppEvent::Player(state));
}

/// Ждёт Telegram в потоке проигрывателя.
fn wait<T>(work: impl Future<Output = Result<T>>) -> Result<T> {
    tauri::async_runtime::block_on(async {
        tokio::time::timeout(PATIENCE, work).await.context("Telegram не ответил вовремя")?
    })
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_PlayerBridge_nativeInit(env: JNIEnv, class: JClass) {
    JAVA.init(&env, class);
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_PlayerBridge_nativeState(
    mut env: JNIEnv,
    _class: JClass,
    state: JString,
) {
    if state.is_null() {
        return changed(None);
    }
    let Ok(state) = env.get_string(&state).map(String::from) else { return };
    match serde_json::from_str(&state) {
        Ok(state) => changed(Some(state)),
        Err(error) => tracing::error!("состояние проигрывателя: {error}"),
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_PlayerBridge_nativeFailed(
    mut env: JNIEnv,
    _class: JClass,
    reason: JString,
) {
    let reason = env.get_string(&reason).map(String::from).unwrap_or_default();
    tracing::warn!("проигрыватель: {reason}");
    if let Ok(core) = core() {
        let text = "Не получилось воспроизвести этот звук".into();
        core.emit(AppEvent::Notice { error: true, text });
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_PlayerBridge_nativeSize(
    mut env: JNIEnv,
    _class: JClass,
    key: JString,
) -> jlong {
    let Ok(key) = env.get_string(&key).map(String::from) else { return -1 };
    match wait(async { core()?.telegram()?.media_size(&key).await }) {
        Ok(size) => size as jlong,
        Err(error) => {
            tracing::warn!("проигрыватель: {error:#}");
            -1
        }
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_PlayerBridge_nativePart<'a>(
    mut env: JNIEnv<'a>,
    _class: JClass<'a>,
    key: JString<'a>,
    index: jint,
) -> JByteArray<'a> {
    let null = JByteArray::default();
    let Ok(key) = env.get_string(&key).map(String::from) else { return null };
    match wait(async { core()?.telegram()?.media_part(&key, index).await }) {
        Ok(data) => env.byte_array_from_slice(&data).unwrap_or(null),
        Err(error) => {
            tracing::warn!("проигрыватель: {error:#}");
            null
        }
    }
}

/// Кнопка «Сохранить» в окне видео.
#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_PlayerBridge_nativeSave(
    mut env: JNIEnv,
    _class: JClass,
    key: JString,
    name: JString,
) -> u8 {
    let mut read = |text: JString| env.get_string(&text).map(String::from);
    let (Ok(key), Ok(name)) = (read(key), read(name)) else { return 0 };
    // Большое видео скачивается долго, поэтому здесь без ограничения времени.
    let saved: Result<String> = tauri::async_runtime::block_on(async {
        let core = core()?;
        crate::commands::save(&core, &key, &name).await
    });
    match saved {
        Ok(_) => 1,
        Err(error) => {
            tracing::warn!("сохранение видео: {error:#}");
            0
        }
    }
}
