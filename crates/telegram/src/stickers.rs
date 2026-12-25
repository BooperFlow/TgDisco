//! Наборы стикеров и отправка.

use std::collections::HashMap;

use anyhow::{Context, Result};
use grammers_client::message::InputMessage;
use grammers_tl_types as tl;
use parking_lot::Mutex;
use tgd_shared::{CustomEmoji, Message, Sticker, StickerSet};

use crate::Telegram;

pub const RECENT: &str = "recent";
pub const FAVORITE: &str = "favorite";

/// Стикеры, которые мы показывали: чтобы скачать или отправить, нужны их ключи доступа.
#[derive(Default)]
pub(crate) struct Shelf {
    documents: Mutex<HashMap<i64, tl::types::Document>>,
    /// Ключ доступа к набору.
    sets: Mutex<HashMap<i64, i64>>,
}

impl Shelf {
    pub fn document(&self, id: i64) -> Result<tl::types::Document> {
        self.documents.lock().get(&id).cloned().context("Откройте панель стикеров заново")
    }

    fn keep(&self, raw: Vec<tl::enums::Document>) -> Vec<Sticker> {
        let mut documents = self.documents.lock();
        raw.into_iter()
            .filter_map(|document| {
                let tl::enums::Document::Document(document) = document else { return None };
                let emoji = document.attributes.iter().find_map(|attribute| match attribute {
                    tl::enums::DocumentAttribute::Sticker(sticker) => Some(sticker.alt.clone()),
                    _ => None,
                })?;
                let sticker = Sticker {
                    id: document.id.to_string(),
                    emoji,
                    preview: format!("sticker:{}:preview", document.id),
                };
                documents.insert(document.id, document);
                Some(sticker)
            })
            .collect()
    }
}

/// Неподвижная картинка размером около `wanted` точек в ширину.
pub(crate) fn preview_size(document: &tl::types::Document, wanted: i32) -> Option<String> {
    let sizes = document.thumbs.iter().flatten().filter_map(|size| match size {
        tl::enums::PhotoSize::Size(size) => Some((size.w, size.r#type.clone())),
        _ => None,
    });
    sizes.min_by_key(|(width, _)| (width - wanted).abs()).map(|(_, name)| name)
}

impl Telegram {
    /// Недавние, избранные и все добавленные наборы.
    pub async fn sticker_sets(&self) -> Result<Vec<StickerSet>> {
        let answer =
            self.client.invoke(&tl::functions::messages::GetAllStickers { hash: 0 }).await?;
        let special =
            |id: &str, title: &str| StickerSet { id: id.into(), title: title.into(), count: 0 };
        let mut sets = vec![special(RECENT, "Недавние"), special(FAVORITE, "Избранные")];
        if let tl::enums::messages::AllStickers::Stickers(answer) = answer {
            let mut keys = self.stickers.sets.lock();
            for tl::enums::StickerSet::Set(set) in answer.sets {
                keys.insert(set.id, set.access_hash);
                sets.push(StickerSet {
                    id: set.id.to_string(),
                    title: set.title,
                    count: set.count,
                });
            }
        }
        Ok(sets)
    }

    pub async fn sticker_set(&self, id: &str) -> Result<Vec<Sticker>> {
        let documents = match id {
            RECENT => {
                let request =
                    tl::functions::messages::GetRecentStickers { attached: false, hash: 0 };
                match self.client.invoke(&request).await? {
                    tl::enums::messages::RecentStickers::Stickers(answer) => answer.stickers,
                    tl::enums::messages::RecentStickers::NotModified => Vec::new(),
                }
            }
            FAVORITE => {
                let request = tl::functions::messages::GetFavedStickers { hash: 0 };
                match self.client.invoke(&request).await? {
                    tl::enums::messages::FavedStickers::Stickers(answer) => answer.stickers,
                    tl::enums::messages::FavedStickers::NotModified => Vec::new(),
                }
            }
            id => {
                let id: i64 = id.parse().context("неверный номер набора")?;
                let access_hash =
                    self.stickers.sets.lock().get(&id).copied().context("набор не найден")?;
                let stickerset = tl::types::InputStickerSetId { id, access_hash }.into();
                let request = tl::functions::messages::GetStickerSet { stickerset, hash: 0 };
                match self.client.invoke(&request).await? {
                    tl::enums::messages::StickerSet::Set(answer) => answer.documents,
                    tl::enums::messages::StickerSet::NotModified => Vec::new(),
                }
            }
        };
        Ok(self.stickers.keep(documents))
    }

    /// Чем нарисованы эмодзи из наборов. Удалённых в ответе нет.
    pub async fn custom_emoji(&self, ids: &[String]) -> Result<Vec<CustomEmoji>> {
        // Больше двухсот за раз Telegram не отдаёт.
        let ids: Vec<i64> = ids.iter().filter_map(|id| id.parse().ok()).take(200).collect();
        let missing: Vec<i64> = {
            let known = self.stickers.documents.lock();
            ids.iter().copied().filter(|id| !known.contains_key(id)).collect()
        };
        if !missing.is_empty() {
            self.learn_emoji(missing).await?;
        }
        let known = self.stickers.documents.lock();
        let found = ids.iter().filter_map(|id| known.get(id)).map(|document| {
            CustomEmoji {
            id: document.id.to_string(),
            mime: document.mime_type.clone(),
            mono: document.attributes.iter().any(|attribute| {
                matches!(attribute, tl::enums::DocumentAttribute::CustomEmoji(e) if e.text_color)
            }),
        }
        });
        Ok(found.collect())
    }

    /// Запоминает файлы эмодзи: без ключа и свежей ссылки их не скачать.
    pub(crate) async fn learn_emoji(&self, document_id: Vec<i64>) -> Result<()> {
        let request = tl::functions::messages::GetCustomEmojiDocuments { document_id };
        let found = self.client.invoke(&request).await?;
        let mut documents = self.stickers.documents.lock();
        documents.extend(found.into_iter().filter_map(|document| match document {
            tl::enums::Document::Document(document) => Some((document.id, document)),
            tl::enums::Document::Empty(_) => None,
        }));
        Ok(())
    }

    pub async fn send_sticker(
        &self,
        chat: i64,
        topic: Option<i32>,
        reply_to: Option<i32>,
        id: &str,
    ) -> Result<Message> {
        let document = self.stickers.document(id.parse().context("неверный номер стикера")?)?;
        let media = tl::types::InputMediaDocument {
            spoiler: false,
            id: tl::types::InputDocument {
                id: document.id,
                access_hash: document.access_hash,
                file_reference: document.file_reference,
            }
            .into(),
            video_cover: None,
            video_timestamp: None,
            ttl_seconds: None,
            query: None,
        };
        self.send(chat, topic, reply_to, InputMessage::new().media(media)).await
    }
}
