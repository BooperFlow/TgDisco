//! Плагины: установка, выдача файлов изолированному фрейму и проверка прав на вызовы.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use serde_json::Value;
use tauri::http::{Response, StatusCode, header};
use tgd_shared::{Permission, PluginGrant, PluginInfo, PluginManifest, Settings};

use crate::store::write_private;

const MAX_ARCHIVE: usize = 10 * 1024 * 1024;
const MAX_UNPACKED: u64 = 40 * 1024 * 1024;
const MAX_FILES: usize = 500;
const MAX_STORAGE: usize = 256 * 1024;
/// Больше сообщений в минуту плагин не отправит: за спам Telegram блокирует аккаунт.
const MESSAGES_PER_MINUTE: usize = 15;

pub struct Plugins {
    folder: PathBuf,
    storage: PathBuf,
    /// Одновременные записи в хранилище иначе затирали бы друг друга.
    storage_lock: Mutex<()>,
    sent: Mutex<HashMap<String, VecDeque<Instant>>>,
}

impl Plugins {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            folder: data_dir.join("plugins"),
            storage: data_dir.join("plugin-data"),
            storage_lock: Mutex::default(),
            sent: Mutex::default(),
        }
    }

    pub fn folder(&self) -> Result<&Path> {
        std::fs::create_dir_all(&self.folder)?;
        Ok(&self.folder)
    }

    pub fn manifest(&self, id: &str) -> Result<PluginManifest> {
        if !is_id(id) {
            bail!("Неверный идентификатор плагина");
        }
        let data = std::fs::read(self.folder.join(id).join("plugin.json"))
            .context("У плагина нет plugin.json")?;
        let manifest = parse_manifest(&data)?;
        if manifest.id != id {
            bail!("Папка плагина называется не так, как его id");
        }
        Ok(manifest)
    }

    pub fn list(&self, settings: &Settings) -> Vec<PluginInfo> {
        let mut ids: Vec<String> = std::fs::read_dir(&self.folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| is_id(name))
            .collect();
        ids.sort();
        ids.iter()
            .filter_map(|id| match self.manifest(id) {
                Ok(manifest) => Some(manifest),
                Err(error) => {
                    tracing::warn!("плагин {id}: {error:#}");
                    None
                }
            })
            .map(|manifest| {
                let grant = settings.plugins.get(&manifest.id);
                let enabled = grant.is_some_and(|g| g.covers(&manifest));
                let style = manifest.style.as_ref().filter(|_| enabled);
                let style = style.and_then(|path| {
                    std::fs::read_to_string(self.folder.join(&manifest.id).join(path)).ok()
                });
                PluginInfo { enabled, needs_approval: grant.is_some() && !enabled, style, manifest }
            })
            .collect()
    }

    /// Ставит плагин из zip-архива. Новый плагин выключен, пока пользователь не увидит его права.
    pub fn install(&self, archive: &[u8]) -> Result<PluginManifest> {
        if archive.len() > MAX_ARCHIVE {
            bail!("Архив плагина больше 10 МБ");
        }
        let mut zip = zip::ZipArchive::new(Cursor::new(archive)).context("Это не zip-архив")?;
        if zip.len() > MAX_FILES {
            bail!("В архиве слишком много файлов");
        }
        let mut files: BTreeMap<PathBuf, Vec<u8>> = BTreeMap::new();
        let mut left = MAX_UNPACKED;
        for index in 0..zip.len() {
            let mut file = zip.by_index(index)?;
            // Пути вида `../../.bashrc` выводят за пределы папки плагина.
            let path = file.enclosed_name().context("В архиве есть опасный путь")?;
            if file.is_dir() {
                continue;
            }
            let mut data = Vec::new();
            // Размер из заголовка может врать, поэтому считаем распакованное сами.
            (&mut file).take(left + 1).read_to_end(&mut data)?;
            left = left.checked_sub(data.len() as u64).context("Архив распаковывается в 40+ МБ")?;
            files.insert(path, data);
        }

        // Архивы с GitHub кладут всё в одну папку верхнего уровня.
        let root = files
            .keys()
            .filter(|path| path.file_name().is_some_and(|name| name == "plugin.json"))
            .min_by_key(|path| path.components().count())
            .and_then(|path| path.parent())
            .context("В архиве нет plugin.json")?
            .to_path_buf();
        let manifest = parse_manifest(&files[&root.join("plugin.json")])?;
        for path in manifest.main.iter().chain(&manifest.style) {
            if !files.contains_key(&root.join(path)) {
                bail!("В архиве нет файла {path}");
            }
        }

        let staging = self.folder()?.join(format!(".new-{}", manifest.id));
        let _ = std::fs::remove_dir_all(&staging);
        for (path, data) in &files {
            let Ok(path) = path.strip_prefix(&root) else { continue };
            let target = staging.join(path);
            std::fs::create_dir_all(target.parent().context("пустой путь")?)?;
            std::fs::write(target, data)?;
        }
        let target = self.folder.join(&manifest.id);
        if target.exists() {
            std::fs::remove_dir_all(&target)?;
        }
        std::fs::rename(&staging, &target)?;
        Ok(manifest)
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        if !is_id(id) {
            bail!("Неверный идентификатор плагина");
        }
        std::fs::remove_dir_all(self.folder.join(id))?;
        let _ = std::fs::remove_file(self.storage_path(id));
        Ok(())
    }

    /// Отвечает на `plugin://localhost/<id>/<файл>`.
    pub fn serve(&self, settings: &Settings, path: &str) -> Response<Vec<u8>> {
        let path = percent_encoding::percent_decode_str(path).decode_utf8_lossy();
        self.file(settings, &path).unwrap_or_else(|| {
            Response::builder().status(StatusCode::NOT_FOUND).body(Vec::new()).unwrap()
        })
    }

    fn file(&self, settings: &Settings, path: &str) -> Option<Response<Vec<u8>>> {
        let (id, file) = path.trim_start_matches('/').split_once('/')?;
        let manifest = self.manifest(id).ok()?;
        let grant = settings.plugins.get(id).filter(|g| g.covers(&manifest))?;
        let (mime, body) = match file {
            "" | "index.html" => ("text/html", page(manifest.main.as_deref()?).into_bytes()),
            "tgdisco-sdk.js" => ("text/javascript", include_bytes!("plugin_sdk.js").to_vec()),
            file if is_inner_path(file) => {
                let data = std::fs::read(self.folder.join(id).join(file)).ok()?;
                (mime_of(file), data)
            }
            _ => return None,
        };
        Response::builder()
            .header(header::CONTENT_TYPE, format!("{mime}; charset=utf-8"))
            .header(header::CONTENT_SECURITY_POLICY, policy(grant))
            .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
            .header(header::CACHE_CONTROL, "no-store")
            // У изолированного фрейма нет origin, и модули без этого не загрузятся.
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(body)
            .ok()
    }

    /// Разрешён ли плагину вызов прямо сейчас.
    pub fn check(&self, settings: &Settings, id: &str, method: &str) -> Result<()> {
        let manifest = self.manifest(id)?;
        let grant = settings
            .plugins
            .get(id)
            .filter(|grant| grant.covers(&manifest))
            .context("Плагин выключен")?;
        let needed = match method {
            "notice" | "storage.get" | "storage.set" => return Ok(()),
            "messages.send" => Permission::MessagesSend,
            "voice.set_muted" | "voice.set_deafened" | "voice.set_preset" => {
                Permission::VoiceControl
            }
            _ => bail!("Неизвестный вызов {method}"),
        };
        if !grant.permissions.contains(&needed) {
            bail!("Плагину не разрешено: {}", needed.description().to_lowercase());
        }
        if needed == Permission::MessagesSend {
            self.count_message(id)?;
        }
        Ok(())
    }

    fn count_message(&self, id: &str) -> Result<()> {
        let mut sent = self.sent.lock();
        let times = sent.entry(id.into()).or_default();
        times.retain(|time| time.elapsed() < Duration::from_secs(60));
        if times.len() >= MESSAGES_PER_MINUTE {
            bail!("Плагин отправляет сообщения слишком часто");
        }
        times.push_back(Instant::now());
        Ok(())
    }

    fn storage_path(&self, id: &str) -> PathBuf {
        self.storage.join(format!("{id}.json"))
    }

    fn stored(&self, id: &str) -> BTreeMap<String, Value> {
        std::fs::read(self.storage_path(id))
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default()
    }

    pub fn storage_get(&self, id: &str, key: &str) -> Value {
        let _guard = self.storage_lock.lock();
        self.stored(id).remove(key).unwrap_or(Value::Null)
    }

    pub fn storage_set(&self, id: &str, key: &str, value: Value) -> Result<()> {
        let _guard = self.storage_lock.lock();
        let mut values = self.stored(id);
        if value.is_null() {
            values.remove(key);
        } else {
            values.insert(key.into(), value);
        }
        let data = serde_json::to_vec(&values)?;
        if data.len() > MAX_STORAGE {
            bail!("Хранилище плагина переполнено: предел 256 КБ");
        }
        write_private(&self.storage_path(id), &data)
    }
}

fn page(main: &str) -> String {
    // Путь прошёл проверку в `parse_manifest`, кавычек и скобок в нём нет.
    format!(
        "<!doctype html><meta charset=utf-8><body>\
         <script src=\"tgdisco-sdk.js\"></script>\
         <script type=module src=\"{main}\"></script>"
    )
}

/// Плагину доступны только его файлы и хосты, которые разрешил пользователь.
fn policy(grant: &PluginGrant) -> String {
    let own = "plugin: http://plugin.localhost";
    let hosts: String = grant.hosts.iter().map(|host| format!(" https://{host}")).collect();
    let connect = if hosts.is_empty() { " 'none'" } else { &hosts };
    format!(
        "default-src 'none'; script-src {own}; style-src {own} 'unsafe-inline'; \
         img-src {own} data: blob:{hosts}; media-src {own} data: blob:{hosts}; font-src {own}; \
         connect-src{connect}; form-action 'none'; base-uri 'none'; sandbox allow-scripts"
    )
}

fn parse_manifest(data: &[u8]) -> Result<PluginManifest> {
    let manifest: PluginManifest =
        serde_json::from_slice(data).context("plugin.json не разобрать")?;
    if !is_id(&manifest.id) {
        bail!("id плагина — это строчные латинские буквы, цифры и дефис");
    }
    if manifest.name.trim().is_empty() || manifest.name.chars().count() > 60 {
        bail!("У плагина должно быть название до 60 символов");
    }
    if manifest.main.is_none() && manifest.style.is_none() {
        bail!("В plugin.json нет ни main, ни style");
    }
    if let Some(path) = manifest.main.iter().chain(&manifest.style).find(|p| !is_inner_path(p)) {
        bail!("Недопустимый путь {path}");
    }
    // Хост попадает в заголовок CSP: лишний символ там расширил бы права плагина.
    if let Some(host) = manifest.hosts.iter().find(|host| !is_host(host)) {
        bail!("Недопустимый хост {host}");
    }
    Ok(manifest)
}

fn is_id(id: &str) -> bool {
    (1..=40).contains(&id.len())
        && !id.starts_with('-')
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn is_host(host: &str) -> bool {
    host.len() <= 253
        && host.contains('.')
        && host.split('.').all(|label| {
            !label.is_empty() && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn is_inner_path(path: &str) -> bool {
    !path.is_empty()
        && path.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b))
        && Path::new(path).components().all(|part| matches!(part, Component::Normal(_)))
}

fn mime_of(file: &str) -> &'static str {
    match file.rsplit('.').next().unwrap_or_default() {
        "js" | "mjs" => "text/javascript",
        "css" => "text/css",
        "json" => "application/json",
        "wasm" => "application/wasm",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    const MANIFEST: &str = r#"{"id":"dice","name":"Кубик","version":"1.0","main":"main.js",
        "permissions":["voice.read"],"hosts":["api.example.com"]}"#;

    struct Sandbox(PathBuf, Plugins);

    impl Sandbox {
        fn new(name: &str) -> Self {
            let folder =
                std::env::temp_dir().join(format!("tgdisco-plugins-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            let plugins = Plugins::new(&folder);
            Self(folder, plugins)
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn archive(files: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, text) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn enabled(plugins: &Plugins, id: &str) -> Settings {
        let mut settings = Settings::default();
        let grant = PluginGrant::for_manifest(&plugins.manifest(id).unwrap());
        settings.plugins.insert(id.into(), grant);
        settings
    }

    #[test]
    fn installs_disabled_and_serves_only_after_approval() {
        let sandbox = Sandbox::new("serve");
        let plugins = &sandbox.1;
        let zip = archive(&[("repo-main/plugin.json", MANIFEST), ("repo-main/main.js", "1")]);
        assert_eq!(plugins.install(&zip).unwrap().id, "dice");

        let off = Settings::default();
        assert!(!plugins.list(&off)[0].enabled);
        assert_eq!(plugins.serve(&off, "/dice/").status(), 404);
        assert!(plugins.check(&off, "dice", "notice").is_err());

        let on = enabled(plugins, "dice");
        assert!(plugins.list(&on)[0].enabled);
        let page = plugins.serve(&on, "/dice/");
        assert_eq!(page.status(), 200);
        let csp = page.headers()[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
        assert!(csp.contains("connect-src https://api.example.com;"), "{csp}");
        assert!(csp.contains("default-src 'none'"));
        assert_eq!(plugins.serve(&on, "/dice/main.js").body(), b"1");
        for outside in ["/dice/../../settings.json", "/dice/%2e%2e/%2e%2e/x", "/dice//etc/passwd"] {
            assert_eq!(plugins.serve(&on, outside).status(), 404, "{outside}");
        }
    }

    #[test]
    fn update_asking_for_more_is_turned_off_until_approved() {
        let sandbox = Sandbox::new("update");
        let plugins = &sandbox.1;
        plugins.install(&archive(&[("plugin.json", MANIFEST), ("main.js", "1")])).unwrap();
        let settings = enabled(plugins, "dice");
        let greedy = MANIFEST.replace(r#""voice.read""#, r#""voice.read","messages.read""#);
        plugins.install(&archive(&[("plugin.json", &greedy), ("main.js", "2")])).unwrap();
        let info = &plugins.list(&settings)[0];
        assert!(!info.enabled && info.needs_approval);
        assert_eq!(plugins.serve(&settings, "/dice/main.js").status(), 404);
    }

    #[test]
    fn hostile_archives_are_rejected() {
        let sandbox = Sandbox::new("hostile");
        let plugins = &sandbox.1;
        let bad_id = MANIFEST.replace("dice", "../dice");
        let bad_host = MANIFEST.replace("api.example.com", "a.com; script-src *");
        let bad_main = MANIFEST.replace("main.js", "../main.js");
        let cases = [
            archive(&[("plugin.json", MANIFEST), ("main.js", ""), ("../../evil", "x")]),
            archive(&[("plugin.json", &bad_id), ("main.js", "")]),
            archive(&[("plugin.json", &bad_host), ("main.js", "")]),
            archive(&[("plugin.json", &bad_main), ("main.js", "")]),
            archive(&[("plugin.json", MANIFEST)]),
            archive(&[("readme.md", "")]),
            b"not a zip".to_vec(),
        ];
        for (index, zip) in cases.iter().enumerate() {
            assert!(plugins.install(zip).is_err(), "случай {index}");
        }
        assert!(plugins.list(&Settings::default()).is_empty());
    }

    #[test]
    fn calls_need_permission_and_messages_are_limited() {
        let sandbox = Sandbox::new("calls");
        let plugins = &sandbox.1;
        plugins.install(&archive(&[("plugin.json", MANIFEST), ("main.js", "")])).unwrap();
        let mut settings = enabled(plugins, "dice");
        assert!(plugins.check(&settings, "dice", "notice").is_ok());
        for denied in ["messages.send", "voice.set_muted", "shell.run"] {
            assert!(plugins.check(&settings, "dice", denied).is_err(), "{denied}");
        }
        settings.plugins.get_mut("dice").unwrap().permissions.push(Permission::MessagesSend);
        for _ in 0..MESSAGES_PER_MINUTE {
            plugins.check(&settings, "dice", "messages.send").unwrap();
        }
        assert!(plugins.check(&settings, "dice", "messages.send").is_err());
    }

    #[test]
    fn storage_is_separate_and_bounded() {
        let sandbox = Sandbox::new("storage");
        let plugins = &sandbox.1;
        plugins.storage_set("a", "k", Value::from(5)).unwrap();
        assert_eq!(plugins.storage_get("a", "k"), Value::from(5));
        assert_eq!(plugins.storage_get("b", "k"), Value::Null);
        assert!(plugins.storage_set("a", "big", Value::from("x".repeat(MAX_STORAGE))).is_err());
        assert_eq!(plugins.storage_get("a", "k"), Value::from(5));
        plugins.storage_set("a", "k", Value::Null).unwrap();
        assert_eq!(plugins.storage_get("a", "k"), Value::Null);
    }
}
