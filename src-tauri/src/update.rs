//! Автообновление: проверка релизов на GitHub, загрузка в фоне, установка по кнопке.
//!
//! Подлинность проверяет не этот код: на компьютере — подпись Tauri (открытый ключ лежит в
//! `tauri.conf.json`), на Android — сама система, которая ставит поверх только APK с тем же
//! сертификатом.

use std::sync::{Arc, Weak};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use tgd_shared::{AppEvent, UpdateState};
use tokio::sync::Mutex as AsyncMutex;

use crate::core::Core;

const FIRST_CHECK: Duration = Duration::from_secs(15);
const INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Default)]
pub struct Updates {
    state: Mutex<UpdateState>,
    /// Найденная версия; замок держится на время загрузки, чтобы не качать дважды.
    found: AsyncMutex<Option<platform::Found>>,
}

/// Проверяет релизы раз в несколько часов, пока это не выключено в настройках.
pub fn watch(core: &Arc<Core>) {
    // Сборка разработчика не должна подменять себя релизом.
    if cfg!(debug_assertions) {
        return;
    }
    let core: Weak<Core> = Arc::downgrade(core);
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_CHECK).await;
        loop {
            {
                let Some(core) = core.upgrade() else { return };
                if core.store.settings().auto_update
                    && let Err(error) = check(&core).await
                {
                    // Нет сети — не повод беспокоить: следующая проверка всё равно будет.
                    tracing::info!("проверка обновлений: {error:#}");
                }
            }
            tokio::time::sleep(INTERVAL).await;
        }
    });
}

pub fn state(core: &Core) -> UpdateState {
    core.updates.state.lock().clone()
}

fn set_state(core: &Core, state: UpdateState) {
    *core.updates.state.lock() = state.clone();
    core.emit(AppEvent::Update(state));
}

/// Ищет новую версию и, если автообновление включено, сразу её скачивает.
pub async fn check(core: &Core) -> Result<UpdateState> {
    let mut slot = core.updates.found.lock().await;
    let Some(found) = platform::find(core).await? else {
        if slot.is_none() {
            set_state(core, UpdateState::None);
        }
        return Ok(state(core));
    };
    // Эта версия уже скачана и ждёт перезапуска.
    if slot.as_ref().is_some_and(|known| known.version() == found.version() && known.downloaded()) {
        return Ok(state(core));
    }
    set_state(core, UpdateState::Available { version: found.version().to_owned() });
    let found = slot.insert(found);
    if core.store.settings().auto_update && platform::may_download().await {
        download(core, found).await?;
    }
    Ok(state(core))
}

async fn download(core: &Core, found: &mut platform::Found) -> Result<()> {
    let version = found.version().to_owned();
    set_state(core, UpdateState::Downloading { version: version.clone() });
    let result = found.download().await;
    set_state(
        core,
        match result {
            Ok(()) => UpdateState::Ready { version },
            Err(_) => UpdateState::Available { version },
        },
    );
    result
}

/// Ставит найденную версию и перезапускает приложение. Из звонка выходим сами.
pub async fn install(core: &Core) -> Result<()> {
    let mut slot = core.updates.found.lock().await;
    let found = slot.as_mut().context("Обновлений нет")?;
    if !found.downloaded() {
        download(core, found).await?;
    }
    let version = found.version().to_owned();
    set_state(core, UpdateState::Installing { version: version.clone() });
    core.voice.leave().await;
    let result = found.install(core).await;
    // Сюда доходим при отказе, а на Android — ещё и пока система спрашивает согласие.
    set_state(core, UpdateState::Ready { version });
    result
}

#[cfg(not(target_os = "android"))]
mod platform {
    use tauri_plugin_updater::{Update, UpdaterExt};

    use super::*;

    pub struct Found {
        update: Update,
        data: Option<Vec<u8>>,
    }

    pub async fn may_download() -> bool {
        true
    }

    pub async fn find(core: &Core) -> Result<Option<Found>> {
        let check = core.app()?.updater()?.check().await;
        let update = check.context("Не удалось проверить обновления")?;
        Ok(update.map(|update| Found { update, data: None }))
    }

    impl Found {
        pub fn version(&self) -> &str {
            &self.update.version
        }

        pub fn downloaded(&self) -> bool {
            self.data.is_some()
        }

        /// Плагин сам сверяет подпись и чужой файл не вернёт.
        pub async fn download(&mut self) -> Result<()> {
            self.data = Some(self.update.download(|_, _| {}, || {}).await?);
            Ok(())
        }

        pub async fn install(&self, core: &Core) -> Result<()> {
            let (update, data) = (self.update.clone(), self.data.clone());
            let Some(data) = data else { bail!("обновление не скачано") };
            // В Windows процесс завершается внутри `install`, а перезапускает его установщик.
            tokio::task::spawn_blocking(move || update.install(data)).await??;
            core.app()?.restart();
        }
    }
}

#[cfg(target_os = "android")]
mod platform {
    use tgd_calls::platform as phone;

    use super::*;

    const MANIFEST: &str =
        "https://github.com/BooperFlow/TgDisco/releases/latest/download/latest.json";
    const RELEASES: &str = "https://github.com/BooperFlow/TgDisco/releases/download/";

    pub struct Found {
        version: String,
        url: String,
        file: Option<String>,
    }

    /// Полсотни мегабайт на мобильном интернете — только по просьбе.
    pub async fn may_download() -> bool {
        !phone::is_metered().await.unwrap_or(true)
    }

    pub async fn find(_: &Core) -> Result<Option<Found>> {
        let manifest =
            phone::fetch_text(MANIFEST.into()).await.context("Не удалось проверить обновления")?;
        let manifest: serde_json::Value = serde_json::from_str(&manifest)?;
        let version = manifest["version"].as_str().context("в описании релиза нет версии")?;
        if !tgd_shared::is_newer(version, env!("CARGO_PKG_VERSION")) {
            return Ok(None);
        }
        let platform = format!("android-{}", std::env::consts::ARCH);
        let url = manifest["platforms"][&platform]["url"]
            .as_str()
            .with_context(|| format!("в релизе нет сборки {platform}"))?;
        if !url.starts_with(RELEASES) {
            bail!("обновление ведёт на чужой адрес");
        }
        Ok(Some(Found { version: version.into(), url: url.into(), file: None }))
    }

    impl Found {
        pub fn version(&self) -> &str {
            &self.version
        }

        pub fn downloaded(&self) -> bool {
            self.file.is_some()
        }

        pub async fn download(&mut self) -> Result<()> {
            self.file = Some(phone::download_update(self.url.clone()).await?);
            Ok(())
        }

        pub async fn install(&self, _: &Core) -> Result<()> {
            let file = self.file.clone().context("обновление не скачано")?;
            phone::install_update(file).await
        }
    }
}
