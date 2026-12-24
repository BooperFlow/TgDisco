//! Файлы запрашиваются по текстовым ключам, чтобы интерфейс не знал о внутренностях Telegram.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use grammers_client::media::{ChatPhoto, Downloadable, Media};
use grammers_tl_types as tl;

use crate::Telegram;

/// Больше этого в память интерфейса не грузим — только сохранение на диск.
const PREVIEW_LIMIT: usize = 64 * 1024 * 1024;

#[derive(Debug, PartialEq)]
enum Key {
    Avatar {
        peer: i64,
        photo: i64,
    },
    Message {
        chat: i64,
        id: i32,
    },
    /// Кадр видео из сообщения.
    Frame {
        chat: i64,
        id: i32,
    },
    /// Неподвижная картинка стикера для панели.
    Sticker {
        id: i64,
    },
}

impl Key {
    fn parse(key: &str) -> Option<Self> {
        let mut parts = key.split(':');
        let key = match (parts.next()?, parts.next()?, parts.next()?) {
            ("avatar", peer, photo) => {
                Self::Avatar { peer: peer.parse().ok()?, photo: photo.parse().ok()? }
            }
            ("msg", chat, id) => Self::Message { chat: chat.parse().ok()?, id: id.parse().ok()? },
            ("frame", chat, id) => Self::Frame { chat: chat.parse().ok()?, id: id.parse().ok()? },
            ("sticker", id, "preview") => Self::Sticker { id: id.parse().ok()? },
            _ => return None,
        };
        parts.next().is_none().then_some(key)
    }

    /// Имя собирается из уже разобранных чисел, поэтому увести запись из папки кэша нельзя.
    fn file_name(&self) -> String {
        match self {
            Self::Avatar { peer, photo } => format!("avatar_{peer}_{photo}"),
            Self::Message { chat, id } => format!("msg_{chat}_{id}"),
            Self::Frame { chat, id } => format!("frame_{chat}_{id}"),
            Self::Sticker { id } => format!("sticker_{id}"),
        }
    }
}

pub(crate) fn frame_key(chat: i64, id: i32) -> String {
    format!("frame:{chat}:{id}")
}

pub(crate) fn message_key(chat: i64, id: i32) -> String {
    format!("msg:{chat}:{id}")
}

impl Telegram {
    /// Содержимое файла; повторные запросы обслуживает кэш на диске.
    pub async fn media(&self, key: &str) -> Result<Vec<u8>> {
        let key = Key::parse(key).context("неверный ключ файла")?;
        let path = self.cache_dir.join(key.file_name());
        if let Ok(data) = tokio::fs::read(&path).await {
            return Ok(data);
        }
        let _turn = self.downloads.acquire().await?;
        // Пока ждали очереди, этот же файл мог скачать другой запрос.
        if let Ok(data) = tokio::fs::read(&path).await {
            return Ok(data);
        }
        let data = match key {
            Key::Avatar { peer, photo } => {
                let location = tl::types::InputPeerPhotoFileLocation {
                    big: false,
                    peer: self.input_peer(peer).await?,
                    photo_id: photo,
                };
                self.download(&ChatPhoto { raw: location.into() }).await?
            }
            Key::Message { chat, id } => {
                let media = self.message_media(chat, id).await?;
                if media.size().is_some_and(|size| size > PREVIEW_LIMIT) {
                    bail!("Файл слишком большой для просмотра — сохраните его");
                }
                self.download(&media).await?
            }
            Key::Frame { chat, id } => {
                let Media::Document(media) = self.message_media(chat, id).await? else {
                    bail!("у этого вложения нет кадра");
                };
                let Some(tl::enums::Document::Document(document)) = media.raw.document else {
                    bail!("видео удалено");
                };
                let size = crate::stickers::preview_size(&document, 480).context("кадра нет")?;
                self.download(&thumbnail(document, size)).await?
            }
            Key::Sticker { id } => {
                let document = self.stickers.document(id)?;
                let size = crate::stickers::preview_size(&document, 128).unwrap_or_default();
                self.download(&thumbnail(document, size)).await?
            }
        };
        if let Err(error) = tokio::fs::write(&path, &data).await {
            tracing::warn!("кэш файлов: {error}");
        }
        Ok(data)
    }

    /// Файл с аватаром человека или группы — его показывает система, а не интерфейс.
    pub async fn avatar_file(&self, id: i64) -> Option<PathBuf> {
        let key = self.directory.get(id).avatar?;
        self.media(&key).await.ok()?;
        Some(self.cache_dir.join(Key::parse(&key)?.file_name()))
    }

    /// Сохраняет вложение в папку, не затирая одноимённые файлы.
    pub async fn save_media(&self, key: &str, name: &str, folder: PathBuf) -> Result<PathBuf> {
        let Some(Key::Message { chat, id }) = Key::parse(key) else {
            bail!("сохранить можно только вложение");
        };
        let media = self.message_media(chat, id).await?;
        tokio::fs::create_dir_all(&folder).await?;
        let path = free_path(folder, name);
        self.client.download_media(&media, &path).await?;
        Ok(path)
    }

    async fn message_media(&self, chat: i64, id: i32) -> Result<Media> {
        let peer = self.peer(chat).await?;
        let message = self.client.get_messages_by_id(peer, &[id]).await?.pop().flatten();
        message.and_then(|m| m.media()).context("вложение удалено")
    }

    async fn download<D: Downloadable>(&self, file: &D) -> Result<Vec<u8>> {
        let mut data = Vec::new();
        let mut chunks = self.client.iter_download(file);
        while let Some(chunk) = chunks.next().await? {
            data.extend(chunk);
            if data.len() > PREVIEW_LIMIT {
                bail!("файл больше заявленного размера");
            }
        }
        Ok(data)
    }
}

fn thumbnail(document: tl::types::Document, thumb_size: String) -> ChatPhoto {
    let location = tl::types::InputDocumentFileLocation {
        id: document.id,
        access_hash: document.access_hash,
        file_reference: document.file_reference,
        thumb_size,
    };
    ChatPhoto { raw: location.into() }
}

/// Имя файла приходит от собеседника — оставляем только безобидную последнюю часть.
fn free_path(folder: PathBuf, name: &str) -> PathBuf {
    let cleaned: String = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_control() || r#"<>:"|?*"#.contains(c) { '_' } else { c })
        .take(120)
        .collect();
    let cleaned = cleaned.trim_matches(['.', ' ']);
    let cleaned = if cleaned.is_empty() { "файл" } else { cleaned };
    let (stem, extension) = match cleaned.rsplit_once('.') {
        Some((stem, extension)) => (stem, format!(".{extension}")),
        None => (cleaned, String::new()),
    };
    (0..)
        .map(|n| {
            let suffix = if n == 0 { String::new() } else { format!(" ({n})") };
            folder.join(format!("{stem}{suffix}{extension}"))
        })
        .find(|path| !path.exists())
        .expect("свободное имя найдётся всегда")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_reject_garbage_and_path_tricks() {
        assert_eq!(Key::parse("msg:-1001:7"), Some(Key::Message { chat: -1001, id: 7 }));
        assert_eq!(Key::parse("frame:-1001:7"), Some(Key::Frame { chat: -1001, id: 7 }));
        assert_eq!(Key::parse("avatar:5:9"), Some(Key::Avatar { peer: 5, photo: 9 }));
        for bad in ["", "msg:1", "msg:../../x:1", "avatar:1:2:3", "file:1:2"] {
            assert_eq!(Key::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn saved_names_stay_inside_the_folder() {
        let folder = std::env::temp_dir().join("tgdisco-нет-такой-папки");
        for (name, expected) in [
            ("../../.bashrc", "bashrc"),
            (r"C:\Windows\evil.exe", "evil.exe"),
            ("a<b>.txt", "a_b_.txt"),
            ("..", "файл"),
            ("", "файл"),
        ] {
            assert_eq!(free_path(folder.clone(), name), folder.join(expected), "{name}");
        }
    }
}
