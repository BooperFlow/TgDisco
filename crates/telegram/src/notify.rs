//! О каких сообщениях уведомлять: общие правила Telegram, исключения для чатов и тем.

use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use grammers_tl_types as tl;
use parking_lot::RwLock;
use tgd_shared::{AppEvent, Message};

use crate::chats::GENERAL_TOPIC;
use crate::{Telegram, dialog_id};

const FOREVER: i32 = i32::MAX;

/// До какого времени молчит чат: 0 — не молчит, `None` — как задано по умолчанию.
type Until = Option<i32>;

/// Правила Telegram о тишине. Собираются по мере того, как мы о них узнаём.
#[derive(Default)]
pub(crate) struct Rules {
    people: RwLock<Option<i32>>,
    groups: RwLock<Option<i32>>,
    exceptions: RwLock<HashMap<(i64, Option<i32>), Until>>,
    /// Каналы-рассылки в приложении пока не показываются, поэтому и не беспокоят.
    broadcasts: RwLock<HashSet<i64>>,
    topics: RwLock<HashMap<(i64, i32), String>>,
}

impl Rules {
    pub fn note(&self, chat: i64, topic: Option<i32>, settings: &tl::enums::PeerNotifySettings) {
        self.exceptions.write().insert((chat, topic), until(settings));
    }

    pub fn note_topic(&self, chat: i64, topic: i32, title: &str) {
        self.topics.write().insert((chat, topic), title.into());
    }

    pub fn note_broadcast(&self, chat: i64) {
        self.broadcasts.write().insert(chat);
    }

    fn knows(&self, chat: i64, topic: Option<i32>) -> bool {
        self.exceptions.read().contains_key(&(chat, topic))
    }

    fn defaults_known(&self) -> bool {
        self.people.read().is_some() && self.groups.read().is_some()
    }

    /// Правило темы важнее правила группы, а то — важнее общего.
    fn muted(&self, chat: i64, topic: Option<i32>, now: i32) -> bool {
        let exceptions = self.exceptions.read();
        let own = |topic| exceptions.get(&(chat, topic)).copied().flatten();
        let common = || *if chat > 0 { &self.people } else { &self.groups }.read();
        let until = topic.and_then(|topic| own(Some(topic))).or_else(|| own(None)).or_else(common);
        until.unwrap_or(0) > now
    }
}

fn until(settings: &tl::enums::PeerNotifySettings) -> Until {
    let tl::enums::PeerNotifySettings::Settings(settings) = settings;
    settings.mute_until
}

fn now() -> i32 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs() as i32)
}

/// В группе без тем и в теме «General» отдельного правила нет.
fn own_topic(topic: Option<i32>) -> Option<i32> {
    topic.filter(|topic| *topic != GENERAL_TOPIC)
}

impl Telegram {
    pub fn is_muted(&self, chat: i64, topic: Option<i32>) -> bool {
        self.rules.muted(chat, own_topic(topic), now())
    }

    /// Стоит ли беспокоить человека этим сообщением.
    pub async fn wants_attention(&self, message: &Message) -> bool {
        let (chat, topic) = (message.chat_id, own_topic(message.topic_id));
        if message.outgoing || message.service || !self.is_shown(chat) {
            return false;
        }
        // Обращение лично к человеку Telegram показывает и в заглушённой группе.
        if message.mentioned && chat < 0 {
            return true;
        }
        if let Err(error) = self.learn_rules(chat, topic).await {
            tracing::warn!("правила уведомлений: {error:#}");
        }
        !self.rules.muted(chat, topic, now())
    }

    fn is_shown(&self, chat: i64) -> bool {
        !self.rules.broadcasts.read().contains(&chat)
            && !(chat < 0 && crate::rooms::is_room_title(&self.directory.get(chat).name))
    }

    async fn learn_rules(&self, chat: i64, topic: Option<i32>) -> Result<()> {
        use tl::enums::InputNotifyPeer as P;
        if !self.rules.defaults_known() {
            let people = self.notify_settings(P::InputNotifyUsers).await?;
            *self.rules.people.write() = Some(until(&people).unwrap_or(0));
            let groups = self.notify_settings(P::InputNotifyChats).await?;
            *self.rules.groups.write() = Some(until(&groups).unwrap_or(0));
        }
        for topic in [None, topic] {
            if !self.rules.knows(chat, topic) {
                let settings = self.notify_settings(self.notify_peer(chat, topic).await?).await?;
                self.rules.note(chat, topic, &settings);
            }
        }
        Ok(())
    }

    async fn notify_settings(
        &self,
        peer: tl::enums::InputNotifyPeer,
    ) -> Result<tl::enums::PeerNotifySettings> {
        Ok(self.client.invoke(&tl::functions::account::GetNotifySettings { peer }).await?)
    }

    async fn notify_peer(
        &self,
        chat: i64,
        topic: Option<i32>,
    ) -> Result<tl::enums::InputNotifyPeer> {
        let peer = self.input_peer(chat).await?;
        Ok(match topic {
            Some(top_msg_id) => tl::types::InputNotifyForumTopic { peer, top_msg_id }.into(),
            None => tl::types::InputNotifyPeer { peer }.into(),
        })
    }

    /// Заглушает чат или тему на `seconds`; `None` — насовсем, 0 — возвращает уведомления.
    pub async fn mute(&self, chat: i64, topic: Option<i32>, seconds: Option<i32>) -> Result<bool> {
        let topic = own_topic(topic);
        let mute_until = match seconds {
            None => FOREVER,
            Some(0) => 0,
            Some(seconds) => now().saturating_add(seconds),
        };
        let settings = tl::types::InputPeerNotifySettings {
            show_previews: None,
            silent: None,
            mute_until: Some(mute_until),
            sound: None,
            stories_muted: None,
            stories_hide_sender: None,
            stories_sound: None,
        };
        let peer = self.notify_peer(chat, topic).await?;
        self.client
            .invoke(&tl::functions::account::UpdateNotifySettings {
                peer,
                settings: settings.into(),
            })
            .await?;
        self.rules.exceptions.write().insert((chat, topic), Some(mute_until));
        let muted = mute_until > now();
        self.emit(AppEvent::MuteChanged { chat_id: chat, topic_id: topic, muted });
        Ok(muted)
    }

    /// Правила поменяли на другом устройстве.
    pub(crate) fn rules_changed(&self, update: &tl::types::UpdateNotifySettings) {
        use tl::enums::NotifyPeer as P;
        let settings = &update.notify_settings;
        let (chat, topic) = match &update.peer {
            P::NotifyUsers => {
                *self.rules.people.write() = Some(until(settings).unwrap_or(0));
                return;
            }
            P::NotifyChats => {
                *self.rules.groups.write() = Some(until(settings).unwrap_or(0));
                return;
            }
            P::Peer(peer) => (dialog_id(peer.peer.clone()), None),
            P::NotifyForumTopic(topic) => (dialog_id(topic.peer.clone()), Some(topic.top_msg_id)),
            _ => return,
        };
        self.rules.note(chat, topic, settings);
        let muted = self.is_muted(chat, topic);
        self.emit(AppEvent::MuteChanged { chat_id: chat, topic_id: topic, muted });
    }

    /// Как подписать чат в уведомлении: группа и, если известна, тема.
    pub fn chat_title(&self, chat: i64, topic: Option<i32>) -> String {
        let title = self.directory.get(chat).name;
        let topics = self.rules.topics.read();
        match own_topic(topic).and_then(|topic| topics.get(&(chat, topic))) {
            Some(topic) => format!("{title} · {topic}"),
            None => title,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GROUP: i64 = -1_000_000_000_123;

    #[test]
    fn nearest_rule_wins() {
        let rules = Rules::default();
        assert!(!rules.muted(GROUP, None, 100), "пока правил нет, не молчим");
        *rules.groups.write() = Some(FOREVER);
        assert!(rules.muted(GROUP, None, 100), "все группы заглушены");
        assert!(!rules.muted(7, None, 100), "но не люди");
        rules.exceptions.write().insert((GROUP, None), Some(0));
        assert!(!rules.muted(GROUP, Some(5), 100), "группа — исключение, и её темы тоже");
        rules.exceptions.write().insert((GROUP, Some(5)), Some(200));
        assert!(rules.muted(GROUP, Some(5), 100), "тема заглушена отдельно");
        assert!(!rules.muted(GROUP, Some(5), 201), "срок вышел");
        assert!(!rules.muted(GROUP, Some(6), 100), "соседняя тема не задета");
        rules.exceptions.write().insert((GROUP, Some(5)), None);
        assert!(!rules.muted(GROUP, Some(5), 100), "тема снова как группа");
    }
}
