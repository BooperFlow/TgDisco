//! Файлы настроек и ключей в папке приложения.

use std::path::{Path, PathBuf};

use anyhow::Result;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tgd_shared::{Overview, Seen, Settings, User};
use tgd_telegram::ApiCredentials;

pub struct Store {
    folder: PathBuf,
    settings: Mutex<Settings>,
}

impl Store {
    pub fn open(folder: PathBuf) -> Self {
        let settings = std::fs::read(folder.join("settings.json"))
            .ok()
            .and_then(|data| match serde_json::from_slice(&data) {
                Ok(settings) => Some(settings),
                Err(error) => {
                    tracing::warn!("настройки не прочитаны, берём стандартные: {error}");
                    None
                }
            })
            .unwrap_or_default();
        Self { folder, settings: Mutex::new(settings) }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn settings(&self) -> Settings {
        self.settings.lock().clone()
    }

    /// Меняет настройки и сохраняет их; возвращает новое состояние.
    pub fn update(&self, change: impl FnOnce(&mut Settings)) -> Result<Settings> {
        let mut settings = self.settings.lock();
        change(&mut settings);
        write_private(&self.folder.join("settings.json"), &serde_json::to_vec_pretty(&*settings)?)?;
        Ok(settings.clone())
    }

    /// Ключи: введённые пользователем важнее вшитых в личную сборку.
    pub fn api(&self) -> Option<ApiCredentials> {
        std::fs::read(self.api_path())
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .or_else(builtin_api)
    }

    pub fn save_api(&self, api: &ApiCredentials) -> Result<()> {
        write_private(&self.api_path(), &serde_json::to_vec(api)?)
    }

    pub fn forget_api(&self) {
        let _ = std::fs::remove_file(self.api_path());
    }

    fn api_path(&self) -> PathBuf {
        self.folder.join("api.json")
    }

    /// Список чатов с прошлого раза, если он принадлежит этому человеку.
    pub fn chats(&self, owner: i64) -> Option<Overview> {
        self.known().filter(|known| known.owner == owner).map(|known| known.overview)
    }

    /// Кто пользовался приложением в прошлый раз и какие у него были чаты.
    pub fn last_time(&self) -> Option<(User, Overview)> {
        let known = self.known()?;
        Some((known.me.filter(|me| me.id == known.owner)?, known.overview))
    }

    fn known(&self) -> Option<KnownChats> {
        serde_json::from_slice(&std::fs::read(self.chats_path()).ok()?).ok()
    }

    pub fn save_chats(&self, me: &User, overview: &Overview) -> Result<()> {
        let mut overview = overview.clone();
        // Это верно считаные минуты, а показанное завтра обмануло бы.
        overview.servers.iter_mut().for_each(|server| server.call_active = false);
        for direct in &mut overview.directs {
            if direct.user.online() {
                direct.user.seen = Seen::Recently;
            }
        }
        let me = User { seen: Seen::Hidden, ..me.clone() };
        let data = serde_json::to_vec(&KnownChats { owner: me.id, me: Some(me), overview })?;
        // Список перечитывают часто, а меняется он не всегда: память телефона бережём.
        if std::fs::read(self.chats_path()).is_ok_and(|old| old == data) {
            return Ok(());
        }
        write_private(&self.chats_path(), &data)
    }

    pub fn forget_chats(&self) {
        let _ = std::fs::remove_file(self.chats_path());
    }

    fn chats_path(&self) -> PathBuf {
        self.folder.join("chats.json")
    }
}

#[derive(Serialize, Deserialize)]
struct KnownChats {
    owner: i64,
    #[serde(default)]
    me: Option<User>,
    overview: Overview,
}

pub fn builtin_api() -> Option<ApiCredentials> {
    let (id, hash) = (option_env!("TGDISCO_API_ID")?, option_env!("TGDISCO_API_HASH")?);
    ApiCredentials::parse(id, hash).ok()
}

/// Пишет через временный файл, чтобы сбой питания не оставил половину, и закрывает от чужих.
pub fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let temporary = path.with_extension("tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    std::io::Write::write_all(&mut options.open(&temporary)?, data)?;
    std::fs::rename(&temporary, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chats_are_shown_only_to_their_owner() {
        let folder = std::env::temp_dir().join(format!("tgdisco-chats-{}", std::process::id()));
        let store = Store::open(folder.clone());
        assert_eq!(store.chats(1), None);
        let server = tgd_shared::Server {
            id: -1001,
            title: "Вечерние катки".into(),
            avatar: None,
            unread: 4,
            mentions: 0,
            forum: true,
            can_manage: true,
            call_active: true,
            muted: false,
            archived: false,
            last_id: 7,
        };
        let me = User {
            id: 1,
            name: "Аня".into(),
            username: None,
            seen: Seen::Online,
            bot: false,
            avatar: None,
        };
        let overview = Overview { servers: vec![server], directs: Vec::new() };
        store.save_chats(&me, &overview).unwrap();

        let known = Store::open(folder.clone()).chats(1).unwrap();
        assert_eq!((known.servers[0].unread, known.servers[0].call_active), (4, false));
        assert_eq!(store.chats(2), None, "другому аккаунту список не показываем");
        let (owner, _) = store.last_time().unwrap();
        assert_eq!((owner.id, owner.online()), (1, false));
        // Прежние версии не записывали, кто владелец: тогда ждём ответа Telegram.
        let old = r#"{"owner":1,"overview":{"servers":[],"directs":[]}}"#;
        std::fs::write(folder.join("chats.json"), old).unwrap();
        assert!(store.last_time().is_none() && store.chats(1).is_some());
        store.save_chats(&me, &overview).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(folder.join("chats.json")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        store.forget_chats();
        assert_eq!(store.chats(1), None);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn settings_survive_restart_and_stay_private() {
        let folder = std::env::temp_dir().join(format!("tgdisco-store-{}", std::process::id()));
        let store = Store::open(folder.clone());
        assert_eq!(store.settings(), Settings::default());
        store.update(|s| s.overlay.enabled = true).unwrap();
        store
            .update(|s| {
                s.user_volumes.insert(42, 0.5);
            })
            .unwrap();
        let hash = "0123456789abcdef0123456789abcdef";
        store.save_api(&ApiCredentials::parse("1", hash).unwrap()).unwrap();

        let reopened = Store::open(folder.clone());
        assert!(reopened.settings().overlay.enabled);
        assert_eq!(reopened.settings().user_volumes[&42], 0.5);
        assert_eq!(reopened.api().unwrap().hash, hash);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(folder.join("api.json")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::write(folder.join("settings.json"), "{битый").unwrap();
        assert_eq!(Store::open(folder.clone()).settings(), Settings::default());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
