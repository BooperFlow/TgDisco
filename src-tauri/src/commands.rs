//! Команды, доступные интерфейсу. Ошибки уходят готовым для показа текстом.

use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;
use tauri::ipc::{InvokeBody, Request, Response};
use tauri::{Manager, State};
use tgd_shared::{
    AppEvent, AudioDevices, AuthState, CacheUsage, IncomingCall, Message, Overview, PlatformInfo,
    PluginGrant, PluginInfo, PluginManifest, Preset, Seen, ServerChannels, Settings, StreamQuality,
    UpdateState, User, VideoSources, VoiceState,
};
use tgd_telegram::{ApiCredentials, QrStep, explain};

use crate::core::Core;

pub(crate) type Shared<'a> = State<'a, Arc<Core>>;
pub(crate) type Answer<T> = Result<T, String>;

pub(crate) fn text(error: anyhow::Error) -> String {
    tracing::warn!("{error:#}");
    explain(&error)
}

/// Тяжёлая синхронная работа не должна занимать потоки рантайма.
pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> Answer<T> {
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())?.map_err(text)
}

pub(crate) fn body(request: &Request<'_>) -> Answer<Vec<u8>> {
    match request.body() {
        InvokeBody::Raw(data) => Ok(data.clone()),
        // Android передаёт двоичные данные массивом чисел.
        InvokeBody::Json(value) => {
            serde_json::from_value(value.clone()).map_err(|_| "Файл не передан".into())
        }
    }
}

pub(crate) fn header(request: &Request<'_>, name: &str) -> Option<String> {
    let value = request.headers().get(name)?.to_str().ok()?;
    Some(percent_encoding::percent_decode_str(value).decode_utf8_lossy().into_owned())
}

// -------------------------------------------------------------------- вход

#[tauri::command]
pub fn platform(core: Shared<'_>) -> PlatformInfo {
    core.platform()
}

#[tauri::command]
pub fn auth_state(core: Shared<'_>) -> AuthState {
    core.auth()
}

#[tauri::command]
pub async fn retry_connect(core: Shared<'_>) -> Answer<()> {
    core.connect().await;
    Ok(())
}

#[tauri::command]
pub async fn save_api(core: Shared<'_>, id: String, hash: String) -> Answer<()> {
    let api = ApiCredentials::parse(&id, &hash).map_err(text)?;
    core.store.save_api(&api).map_err(text)?;
    core.connect().await;
    Ok(())
}

#[tauri::command]
pub async fn reset_api(core: Shared<'_>) -> Answer<()> {
    core.reset_api().await;
    Ok(())
}

#[tauri::command]
pub async fn request_code(core: Shared<'_>, phone: String) -> Answer<()> {
    let state = core.telegram().map_err(text)?.request_code(&phone).await.map_err(text)?;
    core.set_auth(state);
    Ok(())
}

#[tauri::command]
pub async fn submit_code(core: Shared<'_>, code: String) -> Answer<()> {
    let state = core.telegram().map_err(text)?.submit_code(&code).await.map_err(text)?;
    core.set_auth(state);
    Ok(())
}

#[tauri::command]
pub async fn submit_password(core: Shared<'_>, password: String) -> Answer<()> {
    let state = core.telegram().map_err(text)?.submit_password(&password).await.map_err(text)?;
    core.set_auth(state);
    Ok(())
}

#[tauri::command]
pub async fn restart_login(core: Shared<'_>) -> Answer<()> {
    let state = core.telegram().map_err(text)?.restart_login().await;
    core.set_auth(state);
    Ok(())
}

/// QR-код в виде SVG; `None` — вход уже подтверждён.
#[tauri::command]
pub async fn qr_login(core: Shared<'_>) -> Answer<Option<String>> {
    match core.telegram().map_err(text)?.qr_login().await.map_err(text)? {
        QrStep::Show(link) => {
            let code = qrcode::QrCode::new(link).map_err(|e| e.to_string())?;
            Ok(Some(code.render::<qrcode::render::svg::Color>().min_dimensions(220, 220).build()))
        }
        QrStep::Done(state) => {
            core.set_auth(state);
            Ok(None)
        }
    }
}

#[tauri::command]
pub async fn log_out(core: Shared<'_>) -> Answer<()> {
    #[cfg(target_os = "android")]
    crate::player::stop().await;
    core.log_out().await.map_err(text)
}

// -------------------------------------------------------------------- серверы и чаты

/// Список с прошлого раза: его видно сразу, пока свежий идёт из Telegram.
#[tauri::command]
pub async fn known_overview(core: Shared<'_>) -> Answer<Option<Overview>> {
    Ok(core.known_chats())
}

#[tauri::command]
pub async fn linked(core: Shared<'_>) -> Answer<bool> {
    Ok(core.linked())
}

#[tauri::command]
pub async fn overview(core: Shared<'_>) -> Answer<Overview> {
    let telegram = core.telegram().map_err(text)?;
    let overview = telegram.overview().await.map_err(text)?;
    core.remember_chats(&overview);
    tauri::async_runtime::spawn(async move { telegram.hide_rooms().await });
    Ok(overview)
}

#[tauri::command]
pub async fn channels(core: Shared<'_>, server_id: i64) -> Answer<ServerChannels> {
    let telegram = core.telegram().map_err(text)?;
    let channels = telegram.channels(server_id).await.map_err(text)?;
    // Среди каналов могли найтись новые группы-комнаты.
    tauri::async_runtime::spawn(async move { telegram.hide_rooms().await });
    Ok(channels)
}

#[derive(Serialize)]
pub struct Presence {
    room_id: i64,
    active: bool,
    users: Vec<User>,
    /// Имя, которое дали самому видеочату.
    title: Option<String>,
}

#[tauri::command]
pub async fn voice_presence(core: Shared<'_>, rooms: Vec<i64>) -> Answer<Vec<Presence>> {
    let telegram = core.telegram().map_err(text)?;
    let mut presence = Vec::with_capacity(rooms.len());
    for room_id in rooms {
        match telegram.voice_presence(room_id).await {
            Ok(users) => presence.push(Presence {
                room_id,
                active: users.is_some(),
                users: users.unwrap_or_default(),
                title: telegram.call_title(room_id).await.unwrap_or_default(),
            }),
            Err(error) => tracing::debug!("кто в канале {room_id}: {error:#}"),
        }
    }
    Ok(presence)
}

#[tauri::command]
pub async fn history(
    core: Shared<'_>,
    chat_id: i64,
    topic_id: Option<i32>,
    before: Option<i32>,
) -> Answer<Vec<Message>> {
    core.telegram().map_err(text)?.history(chat_id, topic_id, before).await.map_err(text)
}

#[tauri::command]
pub async fn send_text(
    core: Shared<'_>,
    chat_id: i64,
    topic_id: Option<i32>,
    reply_to: Option<i32>,
    content: String,
) -> Answer<Message> {
    let telegram = core.telegram().map_err(text)?;
    telegram.send_text(chat_id, topic_id, reply_to, &content).await.map_err(text)
}

/// Файл — в теле запроса, остальное — в заголовках: base64 удвоил бы расход памяти.
#[tauri::command]
pub async fn send_file(core: Shared<'_>, request: Request<'_>) -> Answer<Message> {
    let chat = header(&request, "x-chat").and_then(|v| v.parse().ok()).ok_or("Не указан чат")?;
    let topic = header(&request, "x-topic").and_then(|v| v.parse().ok());
    let reply = header(&request, "x-reply").and_then(|v| v.parse().ok());
    let name = header(&request, "x-name").unwrap_or_else(|| "file".into());
    let caption = header(&request, "x-caption").unwrap_or_default();
    let plain = header(&request, "x-plain").is_some_and(|value| value == "true");
    let data = body(&request)?;
    let telegram = core.telegram().map_err(text)?;
    telegram.send_file(chat, topic, reply, &name, data, &caption, plain).await.map_err(text)
}

#[tauri::command]
pub async fn edit_message(core: Shared<'_>, chat_id: i64, id: i32, content: String) -> Answer<()> {
    core.telegram().map_err(text)?.edit(chat_id, id, &content).await.map_err(text)
}

#[tauri::command]
pub async fn delete_message(core: Shared<'_>, chat_id: i64, id: i32) -> Answer<()> {
    core.telegram().map_err(text)?.delete(chat_id, id).await.map_err(text)
}

#[tauri::command]
pub async fn react(core: Shared<'_>, chat_id: i64, id: i32, emoji: Option<String>) -> Answer<()> {
    core.telegram().map_err(text)?.react(chat_id, id, emoji.as_deref()).await.map_err(text)
}

#[tauri::command]
pub async fn mark_read(
    core: Shared<'_>,
    chat_id: i64,
    topic_id: Option<i32>,
    up_to: i32,
) -> Answer<()> {
    core.notifier.read((chat_id, topic_id), up_to);
    core.telegram().map_err(text)?.mark_read(chat_id, topic_id, up_to).await.map_err(text)
}

/// Какой чат сейчас открыт: о нём, пока окно на виду, уведомлять незачем.
#[tauri::command]
pub fn viewing(core: Shared<'_>, chat_id: Option<i64>, topic_id: Option<i32>) {
    core.notifier.set_viewing(chat_id.map(|chat| (chat, topic_id)));
}

/// Чат, который попросили открыть уведомлением, пока интерфейс ещё не загрузился.
#[tauri::command]
pub fn requested_chat(core: Shared<'_>) -> Option<(i64, Option<i32>)> {
    core.notifier.take_requested()
}

/// `seconds`: 0 — вернуть уведомления, без значения — заглушить насовсем.
#[tauri::command]
pub async fn mute_chat(
    core: Shared<'_>,
    chat_id: i64,
    topic_id: Option<i32>,
    seconds: Option<i32>,
) -> Answer<bool> {
    core.telegram().map_err(text)?.mute(chat_id, topic_id, seconds).await.map_err(text)
}

/// Не усыпит ли телефон связь, пока приложение закрыто.
#[tauri::command]
pub async fn background_allowed() -> Answer<bool> {
    crate::notify::background_allowed().await.map_err(text)
}

#[tauri::command]
pub async fn allow_background() -> Answer<bool> {
    crate::notify::allow_background().await.map_err(text)
}

#[tauri::command]
pub async fn typing(core: Shared<'_>, chat_id: i64, topic_id: Option<i32>) -> Answer<()> {
    core.telegram().map_err(text)?.typing(chat_id, topic_id).await.map_err(text)
}

#[tauri::command]
pub async fn members(core: Shared<'_>, server_id: i64) -> Answer<Vec<User>> {
    core.telegram().map_err(text)?.members(server_id).await.map_err(text)
}

#[tauri::command]
pub async fn create_server(core: Shared<'_>, title: String) -> Answer<i64> {
    core.telegram().map_err(text)?.create_server(&title).await.map_err(text)
}

#[tauri::command]
pub async fn create_channel(
    core: Shared<'_>,
    server_id: i64,
    name: String,
    voice: bool,
) -> Answer<i32> {
    let telegram = core.telegram().map_err(text)?;
    let created = if voice {
        telegram.create_voice_channel(server_id, &name).await
    } else {
        telegram.create_text_channel(server_id, &name).await
    };
    created.map_err(text)
}

#[tauri::command]
pub async fn rename_channel(
    core: Shared<'_>,
    server_id: i64,
    topic_id: Option<i32>,
    voice: bool,
    name: String,
) -> Answer<()> {
    let telegram = core.telegram().map_err(text)?;
    telegram.rename_channel(server_id, topic_id, voice, &name).await.map_err(text)
}

/// Когда человек был в сети; ответ получает и весь остальной интерфейс.
#[tauri::command]
pub async fn refresh_seen(core: Shared<'_>, user_id: i64) -> Answer<Seen> {
    core.telegram().map_err(text)?.refresh_seen(user_id).await.map_err(text)
}

#[tauri::command]
pub async fn invite_link(core: Shared<'_>, chat_id: i64) -> Answer<String> {
    core.telegram().map_err(text)?.invite_link(chat_id).await.map_err(text)
}

#[tauri::command]
pub async fn join_server(core: Shared<'_>, link: String) -> Answer<i64> {
    core.telegram().map_err(text)?.join_server(&link).await.map_err(text)
}

#[tauri::command]
pub async fn leave_server(core: Shared<'_>, server_id: i64) -> Answer<()> {
    core.telegram().map_err(text)?.leave_server(server_id).await.map_err(text)
}

#[tauri::command]
pub async fn media(core: Shared<'_>, key: String) -> Answer<Response> {
    let data = core.telegram().map_err(text)?.media(&key).await.map_err(text)?;
    Ok(Response::new(data))
}

/// Сохраняет вложение в «Загрузки» и возвращает путь.
pub(crate) async fn save(core: &Core, key: &str, name: &str) -> anyhow::Result<String> {
    let telegram = core.telegram()?;
    #[cfg(not(target_os = "android"))]
    {
        let folder = match core.store.settings().storage.downloads {
            Some(folder) => folder.into(),
            None => core.app()?.path().download_dir()?,
        };
        Ok(telegram.save_media(key, name, folder).await?.display().to_string())
    }
    // В общие «Загрузки» Android пускает только через свой каталог файлов.
    #[cfg(target_os = "android")]
    {
        let folder = core.app()?.path().app_cache_dir()?.join("save");
        let path = telegram.save_media(key, name, folder).await?;
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let saved = tgd_calls::platform::save_download(path.display().to_string(), name).await;
        let _ = tokio::fs::remove_file(&path).await;
        saved
    }
}

#[tauri::command]
pub async fn save_media(core: Shared<'_>, key: String, name: String) -> Answer<String> {
    save(&core, &key, &name).await.map_err(text)
}

// -------------------------------------------------------------------- звук и голос

#[tauri::command]
pub fn settings(core: Shared<'_>) -> Settings {
    core.store.settings()
}

#[tauri::command]
pub async fn update_settings(core: Shared<'_>, settings: Settings) -> Answer<()> {
    core.apply_settings(settings).await.map_err(text)
}

/// Возвращает настройки к исходным. Папки, плагины и прокси — не настройки вида: их не трогает.
#[tauri::command]
pub async fn reset_settings(core: Shared<'_>) -> Answer<Settings> {
    let old = core.store.settings();
    let new = Settings {
        folders: old.folders,
        server_order: old.server_order,
        plugins: old.plugins,
        proxy: old.proxy,
        ..Settings::default()
    };
    core.apply_settings(new).await.map_err(text)?;
    Ok(core.store.settings())
}

#[tauri::command]
pub async fn cache_usage(core: Shared<'_>) -> Answer<CacheUsage> {
    Ok(core.cache_usage().await)
}

#[tauri::command]
pub async fn clear_cache(core: Shared<'_>) -> Answer<()> {
    core.clear_cache().await.map_err(text)
}

/// Спрашивает папку для сохранённых файлов; отказ ничего не меняет.
#[cfg(not(target_os = "android"))]
#[tauri::command]
pub async fn pick_downloads(core: Shared<'_>) -> Answer<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let app = core.app().map_err(text)?.clone();
    blocking(move || {
        let dialog = app.dialog().file().set_title("Куда сохранять файлы");
        let folder = dialog.blocking_pick_folder().map(|folder| folder.into_path()).transpose()?;
        Ok(folder.map(|folder| folder.display().to_string()))
    })
    .await
}

/// Каналы уведомлений в настройках телефона: мелодия, вибрация, экран блокировки.
#[cfg(target_os = "android")]
#[tauri::command]
pub async fn notification_settings() -> Answer<()> {
    crate::notify::open_settings().await.map_err(text)
}

/// Продолжает тему страницы за её пределы. `color` — цвет страницы у краёв, `0xAARRGGBB`.
#[tauri::command]
pub async fn set_look(core: Shared<'_>, system: bool, light: bool, color: u32) -> Answer<()> {
    #[cfg(target_os = "android")]
    {
        let _ = (core, system);
        crate::look::set(light, color).await.map_err(text)
    }
    #[cfg(not(target_os = "android"))]
    {
        use tauri::Theme as Look;
        let _ = color;
        // Тему «как в системе» задавать нельзя: иначе саму систему было бы уже не узнать.
        let theme = match (system, light) {
            (true, _) => None,
            (false, true) => Some(Look::Light),
            (false, false) => Some(Look::Dark),
        };
        core.app().map_err(text)?.set_theme(theme);
        Ok(())
    }
}

/// Видео на весь экран. `wide` — кадр шире, чем выше: это важно только телефону.
#[tauri::command]
pub async fn set_fullscreen(window: tauri::WebviewWindow, on: bool, wide: bool) -> Answer<()> {
    #[cfg(target_os = "android")]
    {
        let _ = window;
        crate::look::fullscreen(on, wide).await.map_err(text)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = wide;
        window.set_fullscreen(on).map_err(|error| text(error.into()))
    }
}

/// Сколько непрочитанных показать на значке.
#[tauri::command]
pub fn set_unread(core: Shared<'_>, count: u32) {
    #[cfg(not(target_os = "android"))]
    if let Ok(app) = core.app() {
        crate::tray::set_unread(app, count);
    }
    // На Android числа на значке ставит система — по уведомлениям.
    #[cfg(target_os = "android")]
    let _ = (core, count);
}

/// Платный ли сейчас интернет.
#[tauri::command]
pub async fn metered() -> bool {
    #[cfg(target_os = "android")]
    return tgd_calls::platform::is_metered().await.unwrap_or(false);
    #[cfg(not(target_os = "android"))]
    false
}

#[tauri::command]
pub async fn devices() -> Answer<AudioDevices> {
    blocking(|| Ok(tgd_audio::list_devices())).await
}

#[tauri::command]
pub fn mic_test(core: Shared<'_>, active: bool) {
    core.voice.audio.set_mic_test(active);
}

/// Удержание клавиши «говорить», когда окно в фокусе.
#[tauri::command]
pub fn talk(core: Shared<'_>, pressed: bool) {
    core.voice.audio.set_talking(pressed);
}

#[tauri::command]
pub fn voice_state(core: Shared<'_>) -> VoiceState {
    core.voice.state()
}

#[tauri::command]
pub async fn join_voice(
    core: Shared<'_>,
    server_id: i64,
    topic_id: Option<i32>,
    name: String,
) -> Answer<()> {
    core.voice.join(server_id, topic_id, name).await.map_err(text)
}

/// Звонит человеку; `camera` — сразу с видео.
#[tauri::command]
pub async fn start_call(core: Shared<'_>, user_id: i64, camera: Option<String>) -> Answer<()> {
    core.voice.call(user_id, camera).await.map_err(text)
}

#[tauri::command]
pub async fn answer_call(core: Shared<'_>, camera: Option<String>) -> Answer<()> {
    core.voice.answer(camera).await.map_err(text)
}

#[tauri::command]
pub async fn decline_call(core: Shared<'_>) -> Answer<()> {
    core.voice.decline().await;
    Ok(())
}

/// Кто звонит прямо сейчас: окно могли открыть посреди звонка.
#[tauri::command]
pub fn incoming_call(core: Shared<'_>) -> Option<IncomingCall> {
    core.voice.incoming()
}

#[tauri::command]
pub async fn leave_voice(core: Shared<'_>) -> Answer<()> {
    core.voice.leave().await;
    Ok(())
}

#[tauri::command]
pub async fn set_muted(core: Shared<'_>, muted: bool) -> Answer<()> {
    core.voice.set_muted(muted).await.map_err(text)
}

#[tauri::command]
pub async fn set_deafened(core: Shared<'_>, deafened: bool) -> Answer<()> {
    core.voice.set_deafened(deafened).await.map_err(text)
}

#[tauri::command]
pub async fn set_user_volume(
    core: Shared<'_>,
    user_id: i64,
    volume: f32,
    stream: bool,
) -> Answer<()> {
    let volume = if volume.is_finite() { volume.clamp(0.0, 2.0) } else { 1.0 };
    core.voice.set_user_volume(user_id, volume, stream);
    core.store
        .update(|settings| {
            let volumes =
                if stream { &mut settings.stream_volumes } else { &mut settings.user_volumes };
            volumes.insert(user_id, volume);
        })
        .map_err(text)?;
    Ok(())
}

#[tauri::command]
pub async fn video_sources(core: Shared<'_>) -> Answer<VideoSources> {
    core.voice.video_sources().await.map_err(text)
}

#[tauri::command]
pub async fn start_screen(
    core: Shared<'_>,
    device: String,
    quality: StreamQuality,
    system_audio: Option<String>,
) -> Answer<()> {
    core.voice.start_screen(device, quality, system_audio).await.map_err(text)
}

#[tauri::command]
pub async fn stop_screen(core: Shared<'_>) -> Answer<()> {
    core.voice.stop_screen().await;
    Ok(())
}

#[tauri::command]
pub async fn set_camera(core: Shared<'_>, device: Option<String>) -> Answer<()> {
    core.voice.set_camera(device).await.map_err(text)
}

#[tauri::command]
pub async fn watch(core: Shared<'_>, endpoint: String, active: bool) -> Answer<()> {
    core.voice.watch(endpoint, active).await.map_err(text)
}

#[tauri::command]
pub async fn video_frame(
    core: Shared<'_>,
    key: String,
    after: u32,
    max_width: u32,
) -> Answer<Response> {
    Ok(Response::new(core.voice.frame(&key, after, max_width)))
}

// -------------------------------------------------------------------- плагины

#[tauri::command]
pub async fn plugins(core: Shared<'_>) -> Answer<Vec<PluginInfo>> {
    let core = core.inner().clone();
    blocking(move || Ok(core.plugins.list(&core.store.settings()))).await
}

#[tauri::command]
pub async fn install_plugin(core: Shared<'_>, request: Request<'_>) -> Answer<PluginManifest> {
    let archive = body(&request)?;
    let core = core.inner().clone();
    blocking(move || {
        let manifest = core.plugins.install(&archive)?;
        core.emit(AppEvent::PluginsChanged);
        Ok(manifest)
    })
    .await
}

#[tauri::command]
pub async fn set_plugin_enabled(core: Shared<'_>, id: String, enabled: bool) -> Answer<()> {
    let core = core.inner().clone();
    blocking(move || {
        // Разрешаем ровно то, что написано в манифесте: это пользователь только что увидел.
        let grant = match enabled {
            true => Some(PluginGrant::for_manifest(&core.plugins.manifest(&id)?)),
            false => None,
        };
        core.store.update(|settings| match grant {
            Some(grant) => drop(settings.plugins.insert(id, grant)),
            None => drop(settings.plugins.remove(&id)),
        })?;
        core.emit(AppEvent::PluginsChanged);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn remove_plugin(core: Shared<'_>, id: String) -> Answer<()> {
    let core = core.inner().clone();
    blocking(move || {
        core.plugins.remove(&id)?;
        core.store.update(|settings| drop(settings.plugins.remove(&id)))?;
        core.emit(AppEvent::PluginsChanged);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn open_plugins_folder(core: Shared<'_>) -> Answer<()> {
    use tauri_plugin_opener::OpenerExt;
    let folder = core.plugins.folder().map_err(text)?.display().to_string();
    core.app().map_err(text)?.opener().open_path(folder, None::<&str>).map_err(|e| e.to_string())
}

/// Вызов от имени плагина. Право проверяется здесь, а не в интерфейсе.
#[tauri::command]
pub async fn plugin_call(
    core: Shared<'_>,
    id: String,
    method: String,
    args: Value,
) -> Answer<Value> {
    run_plugin_call(&core, &id, &method, args).await.map_err(text)
}

async fn run_plugin_call(
    core: &Arc<Core>,
    id: &str,
    method: &str,
    mut args: Value,
) -> anyhow::Result<Value> {
    use anyhow::Context;
    core.plugins.check(&core.store.settings(), id, method)?;
    let string = |args: &Value, name: &str| {
        args[name].as_str().map(str::to_owned).with_context(|| format!("нужен параметр {name}"))
    };
    match method {
        "notice" => {
            let name = core.plugins.manifest(id)?.name;
            let message: String = string(&args, "text")?.chars().take(300).collect();
            core.notice(false, format!("{name}: {message}"));
        }
        "storage.get" => return Ok(core.plugins.storage_get(id, &string(&args, "key")?)),
        "storage.set" => {
            let key = string(&args, "key")?;
            core.plugins.storage_set(id, &key, args["value"].take())?;
        }
        "messages.send" => {
            let chat = args["chat"].as_i64().context("нужен параметр chat")?;
            let topic = args["topic"].as_i64().map(i32::try_from).transpose()?;
            let content = string(&args, "text")?;
            let sent = core.telegram()?.send_text(chat, topic, None, &content).await?;
            core.emit(AppEvent::NewMessage(sent));
        }
        "voice.set_muted" | "voice.set_deafened" => {
            let value = args["value"].as_bool().context("нужен параметр value")?;
            if method == "voice.set_muted" {
                core.voice.set_muted(value).await?;
            } else {
                core.voice.set_deafened(value).await?;
            }
        }
        "voice.set_preset" => {
            let preset: Preset =
                serde_json::from_value(args["preset"].take()).context("такого пресета нет")?;
            let mut settings = core.store.settings();
            settings.audio.processing = preset.processing();
            core.apply_settings(settings).await?;
        }
        _ => anyhow::bail!("Неизвестный вызов {method}"),
    }
    Ok(Value::Null)
}

// -------------------------------------------------------------------- обновления

#[tauri::command]
pub fn update_state(core: Shared<'_>) -> UpdateState {
    crate::update::state(&core)
}

#[tauri::command]
pub async fn check_update(core: Shared<'_>) -> Answer<UpdateState> {
    crate::update::check(&core).await.map_err(text)
}

#[tauri::command]
pub async fn install_update(core: Shared<'_>) -> Answer<()> {
    crate::update::install(&core).await.map_err(text)
}

// ------------------------------------------------------------ о проблемах

/// Технические данные для отчёта. Показываются пользователю, сами никуда не уходят.
#[tauri::command]
pub async fn report(core: Shared<'_>) -> Answer<String> {
    let core = core.inner().clone();
    blocking(move || Ok(crate::report::compose(core.store.folder(), &core.store.settings()))).await
}
