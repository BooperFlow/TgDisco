use serde::{Deserialize, Serialize};

use crate::Seen;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum AuthState {
    Connecting,
    /// Нужны api_id/api_hash с my.telegram.org.
    NeedApi,
    NeedPhone,
    NeedCode {
        phone: String,
    },
    NeedPassword {
        hint: Option<String>,
    },
    Ready {
        me: User,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub username: Option<String>,
    #[serde(default)]
    pub seen: Seen,
    pub bot: bool,
    /// Ключ для команды `media`; `None` — аватара нет.
    pub avatar: Option<String>,
}

impl User {
    pub fn online(&self) -> bool {
        self.seen == Seen::Online
    }
}

/// Группа Telegram, показанная как сервер.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Server {
    pub id: i64,
    pub title: String,
    pub avatar: Option<String>,
    pub unread: i32,
    pub mentions: i32,
    /// Включены ли темы. Без них у группы ровно один текстовый канал.
    pub forum: bool,
    /// Можно ли создавать каналы и запускать голосовой чат.
    pub can_manage: bool,
    pub call_active: bool,
    #[serde(default)]
    pub muted: bool,
    /// Архив Telegram: общий для всех устройств.
    #[serde(default)]
    pub archived: bool,
    /// Номер последнего сообщения: по нему видно, учтено ли новое в счётчике.
    #[serde(default)]
    pub last_id: i32,
}

/// Личный диалог.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirectChat {
    pub id: i64,
    pub user: User,
    pub unread: i32,
    pub last_message: String,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub last_id: i32,
    /// Закреплён вверху списка.
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Overview {
    pub servers: Vec<Server>,
    pub directs: Vec<DirectChat>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextChannel {
    pub server_id: i64,
    /// `None` у группы без тем.
    pub topic_id: Option<i32>,
    pub name: String,
    pub unread: i32,
    pub mentions: i32,
    pub closed: bool,
    #[serde(default)]
    pub muted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceChannel {
    pub server_id: i64,
    /// Тема-витрина голосового канала; `None` у основного голосового чата группы.
    pub topic_id: Option<i32>,
    pub name: String,
    /// Группа, в которой идёт видеочат. `None`, если пользователь ещё не вступил в комнату.
    pub room_id: Option<i64>,
    pub active: bool,
    pub participants: Vec<User>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerChannels {
    pub text: Vec<TextChannel>,
    pub voice: Vec<VoiceChannel>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub id: i32,
    pub chat_id: i64,
    pub topic_id: Option<i32>,
    pub author: User,
    pub text: String,
    /// Форматирование; смещения — в UTF-16, как в Telegram.
    pub entities: Vec<Entity>,
    /// Unix-время, секунды.
    pub date: i64,
    pub edited: bool,
    pub outgoing: bool,
    /// Обращаются лично к нам: упоминание или ответ.
    #[serde(default)]
    pub mentioned: bool,
    /// Автор попросил доставить без звука.
    #[serde(default)]
    pub silent: bool,
    pub reply_to: Option<ReplyPreview>,
    pub attachment: Option<Attachment>,
    pub reactions: Vec<Reaction>,
    /// Служебное сообщение («X вступил в группу»).
    pub service: bool,
    /// Служебное сообщение о том, что другое сообщение закрепили.
    #[serde(default)]
    pub pins: bool,
    /// Служебное сообщение о звонке нам, на который не ответили.
    #[serde(default)]
    pub missed_call: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplyPreview {
    pub id: i32,
    pub author: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reaction {
    /// Обычный эмодзи или [`Reaction::custom`].
    pub emoji: String,
    pub count: i32,
    pub mine: bool,
}

impl Reaction {
    const CUSTOM: &str = "custom:";

    /// Реакция эмодзи из набора Telegram.
    pub fn custom(id: i64) -> String {
        format!("{}{id}", Self::CUSTOM)
    }

    /// Номер такого эмодзи, если реакция не обычная.
    pub fn custom_id(emoji: &str) -> Option<&str> {
        emoji.strip_prefix(Self::CUSTOM).filter(|id| id.parse::<i64>().is_ok())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentKind {
    Photo,
    Video,
    Audio,
    /// Голосовое сообщение.
    Voice,
    /// Видеосообщение в кружке.
    Round,
    Sticker,
    File,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attachment {
    pub kind: AttachmentKind,
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub width: Option<i32>,
    pub height: Option<i32>,
    /// Длительность звука или видео, секунды.
    #[serde(default)]
    pub duration: Option<u32>,
    /// Громкость голосового сообщения по столбикам, 0–31.
    #[serde(default)]
    pub waveform: Vec<u8>,
    /// Ещё не прослушано: у чужих сообщений — нами, у своих — собеседником.
    #[serde(default)]
    pub unheard: bool,
    /// Ключ маленькой картинки: кадр видео.
    #[serde(default)]
    pub preview: Option<String>,
    /// Ключ полного файла для команды `media`.
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entity {
    pub offset: usize,
    pub length: usize,
    pub kind: EntityKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "k", content = "v", rename_all = "snake_case")]
pub enum EntityKind {
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
    Pre,
    Spoiler,
    Quote,
    Mention,
    Link(String),
    /// Эмодзи из набора Telegram; номер строкой, потому что число в JavaScript не помещается.
    Emoji(String),
}

/// Кусок текста с наложенным форматированием — готов к отрисовке.
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub text: String,
    pub kinds: Vec<EntityKind>,
}

/// Режет текст на непересекающиеся куски по границам сущностей.
pub fn split_spans(text: &str, entities: &[Entity]) -> Vec<Span> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut cuts = vec![0, units.len()];
    for e in entities {
        cuts.push(e.offset.min(units.len()));
        cuts.push(e.offset.saturating_add(e.length).min(units.len()));
    }
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .map(|w| Span {
            text: String::from_utf16_lossy(&units[w[0]..w[1]]),
            kinds: entities
                .iter()
                .filter(|e| e.offset <= w[0] && e.offset.saturating_add(e.length) >= w[1])
                .map(|e| e.kind.clone())
                .collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_respect_utf16_offsets_and_overlap() {
        // Эмодзи занимает две UTF-16 единицы.
        let text = "😀 жирный курсив";
        let entities = [
            Entity { offset: 3, length: 13, kind: EntityKind::Bold },
            Entity { offset: 10, length: 6, kind: EntityKind::Italic },
        ];
        let spans = split_spans(text, &entities);
        let texts: Vec<_> = spans.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts, ["😀 ", "жирный ", "курсив"]);
        assert!(spans[0].kinds.is_empty());
        assert_eq!(spans[2].kinds, [EntityKind::Bold, EntityKind::Italic]);
    }

    #[test]
    fn spans_survive_out_of_range_entities() {
        let entities = [Entity { offset: 2, length: usize::MAX, kind: EntityKind::Code }];
        let spans = split_spans("abc", &entities);
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[1].text, "c");
        assert!(split_spans("", &entities).is_empty());
    }
}
