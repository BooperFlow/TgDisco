//! Telegram как бэкенд: группы превращаются в серверы, темы — в каналы, видеочаты — в голосовые.

mod auth;
mod calls;
mod chats;
mod directory;
mod error;
mod groups;
mod markup;
mod media;
mod notify;
mod phone;
mod presence;
mod profiles;
mod proxy;
mod rooms;
mod security;
mod stickers;
mod updates;

use std::collections::HashSet;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicI64;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use grammers_client::Client;
use grammers_mtsender::{AutoSleep, ConnectionParams, SenderPool};
use grammers_session::Session;
use grammers_session::storages::SqliteSession;
use grammers_session::types::{PeerId, PeerKind, PeerRef};
use grammers_tl_types as tl;
use parking_lot::{Mutex, RwLock};
use tgd_shared::{AppEvent, ProxySettings};
use tokio::sync::watch;

pub use auth::{ApiCredentials, QrStep};
pub use calls::{CallHandle, CallParticipant, JoinedCall, RemoteVideo, StreamPart};
pub use chats::preview;
pub use error::{explain, is_refusal};
pub use markup::parse as parse_markup;
pub use notify::Attention;
pub use phone::{HangUp, PhoneHandle, PhoneSignal};
pub use updates::CallSignal;

/// Куда уходят новости: интерфейсу и голосовому контроллеру.
pub struct Listeners {
    pub app: Box<dyn Fn(AppEvent) + Send + Sync>,
    pub call: Box<dyn Fn(CallSignal) + Send + Sync>,
}

pub struct Telegram {
    client: Client,
    session: Arc<SqliteSession>,
    api: ApiCredentials,
    data_dir: PathBuf,
    cache_dir: PathBuf,
    directory: directory::Directory,
    rooms: rooms::RoomBook,
    login: tokio::sync::Mutex<auth::LoginProgress>,
    call_cache: Mutex<calls::CallCache>,
    rules: notify::Rules,
    link: updates::Link,
    /// Приложение перед глазами.
    visible: watch::Sender<bool>,
    /// На сколько часы Telegram расходятся с нашими, секунды.
    clock_shift: AtomicI64,
    /// Чаты, которые уже есть в списке интерфейса.
    listed: RwLock<HashSet<i64>>,
    stickers: stickers::Shelf,
    /// Десятки аватаров сразу Telegram отклоняет, поэтому загрузки ждут очереди.
    downloads: tokio::sync::Semaphore,
    streams: media::Streams,
    listeners: Arc<Listeners>,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

impl Telegram {
    /// Открывает сохранённую сессию и подключается. Войти, возможно, ещё предстоит.
    pub async fn connect(
        api: ApiCredentials,
        data_dir: &Path,
        cache_dir: &Path,
        listeners: Listeners,
        proxy: Option<&ProxySettings>,
    ) -> Result<Arc<Self>> {
        create_private_dir(data_dir)?;
        std::fs::create_dir_all(cache_dir)?;
        let session = Arc::new(
            SqliteSession::open(data_dir.join("telegram.session"))
                .await
                .context("не удалось открыть файл сессии")?,
        );
        let patience = AutoSleep {
            tries: NonZeroU32::new(5).expect("не ноль"),
            threshold: Duration::from_secs(30),
            io_errors_as_flood_of: Some(Duration::from_secs(1)),
        };
        let proxy_url = match proxy {
            Some(proxy) => Some(proxy::address(proxy).await?),
            None => None,
        };
        let params = ConnectionParams {
            proxy_url,
            retry_policy: Box::new(patience),
            device_model: format!("TgDisco ({})", std::env::consts::OS),
            app_version: env!("CARGO_PKG_VERSION").into(),
            lang_code: "ru".into(),
            ..Default::default()
        };
        let SenderPool { runner, handle, updates } =
            SenderPool::with_configuration(session.clone(), api.id, params);
        let (link, updates) = updates::Link::new(handle.thin.clone(), updates);
        let client = Client::new(handle);
        let runner = tokio::spawn(async move {
            runner.run().await;
        });

        let telegram = Arc::new(Self {
            client,
            session,
            api,
            rooms: rooms::RoomBook::load(data_dir.join("rooms.json")),
            data_dir: data_dir.into(),
            cache_dir: cache_dir.into(),
            directory: Default::default(),
            login: Default::default(),
            call_cache: Default::default(),
            rules: Default::default(),
            link,
            visible: watch::Sender::new(false),
            clock_shift: AtomicI64::new(0),
            listed: Default::default(),
            stickers: Default::default(),
            downloads: tokio::sync::Semaphore::new(3),
            streams: Default::default(),
            listeners: Arc::new(listeners),
            tasks: Mutex::new(vec![runner]),
        });
        telegram.listen(updates);
        telegram.tasks.lock().push(presence::start(&telegram));
        Ok(telegram)
    }

    /// Рвёт соединение, оставляя сессию на диске.
    pub fn disconnect(&self) {
        self.client.disconnect();
        self.tasks.lock().drain(..).for_each(|task| task.abort());
    }

    /// Выходит из аккаунта и стирает всё, что было сохранено на устройстве.
    pub async fn log_out(&self) -> Result<()> {
        self.client.sign_out().await?;
        self.disconnect();
        for name in
            ["telegram.session", "telegram.session-wal", "telegram.session-shm", "rooms.json"]
        {
            let _ = std::fs::remove_file(self.data_dir.join(name));
        }
        let _ = std::fs::remove_dir_all(&self.cache_dir);
        Ok(())
    }

    fn emit(&self, event: AppEvent) {
        (self.listeners.app)(event);
    }

    async fn peer(&self, id: i64) -> Result<PeerRef> {
        let peer = PeerId::from_bot_api_dialog_id(id).context("неверный идентификатор чата")?;
        self.session.peer_ref(peer).await?.context("чат не найден — обновите список серверов")
    }

    async fn input_peer(&self, id: i64) -> Result<tl::enums::InputPeer> {
        Ok(self.peer(id).await?.into())
    }

    async fn input_channel(&self, id: i64) -> Result<tl::enums::InputChannel> {
        let peer = self.peer(id).await?;
        if peer.id.kind() != PeerKind::Channel {
            bail!("это обычная группа, а нужна супергруппа");
        }
        Ok(peer.into())
    }
}

impl Drop for Telegram {
    fn drop(&mut self) {
        self.disconnect();
    }
}

/// Папка с ключом авторизации: чужим пользователям системы доступ закрыт.
fn create_private_dir(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Идентификатор чата в едином для приложения виде (как в Bot API).
pub(crate) fn dialog_id(peer: impl Into<PeerId>) -> i64 {
    peer.into().bot_api_dialog_id_unchecked()
}

pub(crate) fn random_id() -> i64 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new().build_hasher().finish() as i64
}
