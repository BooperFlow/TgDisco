//! Дополнительные голосовые каналы.
//!
//! У группы Telegram может быть только один видеочат, поэтому каждый голосовой канал —
//! отдельная группа-комната. Сервер находит её через тему с названием «🔊 …», где создатель
//! канала оставил приглашение. Обычные клиенты Telegram видят понятную тему со ссылкой.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use grammers_tl_types as tl;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::{Telegram, dialog_id};

const VOICE_PREFIX: &str = "🔊";
pub(crate) const MARKER: &str = "#tgdisco_voice";

/// Имя голосового канала, если тема — его витрина.
pub(crate) fn voice_topic_name(title: &str) -> Option<&str> {
    let name = title.strip_prefix(VOICE_PREFIX)?.trim_start_matches('\u{fe0f}').trim();
    (!name.is_empty()).then_some(name)
}

pub(crate) fn voice_title(name: &str) -> String {
    format!("{VOICE_PREFIX} {name}")
}

fn room_title(name: &str, server: &str) -> String {
    format!("{VOICE_PREFIX} {name} · {server}").chars().take(128).collect()
}

/// Комнаты прячутся из списка серверов: они видны внутри своего сервера.
pub(crate) fn is_room_title(title: &str) -> bool {
    voice_topic_name(title).is_some()
}

pub(crate) fn is_invite_hash(hash: &str) -> bool {
    (10..=64).contains(&hash.len())
        && hash.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn announcement(name: &str, link: &str) -> String {
    format!(
        "🔊 Голосовой канал «{name}»\n\
         Войти из любого клиента Telegram: {link}\n{MARKER}"
    )
}

fn invite_from(text: &str) -> Option<&str> {
    if !text.contains(MARKER) {
        return None;
    }
    let start = text.find("https://t.me/+")? + "https://t.me/+".len();
    let hash = text[start..].split_whitespace().next()?;
    is_invite_hash(hash).then_some(hash)
}

#[derive(Default, Clone, Serialize, Deserialize)]
struct Room {
    invite: String,
    chat: Option<i64>,
    /// Группу уже убирали в архив и заглушали. Если человек потом вернул её, не спорим.
    #[serde(default)]
    hidden: bool,
}

/// Запоминает найденные комнаты, чтобы не искать приглашения при каждом открытии сервера.
pub(crate) struct RoomBook {
    path: PathBuf,
    rooms: Mutex<HashMap<String, Room>>,
    /// Группы, которые в этот запуск убрать не вышло: например, из них уже вышли.
    stuck: Mutex<HashSet<i64>>,
    hiding: tokio::sync::Mutex<()>,
}

impl RoomBook {
    pub fn load(path: PathBuf) -> Self {
        let rooms = std::fs::read(&path)
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        Self {
            path,
            rooms: Mutex::new(rooms),
            stuck: Default::default(),
            hiding: Default::default(),
        }
    }

    fn key(server: i64, topic: i32) -> String {
        format!("{server}/{topic}")
    }

    fn get(&self, server: i64, topic: i32) -> Option<Room> {
        self.rooms.lock().get(&Self::key(server, topic)).cloned()
    }

    fn set(&self, server: i64, topic: i32, room: Room) {
        self.change(|rooms| {
            rooms.insert(Self::key(server, topic), room);
        });
    }

    /// Группы, которые ещё мозолят глаза в списке чатов Telegram.
    fn visible(&self) -> Vec<i64> {
        let stuck = self.stuck.lock();
        let rooms = self.rooms.lock();
        let visible = rooms.values().filter(|room| !room.hidden).filter_map(|room| room.chat);
        visible.filter(|chat| !stuck.contains(chat)).collect()
    }

    fn set_hidden(&self, chat: i64) {
        self.change(|rooms| {
            let same = rooms.values_mut().filter(|room| room.chat == Some(chat));
            same.for_each(|room| room.hidden = true);
        });
    }

    fn change(&self, edit: impl FnOnce(&mut HashMap<String, Room>)) {
        let mut rooms = self.rooms.lock();
        edit(&mut rooms);
        let saved = serde_json::to_vec(&*rooms)
            .map_err(anyhow::Error::from)
            .and_then(|data| Ok(std::fs::write(&self.path, data)?));
        if let Err(error) = saved {
            tracing::warn!("список комнат не сохранён: {error}");
        }
    }
}

impl Telegram {
    /// Группа голосового канала; `None`, если мы в неё ещё не вступили.
    pub(crate) async fn room_of(
        &self,
        server: i64,
        topic: &tl::types::ForumTopic,
    ) -> Result<Option<i64>> {
        let room = match self.rooms.get(server, topic.id) {
            Some(room) => room,
            None => {
                let author = dialog_id(topic.from_id.clone());
                let invite = self.find_invite(server, topic.id, author).await?;
                let chat = self.invited_chat(&invite).await?;
                let room = Room { invite, chat, hidden: false };
                self.rooms.set(server, topic.id, room.clone());
                room
            }
        };
        Ok(room.chat)
    }

    /// Ищет приглашение среди первых сообщений темы.
    async fn find_invite(&self, server: i64, topic: i32, author: i64) -> Result<String> {
        let peer = self.input_peer(server).await?;
        // Отрицательный сдвиг от начала темы даёт самые старые сообщения.
        let answer = self.replies(peer, topic, topic + 1, -20, 20).await?;
        self.unpack(answer)
            .await
            .iter()
            .map(|message| self.convert(message))
            // Чужое сообщение с меткой могло бы увести весь канал в другую группу.
            .filter(|message| message.author.id == author)
            .find_map(|message| invite_from(&message.text).map(Into::into))
            .context("в теме нет приглашения в голосовой канал")
    }

    /// Вступает в комнату, если нужно, и возвращает её группу.
    pub async fn enter_room(&self, server: i64, topic: i32) -> Result<i64> {
        let room = self.rooms.get(server, topic).context("голосовой канал не найден")?;
        if let Some(chat) = room.chat
            && self.peer(chat).await.is_ok()
        {
            return Ok(chat);
        }
        let chat = self.accept_invite(&room.invite).await?;
        self.rooms.set(server, topic, Room { chat: Some(chat), hidden: false, ..room });
        Ok(chat)
    }

    /// Убирает группы голосовых каналов из списка чатов Telegram: без звука и в архив.
    /// С каждой делает это один раз.
    pub async fn hide_rooms(&self) {
        let _guard = self.rooms.hiding.lock().await;
        for chat in self.rooms.visible() {
            match self.hide_room(chat).await {
                Ok(()) => self.rooms.set_hidden(chat),
                Err(error) => {
                    tracing::warn!("группа голосового канала осталась в списке: {error:#}");
                    self.rooms.stuck.lock().insert(chat);
                }
            }
        }
    }

    async fn hide_room(&self, chat: i64) -> Result<()> {
        // Сначала звук: чат со звуком возвращается из архива с первым же сообщением.
        self.mute(chat, None, None).await?;
        self.set_archived(chat, true).await
    }

    /// Права на комнату бывают не у всех, кто управляет сервером: тогда её имя остаётся прежним.
    pub(crate) async fn rename_room(&self, server: i64, topic: i32, name: &str) {
        let Some(chat) = self.rooms.get(server, topic).and_then(|room| room.chat) else { return };
        let title = room_title(name, &self.directory.get(server).name);
        if let Err(error) = self.rename_group(chat, &title).await {
            tracing::warn!("имя группы голосового канала: {error:#}");
        }
    }

    pub async fn create_voice_channel(&self, server: i64, name: &str) -> Result<i32> {
        let name = name.trim();
        if name.is_empty() {
            bail!("Введите название");
        }
        // Проверяем сервер до создания группы, чтобы не оставить осиротевшую комнату.
        self.input_channel(server).await?;
        let server_name = self.directory.get(server).name;
        let title = room_title(name, &server_name);
        let about = format!("Голосовой канал сервера «{server_name}» в TgDisco");
        let room = self.create_group(&title, &about, false).await?;
        let topic = match self.announce_room(server, room, name).await {
            Ok(topic) => topic,
            Err(error) => {
                // Без витрины комнату никто не найдёт — убираем созданную группу.
                if let Ok(channel) = self.input_channel(room).await {
                    let request = tl::functions::channels::DeleteChannel { channel };
                    let _ = self.client.invoke(&request).await;
                }
                return Err(error);
            }
        };
        // Сразу запускаем видеочат: потом это сможет сделать только администратор комнаты.
        if let Err(error) = self.start_call(room).await {
            tracing::warn!("видеочат комнаты: {error:#}");
        }
        Ok(topic)
    }

    async fn announce_room(&self, server: i64, room: i64, name: &str) -> Result<i32> {
        let link = self.invite_link(room).await?;
        let invite = link.strip_prefix("https://t.me/+").context("неожиданный вид приглашения")?;
        let topic = self.create_topic(server, &voice_title(name)).await?;
        self.client
            .send_message(
                self.peer(server).await?,
                grammers_client::message::InputMessage::new()
                    .text(announcement(name, &link))
                    .link_preview(false)
                    .reply_to(Some(topic)),
            )
            .await?;
        let room = Room { invite: invite.into(), chat: Some(room), hidden: false };
        self.rooms.set(server, topic, room);
        Ok(topic)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rooms_are_hidden_once_even_from_an_old_book() {
        let path = std::env::temp_dir().join(format!("tgdisco-rooms-{}", std::process::id()));
        // Так книга выглядела до того, как группы стали прятаться.
        let old = r#"{"-1/5":{"invite":"a","chat":-10},"-1/6":{"invite":"b","chat":null}}"#;
        std::fs::write(&path, old).unwrap();
        let book = RoomBook::load(path.clone());
        assert_eq!(book.visible(), [-10], "в чужие комнаты мы не вступали");
        book.set_hidden(-10);
        assert!(book.visible().is_empty());
        assert!(RoomBook::load(path.clone()).visible().is_empty(), "после перезапуска тоже");
        // Вышли и вступили снова: Telegram забыл и архив, и тишину.
        book.set(-1, 5, Room { invite: "a".into(), chat: Some(-10), hidden: false });
        assert_eq!(book.visible(), [-10]);
        book.stuck.lock().insert(-10);
        assert!(book.visible().is_empty(), "неудачу не повторяем до перезапуска");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn announcement_round_trips() {
        let text = announcement("Музыка", "https://t.me/+AbCdEf123456_-");
        assert_eq!(invite_from(&text), Some("AbCdEf123456_-"));
    }

    #[test]
    fn foreign_messages_are_not_invites() {
        for text in [
            "просто https://t.me/+AbCdEf123456",
            "#tgdisco_voice без ссылки",
            "#tgdisco_voice https://t.me/+a/../b",
            "#tgdisco_voice https://evil.example/+AbCdEf123456",
        ] {
            assert_eq!(invite_from(text), None, "{text}");
        }
    }

    #[test]
    fn voice_topics_are_recognised() {
        assert_eq!(voice_topic_name("🔊 Музыка"), Some("Музыка"));
        assert_eq!(voice_topic_name("🔊\u{fe0f} Игры"), Some("Игры"));
        assert_eq!(voice_topic_name("Музыка"), None);
        assert_eq!(voice_topic_name("🔊 "), None);
        assert!(is_room_title(&room_title("Музыка", "Сервер")));
        assert_eq!(voice_topic_name(&voice_title("Ночь")), Some("Ночь"));
    }
}
