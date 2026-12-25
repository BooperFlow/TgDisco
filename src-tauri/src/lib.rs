mod call_trace;
mod commands;
mod core;
#[cfg(not(target_os = "android"))]
mod hotkeys;
#[cfg(target_os = "android")]
mod java;
#[cfg(target_os = "android")]
mod look;
mod notify;
mod overlay;
mod people;
#[cfg(target_os = "android")]
mod player;
mod plugins;
mod report;
mod storage;
mod store;
#[cfg(not(target_os = "android"))]
mod tray;
mod update;
mod video;
mod voice;

use std::path::PathBuf;
use std::sync::{Arc, Once};

use parking_lot::Mutex;
use tauri::Manager;
use tracing_subscriber::prelude::*;

use crate::core::Core;

#[cfg(not(target_os = "android"))]
fn desktop_plugins(builder: tauri::Builder<tauri::Wry>) -> tauri::Builder<tauri::Wry> {
    // Второй экземпляр испортил бы файл сессии, поэтому просто показываем первый.
    let builder = builder
        .plugin(tauri_plugin_single_instance::init(|app, _, _| tray::reveal(app)))
        .plugin(tauri_plugin_autostart::Builder::new().args([tray::AUTOSTART]).build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build());
    if hotkeys::available() {
        builder.plugin(tauri_plugin_global_shortcut::Builder::new().build())
    } else {
        builder
    }
}

fn start_logging() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let filter = tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| "warn,tgdisco_lib=info,tgd_audio=info,tgd_calls=info".into());
        tracing_subscriber::registry()
            .with(tracing_subscriber::fmt::layer().with_writer(std::io::stderr).with_filter(filter))
            .with(report::ToJournal)
            .init();
        report::watch_panics();
    });
}

/// Поднимает всё, кроме окна. На Android это делает само приложение ещё до окна — например,
/// когда систему перезагрузили, — поэтому второй вызов возвращает уже готовое.
fn boot(data: PathBuf, cache: PathBuf) -> anyhow::Result<Arc<Core>> {
    static CORE: Mutex<Option<Arc<Core>>> = Mutex::new(None);
    let mut slot = CORE.lock();
    if let Some(core) = &*slot {
        return Ok(core.clone());
    }
    start_logging();
    let crashed = report::open(&data);
    // Голосовому контроллеру при создании уже нужен рантайм.
    let core = tauri::async_runtime::block_on(async { Core::new(data, cache, crashed) })?;
    *slot = Some(core.clone());
    #[cfg(target_os = "android")]
    {
        core.drive_overlay();
        player::start(&core);
    }
    update::watch(&core);
    storage::watch(&core);
    let connecting = core.clone();
    tauri::async_runtime::spawn(async move { connecting.connect().await });
    Ok(core)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    start_logging();

    let context = tauri::generate_context!();
    #[cfg(target_os = "linux")]
    overlay::prepare(overlay_was_enabled(&context.config().identifier));

    let builder = tauri::Builder::default();
    #[cfg(not(target_os = "android"))]
    let builder = desktop_plugins(builder);

    let app = builder
        .plugin(tauri_plugin_opener::init())
        .register_uri_scheme_protocol("plugin", |context, request| {
            let core = context.app_handle().state::<Arc<Core>>();
            core.plugins.serve(&core.store.settings(), request.uri().path())
        })
        .setup(|app| {
            let (data, cache) = (app.path().app_data_dir()?, app.path().app_cache_dir()?);
            let core = boot(data, cache)?;
            core.attach(app.handle().clone());
            app.manage(core.clone());
            #[cfg(not(target_os = "android"))]
            {
                let handle = app.handle().clone();
                let settings = core.store.settings();
                hotkeys::apply(&handle, &core, &settings.hotkeys);
                if let Err(error) = overlay::apply(&handle, &settings.overlay) {
                    tracing::warn!("оверлей: {error:#}");
                }
                if let Err(error) = tray::start(&handle, &core) {
                    tracing::warn!("значок у часов: {error:#}");
                }
                let by_system = std::env::args().any(|arg| arg == tray::AUTOSTART);
                if by_system && settings.system.start_hidden && settings.system.tray {
                    tray::start_hidden(&handle);
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // На Android окно приходит и уходит, а приложение остаётся на связи.
            if cfg!(target_os = "android") || window.label() != "main" {
                return;
            }
            match event {
                #[cfg(not(target_os = "android"))]
                tauri::WindowEvent::CloseRequested { api, .. } => {
                    let core = window.state::<Arc<Core>>();
                    if core.store.settings().system.tray && tray::has_host() {
                        api.prevent_close();
                        let _ = window.hide();
                        core.seen(false);
                    }
                }
                // Без главного окна оверлей держал бы приложение запущенным.
                tauri::WindowEvent::Destroyed => window.app_handle().exit(0),
                tauri::WindowEvent::Focused(focused) => {
                    if let Some(core) = window.try_state::<Arc<Core>>() {
                        core.seen(*focused);
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::platform,
            commands::auth_state,
            commands::retry_connect,
            commands::save_api,
            commands::reset_api,
            commands::request_code,
            commands::submit_code,
            commands::submit_password,
            commands::restart_login,
            commands::qr_login,
            commands::log_out,
            commands::known_overview,
            commands::linked,
            commands::overview,
            commands::channels,
            commands::voice_presence,
            commands::history,
            commands::send_text,
            commands::send_file,
            commands::edit_message,
            commands::delete_message,
            commands::react,
            commands::mark_read,
            commands::viewing,
            commands::requested_chat,
            commands::mute_chat,
            commands::background_allowed,
            commands::allow_background,
            commands::typing,
            commands::members,
            commands::create_server,
            commands::create_channel,
            commands::rename_channel,
            commands::refresh_seen,
            commands::invite_link,
            commands::join_server,
            commands::leave_server,
            commands::media,
            commands::save_media,
            commands::settings,
            commands::update_settings,
            commands::devices,
            commands::cache_usage,
            commands::clear_cache,
            commands::reset_settings,
            commands::set_look,
            commands::set_fullscreen,
            commands::set_unread,
            commands::metered,
            #[cfg(not(target_os = "android"))]
            commands::pick_downloads,
            #[cfg(target_os = "android")]
            commands::notification_settings,
            commands::mic_test,
            commands::talk,
            commands::voice_state,
            commands::join_voice,
            commands::start_call,
            commands::answer_call,
            commands::decline_call,
            commands::incoming_call,
            commands::leave_voice,
            commands::set_muted,
            commands::set_deafened,
            commands::set_user_volume,
            commands::video_sources,
            commands::start_screen,
            commands::stop_screen,
            commands::set_camera,
            commands::watch,
            commands::video_frame,
            commands::plugins,
            commands::install_plugin,
            commands::set_plugin_enabled,
            commands::remove_plugin,
            commands::open_plugins_folder,
            commands::plugin_call,
            commands::update_state,
            commands::check_update,
            commands::install_update,
            commands::report,
            people::profile,
            people::set_blocked,
            people::blocked_people,
            people::own_profile,
            people::update_own_profile,
            people::account_devices,
            people::end_session,
            people::privacy,
            people::set_privacy,
            people::privacy_people,
            people::set_privacy_people,
            people::security,
            people::change_security,
            people::disconnect_site,
            people::set_own_photo,
            people::remove_own_photo,
            people::account_notifications,
            people::set_notify_scope,
            people::forget_notify_exception,
            people::set_contact_joined,
            people::reset_notifications,
            people::group,
            people::group_members,
            people::rename_group,
            people::describe_group,
            people::set_group_photo,
            people::set_group_permissions,
            people::set_slow_mode,
            people::set_forum,
            people::remove_member,
            people::set_admin,
            people::set_archived,
            people::sticker_sets,
            people::sticker_set,
            people::custom_emoji,
            people::send_sticker,
            people::start_voice_note,
            people::cancel_voice_note,
            people::send_voice_note,
            people::mark_heard,
            #[cfg(target_os = "android")]
            player::player_play,
            #[cfg(target_os = "android")]
            player::player_control,
            #[cfg(target_os = "android")]
            player::player_state,
            #[cfg(target_os = "android")]
            player::player_video,
        ])
        .build(context)
        .expect("не удалось запустить TgDisco");
    #[cfg(target_os = "android")]
    let mut reopened = 0;
    app.run(move |app, event| match event {
        // Окно закрыли, а связь и уведомления остаются; окно появится, когда его откроют.
        #[cfg(target_os = "android")]
        tauri::RunEvent::ExitRequested { api, code: None, .. } => {
            api.prevent_exit();
        }
        #[cfg(target_os = "android")]
        tauri::RunEvent::ActivityRequested { activity_id, .. } => {
            reopened += 1;
            reopen(app, activity_id, reopened);
        }
        tauri::RunEvent::Exit => {
            // Уходим из звонка сами, иначе «призрак» висит в канале ещё полминуты.
            let voice = app.state::<Arc<Core>>().voice.clone();
            tauri::async_runtime::block_on(async {
                let _ =
                    tokio::time::timeout(std::time::Duration::from_secs(3), voice.leave()).await;
            });
        }
        _ => {}
    });
}

/// Показывает интерфейс в новом окне Android: прошлое закрыли, а программа продолжала работать.
///
/// Имя у каждого окна своё. Система бывает открывает новое раньше, чем закроет прошлое, а wry
/// при закрытии снимает обработчики по имени: у тёзки пропала бы и сама страница.
#[cfg(target_os = "android")]
fn reopen(app: &tauri::AppHandle, activity: i32, number: u32) {
    let mut window = app.config().app.windows[0].clone();
    window.label = format!("{}-{number}", window.label);
    let built = tauri::WebviewWindowBuilder::from_config(app, &window)
        .and_then(|window| window.activity_id(activity).build());
    if let Err(error) = built {
        tracing::error!("новое окно: {error}");
    }
}

/// Настройки нужны ещё до запуска Tauri, поэтому путь собираем сами по тем же правилам.
#[cfg(target_os = "linux")]
fn overlay_was_enabled(identifier: &str) -> bool {
    let folder = |name: &str| {
        // Пустая или относительная переменная по спецификации XDG всё равно что не задана.
        std::env::var_os(name).map(std::path::PathBuf::from).filter(|path| path.is_absolute())
    };
    let data = folder("XDG_DATA_HOME").or_else(|| Some(folder("HOME")?.join(".local/share")));
    data.is_some_and(|data| store::Store::open(data.join(identifier)).settings().overlay.enabled)
}
