//! Загруженные файлы: сколько занимают, что и когда удалять.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::Result;
use tgd_shared::{CacheUsage, StorageSettings};

use crate::core::Core;

const DAY: u64 = 24 * 60 * 60;

enum Kind {
    Media,
    Avatar,
    Sticker,
}

struct Entry {
    path: PathBuf,
    kind: Kind,
    size: u64,
    changed: SystemTime,
}

/// Только наши файлы: в той же папке система держит и кэш встроенного браузера.
fn kind(name: &str) -> Option<Kind> {
    Some(match name.split_once('_')?.0 {
        "msg" | "frame" => Kind::Media,
        "avatar" => Kind::Avatar,
        "sticker" => Kind::Sticker,
        _ => return None,
    })
}

fn entries(folder: &Path) -> Vec<Entry> {
    let Ok(files) = std::fs::read_dir(folder) else { return Vec::new() };
    files
        .flatten()
        .filter_map(|file| {
            let kind = kind(file.file_name().to_str()?)?;
            let facts = file.metadata().ok().filter(|facts| facts.is_file())?;
            let changed = facts.modified().ok()?;
            Some(Entry { path: file.path(), kind, size: facts.len(), changed })
        })
        .collect()
}

pub fn usage(folder: &Path) -> CacheUsage {
    let mut usage = CacheUsage::default();
    for entry in entries(folder) {
        *match entry.kind {
            Kind::Media => &mut usage.media,
            Kind::Avatar => &mut usage.avatars,
            Kind::Sticker => &mut usage.stickers,
        } += entry.size;
    }
    usage
}

pub fn clear(folder: &Path) -> Result<()> {
    for entry in entries(folder) {
        std::fs::remove_file(entry.path)?;
    }
    Ok(())
}

/// Удаляет слишком старое, а потом самое старое, пока не уложимся в предел.
pub fn sweep(folder: &Path, settings: &StorageSettings, now: SystemTime) {
    let mut entries = entries(folder);
    entries.sort_by_key(|entry| entry.changed);
    let limit = match settings.limit_mb {
        0 => u64::MAX,
        megabytes => u64::from(megabytes) * 1024 * 1024,
    };
    let oldest = match settings.keep_days {
        0 => None,
        days => now.checked_sub(Duration::from_secs(u64::from(days) * DAY)),
    };
    let mut total: u64 = entries.iter().map(|entry| entry.size).sum();
    for entry in entries {
        let expired = oldest.is_some_and(|oldest| entry.changed < oldest);
        if !expired && total <= limit {
            break;
        }
        match std::fs::remove_file(&entry.path) {
            Ok(()) => total -= entry.size,
            Err(error) => tracing::warn!("очистка памяти: {error}"),
        }
    }
}

/// Прибирается вскоре после запуска и потом несколько раз в день.
pub fn watch(core: &std::sync::Arc<Core>) {
    let core = std::sync::Arc::downgrade(core);
    tauri::async_runtime::spawn(async move {
        let mut wait = Duration::from_secs(30);
        loop {
            tokio::time::sleep(wait).await;
            wait = Duration::from_secs(6 * 60 * 60);
            let Some(core) = core.upgrade() else { return };
            core.sweep_storage().await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str, files: &[(&str, usize, u64)]) -> (PathBuf, SystemTime) {
        let folder =
            std::env::temp_dir().join(format!("tgdisco-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let now = SystemTime::now();
        for (file, size, days) in files {
            let path = folder.join(file);
            std::fs::write(&path, vec![0; *size]).unwrap();
            let file = std::fs::File::options().write(true).open(path).unwrap();
            file.set_modified(now - Duration::from_secs(days * DAY)).unwrap();
        }
        (folder, now)
    }

    fn left(folder: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        std::fs::remove_dir_all(folder).unwrap();
        names
    }

    #[test]
    fn only_our_files_are_counted_and_cleared() {
        let files =
            [("msg_1_2", 10, 0), ("frame_1_2", 5, 0), ("avatar_1_2", 3, 0), ("index-dir", 7, 90)];
        let (folder, _) = folder("clear", &files);
        assert_eq!(usage(&folder), CacheUsage { media: 15, avatars: 3, stickers: 0 });
        clear(&folder).unwrap();
        assert_eq!(left(&folder), ["index-dir"]);
    }

    #[test]
    fn old_files_go_first() {
        let megabyte = 1024 * 1024;
        let files = [
            ("msg_1_1", 10, 40),
            ("msg_1_2", megabyte, 3),
            ("msg_1_3", megabyte, 2),
            ("other", 10, 90),
        ];
        let (folder, now) = folder("sweep", &files);
        let mut settings =
            StorageSettings { keep_days: 30, limit_mb: 0, ..StorageSettings::default() };
        sweep(&folder, &settings, now);
        assert_eq!(usage(&folder).media, 2 * megabyte as u64, "просроченное удалено");
        settings.limit_mb = 1;
        sweep(&folder, &settings, now);
        assert_eq!(left(&folder), ["msg_1_3", "other"], "остаётся самое свежее");
    }
}
