//! О каких сообщениях уведомлять: общие правила Telegram, исключения для чатов и тем.

use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use grammers_tl_types as tl;
use parking_lot::RwLock;
use tgd_shared::{
    AccountNotifications, AppEvent, Message, NotifyException, NotifyScope, ScopeRules,
};

use crate::chats::{GENERAL_TOPIC, updates_of};
use crate::{Telegram, dialog_id};

const FOREVER: i32 = i32::MAX;

/// Правило для чата, темы или раздела. `None` — как задано уровнем выше.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Rule {
    /// До какого времени молчит: 0 — не молчит.
    until: Option<i32>,
    preview: Option<bool>,
    sound: Option<bool>,
}

impl Rule {
    fn read(settings: &tl::enums::PeerNotifySettings) -> Self {
        let tl::enums::PeerNotifySettings::Settings(settings) = settings;
        let sound = match settings.silent {
            Some(true) => Some(false),
            _ => own_sound(settings)
                .map(|sound| !matches!(sound, tl::enums::NotificationSound::None)),
        };
        Self { until: settings.mute_until, preview: settings.show_previews, sound }
    }

    fn or(self, common: Self) -> Self {
        Self {
            until: self.until.or(common.until),
            preview: self.preview.or(common.preview),
            sound: self.sound.or(common.sound),
        }
    }

    fn muted(self, now: i32) -> bool {
        self.until.unwrap_or(0) > now
    }
}

fn own_sound(settings: &tl::types::PeerNotifySettings) -> Option<&tl::enums::NotificationSound> {
    if cfg!(target_os = "android") { &settings.android_sound } else { &settings.other_sound }
        .as_ref()
}

/// Как подать уведомление, раз уж оно нужно.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Attention {
    pub preview: bool,
    pub sound: bool,
}

/// Правила Telegram о тишине. Собираются по мере того, как мы о них узнаём.
#[derive(Default)]
pub(crate) struct Rules {
    people: RwLock<Option<Rule>>,
    groups: RwLock<Option<Rule>>,
    exceptions: RwLock<HashMap<(i64, Option<i32>), Rule>>,
    /// Каналы-рассылки в приложении пока не показываются, поэтому и не беспокоят.
    broadcasts: RwLock<HashSet<i64>>,
    topics: RwLock<HashMap<(i64, i32), String>>,
}

impl Rules {
    pub fn note(&self, chat: i64, topic: Option<i32>, settings: &tl::enums::PeerNotifySettings) {
        self.exceptions.write().insert((chat, topic), Rule::read(settings));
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

    fn scope(&self, scope: NotifyScope) -> Option<&RwLock<Option<Rule>>> {
        match scope {
            NotifyScope::People => Some(&self.people),
            NotifyScope::Groups => Some(&self.groups),
            NotifyScope::Channels => None,
        }
    }

    /// Правило темы важнее правила группы, а то — важнее общего.
    fn rule(&self, chat: i64, topic: Option<i32>) -> Rule {
        let exceptions = self.exceptions.read();
        let own = |topic| exceptions.get(&(chat, topic)).copied().unwrap_or_default();
        let common = if chat > 0 { &self.people } else { &self.groups };
        let common = common.read().unwrap_or_default();
        topic.map(|topic| own(Some(topic))).unwrap_or_default().or(own(None)).or(common)
    }

    fn muted(&self, chat: i64, topic: Option<i32>, now: i32) -> bool {
        self.rule(chat, topic).muted(now)
    }
}

/// Всё, что задано сейчас, в том виде, в каком это принимают обратно: пропущенное поле
/// Telegram сбросил бы.
fn kept(settings: tl::enums::PeerNotifySettings) -> tl::types::InputPeerNotifySettings {
    let tl::enums::PeerNotifySettings::Settings(settings) = settings;
    tl::types::InputPeerNotifySettings {
        show_previews: settings.show_previews,
        silent: settings.silent,
        mute_until: settings.mute_until,
        sound: own_sound(&settings).cloned(),
        stories_muted: settings.stories_muted,
        stories_hide_sender: settings.stories_hide_sender,
        stories_sound: settings.stories_other_sound,
    }
}

fn scope_peer(scope: NotifyScope) -> tl::enums::InputNotifyPeer {
    match scope {
        NotifyScope::People => tl::enums::InputNotifyPeer::InputNotifyUsers,
        NotifyScope::Groups => tl::enums::InputNotifyPeer::InputNotifyChats,
        NotifyScope::Channels => tl::enums::InputNotifyPeer::InputNotifyBroadcasts,
    }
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

    /// Стоит ли беспокоить человека этим сообщением и как.
    pub async fn attention(&self, message: &Message) -> Option<Attention> {
        let (chat, topic) = (message.chat_id, own_topic(message.topic_id));
        if message.outgoing || (message.service && !message.pins) || !self.is_shown(chat) {
            return None;
        }
        if let Err(error) = self.learn_rules(chat, topic).await {
            tracing::warn!("правила уведомлений: {error:#}");
        }
        let rule = self.rules.rule(chat, topic);
        // Обращение лично к человеку Telegram показывает и в заглушённой группе.
        if rule.muted(now()) && !(message.mentioned && chat < 0) {
            return None;
        }
        Some(Attention {
            preview: rule.preview.unwrap_or(true),
            sound: rule.sound.unwrap_or(true) && !message.silent,
        })
    }

    pub(crate) fn is_shown(&self, chat: i64) -> bool {
        !self.rules.broadcasts.read().contains(&chat)
            && !(chat < 0 && crate::rooms::is_room_title(&self.directory.get(chat).name))
    }

    async fn learn_rules(&self, chat: i64, topic: Option<i32>) -> Result<()> {
        if !self.rules.defaults_known() {
            for scope in [NotifyScope::People, NotifyScope::Groups] {
                let settings = self.notify_settings(scope_peer(scope)).await?;
                if let Some(known) = self.rules.scope(scope) {
                    *known.write() = Some(Rule::read(&settings));
                }
            }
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
        let peer = self.notify_peer(chat, topic).await?;
        let mut settings = kept(self.notify_settings(peer.clone()).await?);
        settings.mute_until = Some(mute_until);
        self.save_notify(peer, settings).await?;
        let mut exceptions = self.rules.exceptions.write();
        exceptions.entry((chat, topic)).or_default().until = Some(mute_until);
        drop(exceptions);
        let muted = mute_until > now();
        self.emit(AppEvent::MuteChanged { chat_id: chat, topic_id: topic, muted });
        Ok(muted)
    }

    async fn save_notify(
        &self,
        peer: tl::enums::InputNotifyPeer,
        settings: tl::types::InputPeerNotifySettings,
    ) -> Result<()> {
        let request =
            tl::functions::account::UpdateNotifySettings { peer, settings: settings.into() };
        self.client.invoke(&request).await?;
        Ok(())
    }

    /// Разделы уведомлений аккаунта вместе с исключениями.
    pub async fn account_notifications(&self) -> Result<AccountNotifications> {
        let mut scopes = Vec::new();
        for scope in NotifyScope::ALL {
            let rule = Rule::read(&self.notify_settings(scope_peer(scope)).await?);
            if let Some(known) = self.rules.scope(scope) {
                *known.write() = Some(rule);
            }
            scopes.push(ScopeRules {
                scope,
                enabled: !rule.muted(now()),
                preview: rule.preview.unwrap_or(true),
                sound: rule.sound.unwrap_or(true),
                exceptions: self.notify_exceptions(scope).await?,
            });
        }
        let silent =
            self.client.invoke(&tl::functions::account::GetContactSignUpNotification {}).await?;
        Ok(AccountNotifications { scopes, contact_joined: !silent })
    }

    async fn notify_exceptions(&self, scope: NotifyScope) -> Result<Vec<NotifyException>> {
        let request = tl::functions::account::GetNotifyExceptions {
            compare_sound: false,
            compare_stories: false,
            peer: Some(scope_peer(scope)),
        };
        let updates = self.client.invoke(&request).await?;
        self.remember_updates(&updates).await;
        let exception = |update: &tl::enums::Update| {
            let tl::enums::Update::NotifySettings(update) = update else { return None };
            let tl::enums::NotifyPeer::Peer(peer) = &update.peer else { return None };
            let until = Rule::read(&update.notify_settings).until?;
            let chat_id = dialog_id(peer.peer.clone());
            let name = self.directory.get(chat_id).name;
            // Группы голосовых каналов заглушаем мы сами, человеку они ни о чём не скажут.
            if chat_id < 0 && crate::rooms::is_room_title(&name) {
                return None;
            }
            Some(NotifyException { chat_id, name, muted: until > now() })
        };
        Ok(updates_of(&updates).iter().filter_map(exception).collect())
    }

    /// Меняет правила раздела; исключения остаются как были.
    pub async fn set_notify_scope(&self, new: &ScopeRules) -> Result<()> {
        let current = self.notify_settings(scope_peer(new.scope)).await?;
        let rule = Rule::read(&current);
        let mut settings = kept(current);
        if new.enabled == rule.muted(now()) {
            settings.mute_until = Some(if new.enabled { 0 } else { FOREVER });
        }
        settings.show_previews = Some(new.preview);
        // Свою мелодию, выбранную в Telegram, не трогаем, если звук и так включён.
        if new.sound != rule.sound.unwrap_or(true) {
            settings.silent = None;
            settings.sound = Some(match new.sound {
                true => tl::enums::NotificationSound::Default,
                false => tl::enums::NotificationSound::None,
            });
        }
        let rule =
            Rule { until: settings.mute_until, preview: Some(new.preview), sound: Some(new.sound) };
        self.save_notify(scope_peer(new.scope), settings).await?;
        if let Some(known) = self.rules.scope(new.scope) {
            *known.write() = Some(rule);
        }
        self.emit(AppEvent::ServersChanged);
        Ok(())
    }

    /// Возвращает чат к правилам его раздела.
    pub async fn forget_notify_exception(&self, chat: i64) -> Result<()> {
        let peer = self.notify_peer(chat, None).await?;
        let settings = tl::types::InputPeerNotifySettings {
            show_previews: None,
            silent: None,
            mute_until: None,
            sound: None,
            stories_muted: None,
            stories_hide_sender: None,
            stories_sound: None,
        };
        self.save_notify(peer, settings).await?;
        self.rules.exceptions.write().insert((chat, None), Rule::default());
        let muted = self.is_muted(chat, None);
        self.emit(AppEvent::MuteChanged { chat_id: chat, topic_id: None, muted });
        Ok(())
    }

    pub async fn set_contact_joined(&self, notify: bool) -> Result<()> {
        let request = tl::functions::account::SetContactSignUpNotification { silent: !notify };
        self.client.invoke(&request).await?;
        Ok(())
    }

    /// Сбрасывает правила всех чатов и разделов.
    pub async fn reset_notifications(&self) -> Result<()> {
        self.client.invoke(&tl::functions::account::ResetNotifySettings {}).await?;
        *self.rules.people.write() = None;
        *self.rules.groups.write() = None;
        self.rules.exceptions.write().clear();
        self.emit(AppEvent::ServersChanged);
        Ok(())
    }

    /// Правила поменяли на другом устройстве.
    pub(crate) fn rules_changed(&self, update: &tl::types::UpdateNotifySettings) {
        use tl::enums::NotifyPeer as P;
        let settings = &update.notify_settings;
        let (chat, topic) = match &update.peer {
            P::NotifyUsers | P::NotifyChats => {
                let common = match update.peer {
                    P::NotifyUsers => &self.rules.people,
                    _ => &self.rules.groups,
                };
                *common.write() = Some(Rule::read(settings));
                self.emit(AppEvent::ServersChanged);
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

    fn until(until: i32) -> Rule {
        Rule { until: Some(until), ..Rule::default() }
    }

    #[test]
    fn nearest_rule_wins() {
        let rules = Rules::default();
        let except = |topic, rule| rules.exceptions.write().insert((GROUP, topic), rule);
        assert!(!rules.muted(GROUP, None, 100), "пока правил нет, не молчим");
        *rules.groups.write() = Some(until(FOREVER));
        assert!(rules.muted(GROUP, None, 100), "все группы заглушены");
        assert!(!rules.muted(7, None, 100), "но не люди");
        except(None, until(0));
        assert!(!rules.muted(GROUP, Some(5), 100), "группа — исключение, и её темы тоже");
        except(Some(5), until(200));
        assert!(rules.muted(GROUP, Some(5), 100), "тема заглушена отдельно");
        assert!(!rules.muted(GROUP, Some(5), 201), "срок вышел");
        assert!(!rules.muted(GROUP, Some(6), 100), "соседняя тема не задета");
        except(Some(5), Rule::default());
        assert!(!rules.muted(GROUP, Some(5), 100), "тема снова как группа");
    }

    #[test]
    fn sound_and_preview_come_from_the_nearest_rule_that_sets_them() {
        let rules = Rules::default();
        *rules.people.write() =
            Some(Rule { until: Some(0), preview: Some(false), sound: Some(true) });
        let quiet = Rule { sound: Some(false), ..Rule::default() };
        rules.exceptions.write().insert((7, None), quiet);
        let rule = rules.rule(7, None);
        assert_eq!((rule.preview, rule.sound), (Some(false), Some(false)));
        assert_eq!(rules.rule(8, None).sound, Some(true));
    }

    #[test]
    fn changing_one_thing_keeps_the_rest() {
        let settings = tl::types::PeerNotifySettings {
            show_previews: Some(false),
            silent: None,
            mute_until: Some(5),
            ios_sound: None,
            android_sound: Some(tl::enums::NotificationSound::None),
            other_sound: Some(tl::enums::NotificationSound::None),
            stories_muted: Some(true),
            stories_hide_sender: None,
            stories_ios_sound: None,
            stories_android_sound: None,
            stories_other_sound: None,
        };
        assert_eq!(Rule::read(&settings.clone().into()).sound, Some(false));
        let kept = kept(settings.into());
        assert_eq!((kept.show_previews, kept.mute_until), (Some(false), Some(5)));
        assert_eq!(kept.sound, Some(tl::enums::NotificationSound::None));
        assert_eq!(kept.stories_muted, Some(true));
    }
}
