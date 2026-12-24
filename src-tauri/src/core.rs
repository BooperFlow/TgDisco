//! Общее состояние приложения: вход, настройки, голос, плагины.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use anyhow::{Context, Result};
use parking_lot::Mutex;
use tauri::{AppHandle, Emitter};
use tgd_shared::{AppEvent, AuthState, EVENT_NAME, PlatformInfo, Settings};
use tgd_telegram::{ApiCredentials, Listeners, Telegram, explain};

use crate::notify::Notifier;
use crate::overlay;
use crate::plugins::Plugins;
use crate::store::{Store, builtin_api};
use crate::update::Updates;
use crate::voice::Voice;

/// Окна может ещё не быть: на Android связь с Telegram поднимается раньше него.
static APP: OnceLock<AppHandle> = OnceLock::new();

pub struct Core {
    data_dir: PathBuf,
    cache_dir: PathBuf,
    pub store: Store,
    pub voice: Arc<Voice>,
    pub plugins: Plugins,
    pub updates: Updates,
    pub notifier: Notifier,
    crashed: bool,
    telegram: Mutex<Option<Arc<Telegram>>>,
    auth: Mutex<AuthState>,
    /// Подключение и выход не должны идти одновременно: они делят файл сессии.
    connecting: tokio::sync::Mutex<()>,
}

impl Core {
    pub fn new(data_dir: PathBuf, cache_dir: PathBuf, crashed: bool) -> Result<Arc<Self>> {
        let store = Store::open(data_dir.clone());
        let voice = Voice::new(&store.settings(), Arc::new(|event| send(&event)))?;
        let core = Arc::new(Self {
            plugins: Plugins::new(&data_dir),
            data_dir,
            cache_dir,
            store,
            voice,
            updates: Updates::default(),
            notifier: Notifier::default(),
            crashed,
            telegram: Mutex::default(),
            auth: Mutex::new(AuthState::Connecting),
            connecting: Default::default(),
        });
        core.notifier.start(&core);
        Ok(core)
    }

    /// Появилось окно: события пойдут в него.
    pub fn attach(&self, app: AppHandle) {
        let _ = APP.set(app);
    }

    pub fn app(&self) -> Result<&AppHandle> {
        APP.get().context("Окно TgDisco ещё не открыто")
    }

    pub fn emit(&self, event: AppEvent) {
        send(&event);
    }

    pub fn notice(&self, error: bool, text: impl Into<String>) {
        self.emit(AppEvent::Notice { error, text: text.into() });
    }

    pub fn platform(&self) -> PlatformInfo {
        PlatformInfo {
            os: std::env::consts::OS.into(),
            mobile: cfg!(target_os = "android"),
            version: env!("CARGO_PKG_VERSION").into(),
            global_hotkeys: global_hotkeys(),
            overlay_on_top: overlay::stays_on_top(),
            has_builtin_api: builtin_api().is_some(),
            crashed: self.crashed,
        }
    }

    // ---------------------------------------------------------------- вход

    pub fn telegram(&self) -> Result<Arc<Telegram>> {
        self.telegram.lock().clone().context("Нет подключения к Telegram")
    }

    pub fn auth(&self) -> AuthState {
        self.auth.lock().clone()
    }

    pub fn set_auth(&self, state: AuthState) -> AuthState {
        *self.auth.lock() = state.clone();
        self.emit(AppEvent::Auth(state.clone()));
        self.notifier.settings_changed();
        state
    }

    /// Подключается с сохранёнными ключами и выясняет, вошёл ли пользователь.
    pub async fn connect(self: &Arc<Self>) {
        let _guard = self.connecting.lock().await;
        let Some(api) = self.store.api() else {
            self.set_auth(AuthState::NeedApi);
            return;
        };
        self.set_auth(AuthState::Connecting);
        if let Err(error) = self.open(api).await {
            tracing::error!("подключение: {error:#}");
            self.notice(true, explain(&error));
        }
    }

    async fn open(self: &Arc<Self>, api: ApiCredentials) -> Result<()> {
        self.close();
        let core = Arc::downgrade(self);
        let voice = Arc::downgrade(&self.voice);
        let listeners = Listeners {
            app: Box::new(move |event| {
                if let Some(core) = core.upgrade() {
                    core.notifier.observe(&event);
                }
                send(&event);
            }),
            call: Box::new(move |signal| {
                if let Some(voice) = voice.upgrade() {
                    voice.on_call_signal(signal);
                }
            }),
        };
        let telegram = Telegram::connect(api, &self.data_dir, &self.cache_dir, listeners).await?;
        *self.telegram.lock() = Some(telegram.clone());
        self.voice.set_telegram(Some(telegram.clone()));
        let state = telegram.auth_state().await?;
        self.set_auth(state);
        Ok(())
    }

    fn close(&self) {
        self.voice.set_telegram(None);
        if let Some(telegram) = self.telegram.lock().take() {
            telegram.disconnect();
        }
    }

    /// Забывает ключи API и возвращает к их вводу.
    pub async fn reset_api(&self) {
        let _guard = self.connecting.lock().await;
        self.close();
        self.store.forget_api();
        self.set_auth(AuthState::NeedApi);
    }

    pub async fn log_out(self: &Arc<Self>) -> Result<()> {
        self.voice.leave().await;
        self.telegram()?.log_out().await?;
        self.connect().await;
        Ok(())
    }

    // ---------------------------------------------------------------- настройки

    /// Сохраняет настройки из интерфейса и применяет всё, что изменилось.
    pub async fn apply_settings(self: &Arc<Self>, new: Settings) -> Result<()> {
        let old = self.store.settings();
        if new.overlay != old.overlay {
            self.show_overlay(&new).await?;
        }
        // Права плагинов и громкости людей меняют только их собственные команды.
        let new = self.store.update(|settings| {
            let (plugins, volumes) = (settings.plugins.clone(), settings.user_volumes.clone());
            *settings = Settings { plugins, user_volumes: volumes, ..new };
        })?;
        if new.audio != old.audio {
            self.voice.audio.apply(&new.audio);
        }
        #[cfg(not(target_os = "android"))]
        if new.hotkeys != old.hotkeys {
            let failed = crate::hotkeys::apply(self.app()?, self, &new.hotkeys);
            if !failed.is_empty() {
                let keys = failed.join(", ");
                self.notice(true, format!("Клавиши уже заняты другой программой: {keys}"));
            }
        }
        if new.notifications != old.notifications {
            self.notifier.settings_changed();
        }
        if new != old {
            self.emit(AppEvent::SettingsChanged(new));
        }
        Ok(())
    }

    #[cfg(not(target_os = "android"))]
    pub async fn toggle_overlay(self: &Arc<Self>) -> Result<()> {
        let mut settings = self.store.settings();
        settings.overlay.enabled = !settings.overlay.enabled;
        self.apply_settings(settings).await
    }

    #[cfg(not(target_os = "android"))]
    async fn show_overlay(&self, settings: &Settings) -> Result<()> {
        let app = self.app()?.clone();
        let overlay = settings.overlay.clone();
        let just_enabled = overlay.enabled && !self.store.settings().overlay.enabled;
        // Окна создаются только в главном потоке.
        let (done, wait) = tokio::sync::oneshot::channel();
        self.app()?.run_on_main_thread(move || {
            let _ = done.send(overlay::apply(&app, &overlay));
        })?;
        wait.await??;
        if just_enabled && !overlay::stays_on_top() {
            self.notice(false, "Перезапустите TgDisco, чтобы оверлей держался поверх окон");
        }
        Ok(())
    }

    #[cfg(target_os = "android")]
    async fn show_overlay(&self, settings: &Settings) -> Result<()> {
        if settings.overlay.enabled {
            if !tgd_calls::platform::request_permission("overlay").await? {
                anyhow::bail!("Разрешите TgDisco показываться поверх других приложений");
            }
        } else {
            tgd_calls::platform::set_overlay(None).await?;
        }
        Ok(())
    }

    /// Обновляет окошко Android поверх приложений, пока идёт разговор.
    #[cfg(target_os = "android")]
    pub fn drive_overlay(self: &Arc<Self>) {
        let core = self.clone();
        tauri::async_runtime::spawn(async move {
            let mut shown = None;
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                let settings = core.store.settings().overlay;
                let people = settings
                    .enabled
                    .then(|| core.voice.overlay_people(settings.speaking_only))
                    .flatten();
                let content = people.map(|people| {
                    serde_json::json!({
                        "corner": settings.corner,
                        "opacity": settings.opacity,
                        "people": people,
                    })
                    .to_string()
                });
                if content != shown {
                    if let Err(error) = tgd_calls::platform::set_overlay(content.clone()).await {
                        tracing::warn!("оверлей: {error:#}");
                    }
                    shown = content;
                }
            }
        });
    }
}

fn send(event: &AppEvent) {
    let Some(app) = APP.get() else { return };
    if let Err(error) = app.emit(EVENT_NAME, event) {
        tracing::warn!("событие не доставлено: {error}");
    }
}

#[cfg(not(target_os = "android"))]
fn global_hotkeys() -> bool {
    crate::hotkeys::available()
}

#[cfg(target_os = "android")]
fn global_hotkeys() -> bool {
    false
}
