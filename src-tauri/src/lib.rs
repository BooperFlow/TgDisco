mod call_trace;
mod commands;
mod core;
#[cfg(not(target_os = "android"))]
mod hotkeys;
mod overlay;
mod plugins;
mod report;
mod store;
mod update;
mod video;
mod voice;

use std::sync::Arc;

use tauri::Manager;
use tracing_subscriber::prelude::*;

use crate::core::Core;

#[cfg(not(target_os = "android"))]
fn desktop_plugins(builder: tauri::Builder<tauri::Wry>) -> tauri::Builder<tauri::Wry> {
    // Второй экземпляр испортил бы файл сессии, поэтому просто показываем первый.
    let builder = builder
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_updater::Builder::new().build());
    if hotkeys::available() {
        builder.plugin(tauri_plugin_global_shortcut::Builder::new().build())
    } else {
        builder
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "warn,tgdisco_lib=info,tgd_audio=info,tgd_calls=info".into());
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stderr).with_filter(filter))
        .with(report::ToJournal)
        .init();
    report::watch_panics();

    let context = tauri::generate_context!();
    #[cfg(target_os = "linux")]
    overlay::prepare(overlay_was_enabled(&context.config().identifier));

    let builder = tauri::Builder::default();
    #[cfg(not(target_os = "android"))]
    let builder = desktop_plugins(builder);

    builder
        .plugin(tauri_plugin_opener::init())
        .register_uri_scheme_protocol("plugin", |context, request| {
            let core = context.app_handle().state::<Arc<Core>>();
            core.plugins.serve(&core.store.settings(), request.uri().path())
        })
        .setup(|app| {
            let (data, cache) = (app.path().app_data_dir()?, app.path().app_cache_dir()?);
            let crashed = report::open(&data);
            let handle = app.handle().clone();
            // Голосовому контроллеру при создании уже нужен рантайм.
            let core = tauri::async_runtime::block_on(async {
                Core::new(handle.clone(), data, cache, crashed)
            })?;
            app.manage(core.clone());

            let settings = core.store.settings();
            #[cfg(not(target_os = "android"))]
            {
                hotkeys::apply(&handle, &core, &settings.hotkeys);
                if let Err(error) = overlay::apply(&handle, &settings.overlay) {
                    tracing::warn!("оверлей: {error:#}");
                }
            }
            #[cfg(target_os = "android")]
            {
                let _ = settings;
                core.drive_overlay();
            }
            update::watch(&core);
            tauri::async_runtime::spawn(async move { core.connect().await });
            Ok(())
        })
        .on_window_event(|window, event| {
            // Без главного окна оверлей держал бы приложение запущенным.
            if window.label() == "main" && matches!(event, tauri::WindowEvent::Destroyed) {
                window.app_handle().exit(0);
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
            commands::typing,
            commands::members,
            commands::create_server,
            commands::create_channel,
            commands::invite_link,
            commands::join_server,
            commands::leave_server,
            commands::media,
            commands::save_media,
            commands::settings,
            commands::update_settings,
            commands::devices,
            commands::mic_test,
            commands::talk,
            commands::voice_state,
            commands::join_voice,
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
        ])
        .build(context)
        .expect("не удалось запустить TgDisco")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                // Уходим из звонка сами, иначе «призрак» висит в канале ещё полминуты.
                let voice = app.state::<Arc<Core>>().voice.clone();
                tauri::async_runtime::block_on(async {
                    let _ = tokio::time::timeout(std::time::Duration::from_secs(3), voice.leave())
                        .await;
                });
            }
        });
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
