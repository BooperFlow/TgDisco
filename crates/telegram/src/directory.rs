//! Имена и аватары всех, кого мы видели: сообщения и звонки присылают только идентификаторы.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering::Relaxed};

use grammers_client::peer::Peer;
use grammers_tl_types as tl;
use parking_lot::RwLock;
use tgd_shared::User;

use crate::dialog_id;

#[derive(Default)]
pub(crate) struct Directory {
    cards: RwLock<HashMap<i64, User>>,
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
            online: false,
            bot: false,
            avatar: None,
        })
    }

    pub fn knows(&self, id: i64) -> bool {
        self.cards.read().contains_key(&id)
    }

    pub fn set_online(&self, id: i64, online: bool) {
        if let Some(card) = self.cards.write().get_mut(&id) {
            card.online = online;
        }
    }

    pub fn remember_peer(&self, peer: &Peer) -> User {
        let card = match peer {
            Peer::User(user) => user_card(&user.raw),
            Peer::Group(group) => chat_card(&group.raw),
            other => User {
                id: dialog_id(other.id()),
                name: other.name().unwrap_or("Канал").into(),
                username: other.username().map(Into::into),
                online: false,
                bot: false,
                avatar: None,
            },
        };
        self.insert(card)
    }

    pub fn remember_user(&self, user: &tl::enums::User) -> User {
        self.insert(user_card(user))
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
            online: false,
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
        online: user.status.as_ref().is_some_and(is_online),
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
        online: false,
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

pub(crate) fn is_online(status: &tl::enums::UserStatus) -> bool {
    matches!(status, tl::enums::UserStatus::Online(_))
}

fn avatar_key(id: i64, photo: i64) -> String {
    format!("avatar:{id}:{photo}")
}
