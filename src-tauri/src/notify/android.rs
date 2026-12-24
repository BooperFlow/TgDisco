//! Уведомления Android. Рисует их `Notifier.kt`, а связь в фоне держит `LinkService.kt`.

use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use jni::objects::{GlobalRef, JClass, JString, JValue};
use jni::sys::{jboolean, jint, jlong};
use jni::{JNIEnv, JavaVM};
use tgd_shared::{AppEvent, AuthState};

use super::{Card, Place};
use crate::core::Core;

/// Система даёт обработчику кнопки около десяти секунд.
const REPLY_WAIT: Duration = Duration::from_secs(9);

static JAVA: OnceLock<(JavaVM, GlobalRef)> = OnceLock::new();
static CORE: OnceLock<Weak<Core>> = OnceLock::new();

pub fn start(core: &Arc<Core>) {
    let _ = CORE.set(Arc::downgrade(core));
}

fn core() -> Option<Arc<Core>> {
    CORE.get()?.upgrade()
}

async fn call<T: Send + 'static>(
    action: impl FnOnce(&mut JNIEnv, &JClass) -> jni::errors::Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(move || {
        let (vm, class) = JAVA.get().context("уведомления Android ещё не готовы")?;
        let mut env = vm.attach_current_thread()?;
        env.with_local_frame(16, |env| -> Result<T> {
            // SAFETY: в `JAVA` лежит глобальная ссылка именно на класс.
            let class = unsafe { JClass::from_raw(class.as_obj().as_raw()) };
            action(env, &class).map_err(|error| tgd_calls::platform::describe(env, error))
        })
    })
    .await?
}

pub async fn show(card: &Card, alert: bool) -> Result<()> {
    let card = serde_json::to_string(card)?;
    call(move |env, class| {
        let card = env.new_string(card)?;
        let args = [JValue::from(&card), alert.into()];
        env.call_static_method(class, "show", "(Ljava/lang/String;Z)V", &args)?.v()
    })
    .await
}

pub async fn hide((chat, topic): Place) -> Result<()> {
    call(move |env, class| {
        let args = [JValue::Long(chat), JValue::Int(topic.unwrap_or(0))];
        env.call_static_method(class, "hide", "(JI)V", &args)?.v()
    })
    .await
}

pub async fn stay_connected(stay: bool, notify: bool) {
    let answer = call(move |env, class| {
        env.call_static_method(class, "stayConnected", "(ZZ)V", &[stay.into(), notify.into()])?.v()
    })
    .await;
    if let Err(error) = answer {
        tracing::warn!("связь в фоне: {error:#}");
    }
}

pub async fn background_allowed() -> Result<bool> {
    call(|env, class| env.call_static_method(class, "backgroundAllowed", "()Z", &[])?.z()).await
}

/// Открывает системный вопрос и ждёт ответа.
pub async fn allow_background() -> Result<bool> {
    call(|env, class| env.call_static_method(class, "allowBackground", "()Z", &[])?.z()).await
}

/// Ответ прямо из уведомления.
async fn reply(core: &Arc<Core>, chat: Place, last: i32, text: &str) -> Result<()> {
    // Нажатие могло само разбудить приложение: тогда связь ещё только поднимается.
    let telegram = loop {
        match (core.auth(), core.telegram()) {
            (AuthState::Ready { .. }, Ok(telegram)) => break telegram,
            (AuthState::Ready { .. } | AuthState::Connecting, _) => {}
            _ => bail!("вход не выполнен"),
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let sent = telegram.send_text(chat.0, chat.1, None, text).await?;
    core.emit(AppEvent::NewMessage(sent));
    super::mark_read(core, chat, last).await;
    Ok(())
}

fn place(chat: jlong, topic: jint) -> Place {
    (chat, (topic != 0).then_some(topic))
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_Notifier_nativeInit(env: JNIEnv, class: JClass) {
    match env.get_java_vm().and_then(|vm| Ok((vm, env.new_global_ref(class)?))) {
        Ok(java) => drop(JAVA.set(java)),
        Err(error) => tracing::error!("уведомления Android: {error}"),
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_Notifier_nativeBoot(
    mut env: JNIEnv,
    _class: JClass,
    data: JString,
    cache: JString,
) {
    let mut path = |text: JString| env.get_string(&text).map(|text| String::from(text).into());
    let booted = match (path(data), path(cache)) {
        (Ok(data), Ok(cache)) => crate::boot(data, cache).map(drop),
        (Err(error), _) | (_, Err(error)) => Err(error.into()),
    };
    if let Err(error) = booted {
        tracing::error!("запуск без окна: {error:#}");
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_Notifier_nativeVisible(
    _env: JNIEnv,
    _class: JClass,
    visible: jboolean,
) {
    if let Some(core) = core() {
        core.notifier.set_visible(visible != 0);
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_Notifier_nativeOpen(
    _env: JNIEnv,
    _class: JClass,
    chat: jlong,
    topic: jint,
) {
    if let Some(core) = core() {
        super::open(&core, place(chat, topic));
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_Notifier_nativeDismissed(
    _env: JNIEnv,
    _class: JClass,
    chat: jlong,
    topic: jint,
) {
    if let Some(core) = core() {
        core.notifier.dismissed(place(chat, topic));
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_Notifier_nativeRead(
    _env: JNIEnv,
    _class: JClass,
    chat: jlong,
    topic: jint,
    last: jint,
) {
    let Some(core) = core() else { return };
    tauri::async_runtime::block_on(async {
        let reading = super::mark_read(&core, place(chat, topic), last);
        let _ = tokio::time::timeout(REPLY_WAIT, reading).await;
    });
}

#[unsafe(no_mangle)]
extern "system" fn Java_app_tgdisco_Notifier_nativeReply(
    mut env: JNIEnv,
    _class: JClass,
    chat: jlong,
    topic: jint,
    last: jint,
    text: JString,
) -> jboolean {
    let Some(core) = core() else { return 0 };
    let Ok(text) = env.get_string(&text).map(String::from) else { return 0 };
    let sending = async {
        let sending = reply(&core, place(chat, topic), last, &text);
        tokio::time::timeout(REPLY_WAIT, sending).await.context("Telegram не ответил вовремя")?
    };
    match tauri::async_runtime::block_on(sending) {
        Ok(()) => 1,
        Err(error) => {
            tracing::warn!("ответ из уведомления: {error:#}");
            0
        }
    }
}
