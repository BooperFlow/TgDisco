//! Общее состояние приложения: вход, настройки, голос, плагины.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use tauri::{AppHandle, Emitter};
use tgd_shared::{
    AppEvent, AuthState, CacheUsage, EVENT_NAME, Overview, PlatformInfo, ProxySettings, Settings,
};
use tgd_telegram::{ApiCredentials, Listeners, Telegram, explain, is_refusal};

use crate::notify::Notifier;
use crate::overlay;
use crate::plugins::Plugins;
use crate::storage;
use crate::store::{Store, builtin_api};
use crate::update::Updates;
use crate::voice::Voice;

/// Окна может ещё не быть: на Android связь с Telegram поднимается раньше него.
static APP: OnceLock<AppHandle> = OnceLock::new();

const RETRY: Duration = Duration::from_secs(3);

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
    linked: AtomicBool,
    /// Подключение и выход не должны идти одновременно: они делят файл сессии.
    connecting: tokio::sync::Mutex<()>,
    /// Номер последней попытки подключиться: остальные устарели.
    attempts: AtomicU32,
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
            linked: AtomicBool::new(false),
            connecting: Default::default(),
            attempts: AtomicU32::new(0),
        });
        core.notifier.start(&core);
        let ringer = Arc::downgrade(&core);
        core.voice.set_bell(move |call| {
            if let Some(core) = ringer.upgrade() {
                core.notifier.ring(call);
            }
        });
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
            tray: has_tray(),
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

    pub fn known_chats(&self) -> Option<Overview> {
        let AuthState::Ready { me } = self.auth() else { return None };
        self.store.chats(me.id)
    }

    pub fn remember_chats(&self, overview: &Overview) {
        let AuthState::Ready { me } = self.auth() else { return };
        if let Err(error) = self.store.save_chats(&me, overview) {
            tracing::warn!("список чатов не сохранён: {error:#}");
        }
    }

    /// Есть ли связь с Telegram прямо сейчас.
    pub fn linked(&self) -> bool {
        self.linked.load(Relaxed)
    }

    fn set_linked(&self, linked: bool) {
        if self.linked.swap(linked, Relaxed) != linked {
            self.emit(AppEvent::Link(linked));
        }
    }

    /// Окно или приложение снова перед глазами.
    pub fn seen(&self, visible: bool) {
        self.notifier.set_visible(visible);
        if let Ok(telegram) = self.telegram() {
            telegram.set_visible(visible);
        }
    }

    pub fn set_auth(&self, state: AuthState) -> AuthState {
        // Вышли или сеанс завершили с другого устройства: чужому здесь видеть нечего.
        if !matches!(state, AuthState::Connecting | AuthState::Ready { .. }) {
            self.store.forget_chats();
        }
        *self.auth.lock() = state.clone();
        self.emit(AppEvent::Auth(state.clone()));
        self.notifier.settings_changed();
        state
    }

    /// Подключается с сохранёнными ключами и выясняет, вошёл ли пользователь.
    pub async fn connect(self: &Arc<Self>) {
        // Прежняя попытка могла зависнуть без ответа: обрываем её, а не ждём.
        let attempt = self.attempts.fetch_add(1, Relaxed) + 1;
        self.close();
        let _guard = self.connecting.lock().await;
        if self.outdated(attempt) {
            return;
        }
        let Some(api) = self.store.api() else {
            self.set_auth(AuthState::NeedApi);
            return;
        };
        self.set_auth(AuthState::Connecting);
        if let Err(error) = self.open(api, attempt).await {
            if self.outdated(attempt) {
                return;
            }
            tracing::error!("подключение: {error:#}");
            let hint = match self.store.settings().proxy.enabled {
                true => " Включён прокси — проверьте и его.",
                false => "",
            };
            self.notice(true, format!("{}{hint}", explain(&error)));
        }
    }

    fn outdated(&self, attempt: u32) -> bool {
        self.attempts.load(Relaxed) != attempt
    }

    async fn open(self: &Arc<Self>, api: ApiCredentials, attempt: u32) -> Result<()> {
        self.close();
        let core = Arc::downgrade(self);
        let voice = Arc::downgrade(&self.voice);
        let listeners = Listeners {
            app: Box::new(move |event| {
                if let Some(core) = core.upgrade() {
                    core.notifier.observe(&event);
                    if let AppEvent::Link(linked) = event {
                        core.linked.store(linked, Relaxed);
                    }
                }
                send(&event);
            }),
            call: Box::new(move |signal| {
                if let Some(voice) = voice.upgrade() {
                    voice.on_call_signal(signal);
                }
            }),
        };
        let proxy = self.store.settings().proxy;
        let proxy = proxy.enabled.then_some(&proxy);
        let telegram =
            Telegram::connect(api, &self.data_dir, &self.cache_dir, listeners, proxy).await?;
        *self.telegram.lock() = Some(telegram.clone());
        telegram.set_visible(self.notifier.is_visible());
        self.voice.set_telegram(Some(telegram.clone()));
        if self.outdated(attempt) {
            self.close();
            bail!("начата новая попытка");
        }
        self.set_linked(false);
        let trusted = self.trust_last_time(&telegram).await;
        let mut warned = false;
        let state = loop {
            match telegram.auth_state().await {
                Ok(state) => break state,
                Err(error) if !trusted || self.outdated(attempt) => return Err(error),
                Err(error) if is_refusal(&error) => {
                    self.set_auth(AuthState::Connecting);
                    return Err(error);
                }
                // Список уже перед глазами, а связь появится, когда появится сеть.
                Err(error) => {
                    if !std::mem::replace(&mut warned, true) {
                        tracing::warn!("подключение: {error:#}");
                    }
                    tokio::time::sleep(RETRY).await;
                }
            }
        };
        let same = match (&state, self.auth()) {
            (AuthState::Ready { me }, AuthState::Ready { me: known }) => me.id == known.id,
            _ => false,
        };
        if same {
            *self.auth.lock() = state;
        } else {
            self.set_auth(state);
        }
        self.set_linked(true);
        // Окна может не быть долго, а уведомлениям уже нужны имена и правила чатов.
        if APP.get().is_none() && matches!(self.auth(), AuthState::Ready { .. }) {
            match telegram.overview().await {
                Ok(overview) => self.remember_chats(&overview),
                Err(error) => tracing::warn!("список чатов: {error:#}"),
            }
        }
        Ok(())
    }

    /// Показывает чаты с прошлого раза, не дожидаясь связи: вошёл тот же человек.
    async fn trust_last_time(&self, telegram: &Telegram) -> bool {
        let Some((me, chats)) = self.store.last_time() else { return false };
        if telegram.saved_owner().await != Some(me.id) {
            return false;
        }
        telegram.recall(&me, &chats);
        self.set_auth(AuthState::Ready { me });
        true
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
        #[cfg(not(target_os = "android"))]
        if new.system.autostart != old.system.autostart {
            crate::tray::set_autostart(self.app()?, new.system.autostart)?;
        }
        // Права плагинов и громкости людей меняют только их собственные команды.
        let new = self.store.update(|settings| {
            let old = std::mem::take(settings);
            *settings = Settings {
                plugins: old.plugins,
                user_volumes: old.user_volumes,
                stream_volumes: old.stream_volumes,
                ..new
            };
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
            self.voice.allow_calls(new.notifications.calls);
        }
        if new.storage != old.storage {
            self.sweep_storage().await;
        }
        // Выключенный прокси можно править сколько угодно: связь от этого не рвётся.
        let route = |proxy: &ProxySettings| proxy.enabled.then(|| proxy.clone());
        if route(&new.proxy) != route(&old.proxy) {
            let core = self.clone();
            tauri::async_runtime::spawn(async move {
                core.voice.leave().await;
                core.connect().await;
            });
        }
        if new != old {
            self.emit(AppEvent::SettingsChanged(new));
        }
        Ok(())
    }

    // ---------------------------------------------------------------- память

    pub async fn cache_usage(&self) -> CacheUsage {
        let folder = self.cache_dir.clone();
        tokio::task::spawn_blocking(move || storage::usage(&folder)).await.unwrap_or_default()
    }

    pub async fn clear_cache(&self) -> Result<()> {
        let folder = self.cache_dir.clone();
        tokio::task::spawn_blocking(move || storage::clear(&folder)).await?
    }

    pub async fn sweep_storage(&self) {
        let (folder, settings) = (self.cache_dir.clone(), self.store.settings().storage);
        let sweep = move || storage::sweep(&folder, &settings, SystemTime::now());
        let _ = tokio::task::spawn_blocking(sweep).await;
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

#[cfg(not(target_os = "android"))]
fn has_tray() -> bool {
    crate::tray::has_host()
}

#[cfg(target_os = "android")]
fn has_tray() -> bool {
    false
}
