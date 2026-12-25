//! Имена и аватары всех, кого мы видели: сообщения и звонки присылают только идентификаторы.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering::Relaxed};

use grammers_client::peer::Peer;
use grammers_tl_types as tl;
use parking_lot::{Mutex, RwLock};
use tgd_shared::{Seen, User};

use crate::dialog_id;

#[derive(Default)]
pub(crate) struct Directory {
    cards: RwLock<HashMap<i64, User>>,
    /// До какого времени верить, что человек в сети: о его уходе Telegram сообщает не всегда.
    online_until: Mutex<HashMap<i64, i64>>,
    me: AtomicI64,
}

impl Directory {
    pub fn set_me(&self, id: i64) {
        self.me.store(id, Relaxed);
    }

    pub fn me(&self) -> i64 {
        self.me.load(Relaxed)
    }

    pub fn get(&self, id: i64) -> User {
        self.cards.read().get(&id).cloned().unwrap_or_else(|| User {
            id,
            name: "Неизвестный".into(),
            username: None,
            seen: Seen::Hidden,
            bot: false,
            avatar: None,
        })
    }

    pub fn knows(&self, id: i64) -> bool {
        self.cards.read().contains_key(&id)
    }

    pub fn set_status(&self, id: i64, status: &tl::enums::UserStatus) -> Seen {
        self.note_expiry(id, status);
        let seen = seen(status);
        if let Some(card) = self.cards.write().get_mut(&id) {
            card.seen = seen;
        }
        seen
    }

    fn note_expiry(&self, id: i64, status: &tl::enums::UserStatus) {
        let mut until = self.online_until.lock();
        match status {
            tl::enums::UserStatus::Online(online) => {
                until.insert(id, online.expires.into());
            }
            _ => drop(until.remove(&id)),
        }
    }

    /// Кто к этому времени уже вышел из сети, хотя Telegram об этом промолчал.
    pub fn expire(&self, now: i64) -> Vec<(i64, Seen)> {
        let mut gone = Vec::new();
        self.online_until.lock().retain(|id, until| {
            if *until < now {
                gone.push((*id, Seen::At(*until)));
            }
            *until >= now
        });
        let mut cards = self.cards.write();
        for (id, seen) in &gone {
            if let Some(card) = cards.get_mut(id) {
                card.seen = *seen;
            }
        }
        gone
    }

    pub fn remember_peer(&self, peer: &Peer) -> User {
        let card = match peer {
            Peer::User(user) => return self.remember_user(&user.raw),
            Peer::Group(group) => chat_card(&group.raw),
            other => User {
                id: dialog_id(other.id()),
                name: other.name().unwrap_or("Канал").into(),
                username: other.username().map(Into::into),
                seen: Seen::Hidden,
                bot: false,
                avatar: None,
            },
        };
        self.insert(card)
    }

    pub fn remember_user(&self, user: &tl::enums::User) -> User {
        let mut card = user_card(user);
        match user {
            // В кратких карточках статуса нет: это не значит, что его скрыли.
            tl::enums::User::User(user) => match &user.status {
                Some(status) if !user.min => self.note_expiry(user.id, status),
                _ => {
                    let known = self.cards.read().get(&card.id).map(|known| known.seen);
                    card.seen = known.unwrap_or(card.seen);
                }
            },
            tl::enums::User::Empty(_) => {}
        }
        self.insert(card)
    }

    pub fn remember_chat(&self, chat: &tl::enums::Chat) -> User {
        self.insert(chat_card(chat))
    }

    /// Карточка с прошлого раза; уже известную, более свежую, не трогает.
    pub fn recall(&self, card: User) {
        self.cards.write().entry(card.id).or_insert(card);
    }

    fn insert(&self, card: User) -> User {
        self.cards.write().insert(card.id, card.clone());
        card
    }
}

fn user_card(user: &tl::enums::User) -> User {
    let tl::enums::User::User(user) = user else {
        return User {
            id: user.id(),
            name: "Удалённый аккаунт".into(),
            username: None,
            seen: Seen::Hidden,
            bot: false,
            avatar: None,
        };
    };
    let name = [user.first_name.as_deref(), user.last_name.as_deref()]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let photo = match &user.photo {
        Some(tl::enums::UserProfilePhoto::Photo(photo)) => Some(photo.photo_id),
        _ => None,
    };
    User {
        id: user.id,
        name: if user.deleted {
            "Удалённый аккаунт".into()
        } else if name.is_empty() {
            user.username.clone().unwrap_or_else(|| "Без имени".into())
        } else {
            name
        },
        username: user.username.clone(),
        seen: user.status.as_ref().map(seen).unwrap_or_default(),
        bot: user.bot,
        avatar: photo.map(|photo| avatar_key(user.id, photo)),
    }
}

fn chat_card(chat: &tl::enums::Chat) -> User {
    use tl::enums::{Chat, ChatPhoto};
    let (title, username, photo) = match chat {
        Chat::Chat(chat) => (chat.title.as_str(), None, Some(&chat.photo)),
        Chat::Channel(chat) => (chat.title.as_str(), chat.username.clone(), Some(&chat.photo)),
        Chat::Forbidden(chat) => (chat.title.as_str(), None, None),
        Chat::ChannelForbidden(chat) => (chat.title.as_str(), None, None),
        _ => ("Группа", None, None),
    };
    let id = chat_id(chat);
    let photo = match photo {
        Some(ChatPhoto::Photo(photo)) => Some(photo.photo_id),
        _ => None,
    };
    User {
        id,
        name: title.into(),
        username,
        seen: Seen::Hidden,
        bot: false,
        avatar: photo.map(|photo| avatar_key(id, photo)),
    }
}

pub(crate) fn chat_id(chat: &tl::enums::Chat) -> i64 {
    use grammers_session::types::PeerId;
    use tl::enums::Chat;
    dialog_id(match chat {
        Chat::Empty(c) => PeerId::chat_unchecked(c.id),
        Chat::Chat(c) => PeerId::chat_unchecked(c.id),
        Chat::Forbidden(c) => PeerId::chat_unchecked(c.id),
        other => PeerId::channel_unchecked(other.id()),
    })
}

pub(crate) fn seen(status: &tl::enums::UserStatus) -> Seen {
    use tl::enums::UserStatus as S;
    match status {
        S::Online(_) => Seen::Online,
        S::Offline(status) => Seen::At(status.was_online.into()),
        S::Recently(_) => Seen::Recently,
        S::LastWeek(_) => Seen::Week,
        S::LastMonth(_) => Seen::Month,
        S::Empty => Seen::Hidden,
    }
}

fn avatar_key(id: i64, photo: i64) -> String {
    format!("avatar:{id}:{photo}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_stays_online_forever() {
        let people = Directory::default();
        people.recall(User { id: 5, ..people.get(5) });
        let online = |expires| tl::types::UserStatusOnline { expires }.into();
        assert_eq!(people.set_status(5, &online(100)), Seen::Online);
        assert!(people.expire(100).is_empty());
        // Человек ещё здесь: срок продлили.
        people.set_status(5, &online(400));
        assert!(people.expire(300).is_empty() && people.get(5).online());
        assert_eq!(people.expire(401), [(5, Seen::At(400))]);
        assert_eq!(people.get(5).seen, Seen::At(400));
        assert!(people.expire(900).is_empty(), "сообщаем один раз");
    }
}
