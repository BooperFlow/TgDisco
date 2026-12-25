//! Настройки группы и управление участниками.

use anyhow::{Context, Result, bail};
use grammers_session::types::PeerKind;
use grammers_tl_types as tl;
use tgd_shared::{GroupInfo, GroupMember, GroupPermissions, Role};

use crate::Telegram;
use crate::directory::chat_id;

const FOREVER: i32 = i32::MAX;

impl Telegram {
    pub async fn group(&self, id: i64) -> Result<GroupInfo> {
        let answer = self.full_group(id).await?;
        let card = self.directory.get(id);
        let raw = answer.chats.iter().find(|chat| chat_id(chat) == id);
        let mut info = GroupInfo {
            id,
            title: card.name,
            username: card.username,
            avatar: card.avatar,
            ..Default::default()
        };
        let notify = match answer.full_chat {
            tl::enums::ChatFull::Full(full) => {
                info.about = full.about;
                full.notify_settings
            }
            tl::enums::ChatFull::ChannelFull(full) => {
                info.about = full.about;
                info.members = full.participants_count.unwrap_or(0);
                info.slow_mode = full.slowmode_seconds.unwrap_or(0);
                full.notify_settings
            }
            tl::enums::ChatFull::CommunityFull(_) => bail!("Это сообщество, а не группа"),
        };
        self.rules.note(id, None, &notify);
        info.muted = self.is_muted(id, None);
        let (owner, rights, banned) = match raw.context("группа недоступна")? {
            tl::enums::Chat::Chat(chat) => {
                info.members = chat.participants_count;
                (chat.creator, &chat.admin_rights, &chat.default_banned_rights)
            }
            tl::enums::Chat::Channel(chat) => {
                info.supergroup = true;
                info.forum = chat.forum;
                (chat.creator, &chat.admin_rights, &chat.default_banned_rights)
            }
            _ => bail!("Группа недоступна"),
        };
        info.permissions = allowed(banned.as_ref());
        info.owner = owner;
        let mine = rights.as_ref().map(|tl::enums::ChatAdminRights::Rights(rights)| rights);
        let may = |right: fn(&tl::types::ChatAdminRights) -> bool| owner || mine.is_some_and(right);
        // То, что разрешено всем участникам, разрешено и нам.
        info.can_edit = may(|r| r.change_info) || info.permissions.info;
        info.can_invite = may(|r| r.invite_users) || info.permissions.invite;
        info.can_restrict = may(|r| r.ban_users);
        info.can_promote = may(|r| r.add_admins);
        Ok(info)
    }

    async fn full_group(&self, id: i64) -> Result<tl::types::messages::ChatFull> {
        let peer = self.peer(id).await?;
        let tl::enums::messages::ChatFull::Full(answer) = if peer.id.kind() == PeerKind::Channel {
            let request = tl::functions::channels::GetFullChannel { channel: peer.into() };
            self.client.invoke(&request).await?
        } else {
            let request =
                tl::functions::messages::GetFullChat { chat_id: peer.id.bare_id_unchecked() };
            self.client.invoke(&request).await?
        };
        self.remember(&answer.users, &answer.chats).await;
        Ok(answer)
    }

    /// До двухсот участников с ролями: сначала владелец и админы.
    pub async fn group_members(&self, id: i64) -> Result<Vec<GroupMember>> {
        let peer = self.peer(id).await?;
        let roles: Vec<(i64, Role, Option<String>)> = if peer.id.kind() == PeerKind::Channel {
            let mut roles = Vec::new();
            // Среди «недавних» админов может не оказаться, поэтому спрашиваем их отдельно.
            for filter in [
                tl::enums::ChannelParticipantsFilter::ChannelParticipantsAdmins,
                tl::enums::ChannelParticipantsFilter::ChannelParticipantsRecent,
            ] {
                let request = tl::functions::channels::GetParticipants {
                    channel: peer.into(),
                    filter,
                    offset: 0,
                    limit: 200,
                    hash: 0,
                };
                if let tl::enums::channels::ChannelParticipants::Participants(answer) =
                    self.client.invoke(&request).await?
                {
                    self.remember(&answer.users, &answer.chats).await;
                    roles.extend(answer.participants.into_iter().filter_map(channel_role));
                }
            }
            roles
        } else {
            let tl::enums::ChatFull::Full(full) = self.full_group(id).await?.full_chat else {
                bail!("Группа недоступна");
            };
            match full.participants {
                tl::enums::ChatParticipants::Participants(list) => {
                    list.participants.into_iter().map(chat_role).collect()
                }
                tl::enums::ChatParticipants::Forbidden(_) => Vec::new(),
            }
        };
        let mut members: Vec<GroupMember> = Vec::with_capacity(roles.len());
        for (id, role, title) in roles {
            if members.iter().all(|known| known.user.id != id) {
                members.push(GroupMember { user: self.directory.get(id), role, title });
            }
        }
        members
            .sort_by_cached_key(|m| (m.role as u8, !m.user.online(), m.user.name.to_lowercase()));
        Ok(members)
    }

    pub async fn rename_group(&self, id: i64, title: &str) -> Result<()> {
        let title = title.trim().to_owned();
        if title.is_empty() {
            bail!("Название не может быть пустым");
        }
        let peer = self.peer(id).await?;
        let updates = if peer.id.kind() == PeerKind::Channel {
            let request = tl::functions::channels::EditTitle { channel: peer.into(), title };
            self.client.invoke(&request).await?
        } else {
            let chat_id = peer.id.bare_id_unchecked();
            let request = tl::functions::messages::EditChatTitle { chat_id, title };
            self.client.invoke(&request).await?
        };
        self.remember_updates(&updates).await;
        Ok(())
    }

    pub async fn describe_group(&self, id: i64, about: &str) -> Result<()> {
        let request = tl::functions::messages::EditChatAbout {
            peer: self.input_peer(id).await?,
            about: about.trim().to_owned(),
        };
        self.client.invoke(&request).await?;
        Ok(())
    }

    pub async fn set_group_permissions(&self, id: i64, allow: GroupPermissions) -> Result<()> {
        // Правила, которых нет в наших настройках, оставляем как были.
        let answer = self.full_group(id).await?;
        let raw = answer.chats.iter().find(|chat| chat_id(chat) == id);
        let current = match raw.context("группа недоступна")? {
            tl::enums::Chat::Chat(chat) => chat.default_banned_rights.clone(),
            tl::enums::Chat::Channel(chat) => chat.default_banned_rights.clone(),
            _ => None,
        };
        let request = tl::functions::messages::EditChatDefaultBannedRights {
            peer: self.input_peer(id).await?,
            banned_rights: banned(current, allow).into(),
        };
        let updates = self.client.invoke(&request).await?;
        self.remember_updates(&updates).await;
        Ok(())
    }

    pub async fn set_slow_mode(&self, id: i64, seconds: i32) -> Result<()> {
        let channel = self.input_channel(id).await?;
        self.client.invoke(&tl::functions::channels::ToggleSlowMode { channel, seconds }).await?;
        Ok(())
    }

    /// Включает темы — то есть возможность завести много каналов.
    pub async fn set_forum(&self, id: i64, enabled: bool) -> Result<()> {
        let channel = self.input_channel(id).await?;
        let request =
            tl::functions::channels::ToggleForum { channel, enabled, tabs: false, sidebar: false };
        let updates = self.client.invoke(&request).await?;
        self.remember_updates(&updates).await;
        Ok(())
    }

    /// Убирает человека из группы; `ban` — без права вернуться.
    pub async fn remove_member(&self, id: i64, user: i64, ban: bool) -> Result<()> {
        let peer = self.peer(id).await?;
        if peer.id.kind() != PeerKind::Channel {
            let request = tl::functions::messages::DeleteChatUser {
                revoke_history: false,
                chat_id: peer.id.bare_id_unchecked(),
                user_id: self.input_user(user).await?,
            };
            self.client.invoke(&request).await?;
            return Ok(());
        }
        let participant = self.input_peer(user).await?;
        let mut rights = no_bans();
        rights.view_messages = true;
        self.edit_banned(peer.into(), participant.clone(), rights).await?;
        if !ban {
            // Снятый сразу запрет и есть «удалить»: человек вышел, но может вернуться.
            self.edit_banned(peer.into(), participant, no_bans()).await?;
        }
        Ok(())
    }

    async fn edit_banned(
        &self,
        channel: tl::enums::InputChannel,
        participant: tl::enums::InputPeer,
        rights: tl::types::ChatBannedRights,
    ) -> Result<()> {
        let request = tl::functions::channels::EditBanned {
            channel,
            participant,
            banned_rights: rights.into(),
        };
        self.client.invoke(&request).await?;
        Ok(())
    }

    pub async fn set_admin(&self, id: i64, user: i64, admin: bool) -> Result<()> {
        let peer = self.peer(id).await?;
        let user_id = self.input_user(user).await?;
        if peer.id.kind() != PeerKind::Channel {
            let chat_id = peer.id.bare_id_unchecked();
            let request =
                tl::functions::messages::EditChatAdmin { chat_id, user_id, is_admin: admin };
            self.client.invoke(&request).await?;
            return Ok(());
        }
        let request = tl::functions::channels::EditAdmin {
            channel: peer.into(),
            user_id,
            admin_rights: admin_rights(admin).into(),
            rank: None,
        };
        self.client.invoke(&request).await?;
        Ok(())
    }

    pub async fn set_group_photo(&self, id: i64, name: &str, data: Vec<u8>) -> Result<()> {
        let size = data.len();
        let mut data = std::io::Cursor::new(data);
        let file = self.client.upload_stream(&mut data, size, name.to_owned()).await?;
        let photo = tl::types::InputChatUploadedPhoto {
            file: Some(file.raw),
            video: None,
            video_start_ts: None,
            video_emoji_markup: None,
        };
        let peer = self.peer(id).await?;
        let updates = if peer.id.kind() == PeerKind::Channel {
            let request =
                tl::functions::channels::EditPhoto { channel: peer.into(), photo: photo.into() };
            self.client.invoke(&request).await?
        } else {
            let chat_id = peer.id.bare_id_unchecked();
            let request = tl::functions::messages::EditChatPhoto { chat_id, photo: photo.into() };
            self.client.invoke(&request).await?
        };
        self.remember_updates(&updates).await;
        Ok(())
    }
}

fn channel_role(raw: tl::enums::ChannelParticipant) -> Option<(i64, Role, Option<String>)> {
    use tl::enums::ChannelParticipant as P;
    Some(match raw {
        P::Participant(p) => (p.user_id, Role::Member, p.rank),
        P::ParticipantSelf(p) => (p.user_id, Role::Member, p.rank),
        P::Creator(p) => (p.user_id, Role::Owner, p.rank),
        P::Admin(p) => (p.user_id, Role::Admin, p.rank),
        P::Banned(_) | P::Left(_) => return None,
    })
}

fn chat_role(raw: tl::enums::ChatParticipant) -> (i64, Role, Option<String>) {
    use tl::enums::ChatParticipant as P;
    match raw {
        P::Participant(p) => (p.user_id, Role::Member, p.rank),
        P::Creator(p) => (p.user_id, Role::Owner, p.rank),
        P::Admin(p) => (p.user_id, Role::Admin, p.rank),
    }
}

/// Обычный набор админа: порядок и каналы, но не раздача прав.
fn admin_rights(admin: bool) -> tl::types::ChatAdminRights {
    tl::types::ChatAdminRights {
        change_info: admin,
        post_messages: false,
        edit_messages: false,
        delete_messages: admin,
        ban_users: admin,
        invite_users: admin,
        pin_messages: admin,
        add_admins: false,
        anonymous: false,
        manage_call: admin,
        other: admin,
        manage_topics: admin,
        post_stories: false,
        edit_stories: false,
        delete_stories: false,
        manage_direct_messages: false,
        manage_ranks: false,
        manage_linked_peers: false,
        manage_welcome_messages: false,
    }
}

fn no_bans() -> tl::types::ChatBannedRights {
    tl::types::ChatBannedRights {
        view_messages: false,
        send_messages: false,
        send_media: false,
        send_stickers: false,
        send_gifs: false,
        send_games: false,
        send_inline: false,
        embed_links: false,
        send_polls: false,
        change_info: false,
        invite_users: false,
        pin_messages: false,
        manage_topics: false,
        send_photos: false,
        send_videos: false,
        send_roundvideos: false,
        send_audios: false,
        send_voices: false,
        send_docs: false,
        send_plain: false,
        edit_rank: false,
        send_reactions: false,
        manage_linked_peers: false,
        until_date: FOREVER,
    }
}

fn allowed(banned: Option<&tl::enums::ChatBannedRights>) -> GroupPermissions {
    let nothing = no_bans();
    let banned = match banned {
        Some(tl::enums::ChatBannedRights::Rights(rights)) => rights,
        None => &nothing,
    };
    let media = banned.send_media
        || (banned.send_photos && banned.send_videos && banned.send_docs && banned.send_voices);
    GroupPermissions {
        text: !banned.send_messages && !banned.send_plain,
        media: !media,
        stickers: !banned.send_stickers,
        links: !banned.embed_links,
        polls: !banned.send_polls,
        invite: !banned.invite_users,
        pin: !banned.pin_messages,
        info: !banned.change_info,
        topics: !banned.manage_topics,
    }
}

/// Меняет только то, что человек переключил: частичные запреты Telegram не затираются.
fn banned(
    current: Option<tl::enums::ChatBannedRights>,
    allow: GroupPermissions,
) -> tl::types::ChatBannedRights {
    let before = allowed(current.as_ref());
    let mut rights = match current {
        Some(tl::enums::ChatBannedRights::Rights(rights)) => rights,
        None => no_bans(),
    };
    rights.view_messages = false;
    if allow.text != before.text {
        rights.send_messages = false;
        rights.send_plain = !allow.text;
    }
    if allow.media != before.media {
        rights.send_media = false;
        for right in [
            &mut rights.send_photos,
            &mut rights.send_videos,
            &mut rights.send_roundvideos,
            &mut rights.send_audios,
            &mut rights.send_voices,
            &mut rights.send_docs,
        ] {
            *right = !allow.media;
        }
    }
    if allow.stickers != before.stickers {
        rights.send_stickers = !allow.stickers;
        rights.send_gifs = !allow.stickers;
        rights.send_games = !allow.stickers;
        rights.send_inline = !allow.stickers;
    }
    rights.embed_links = !allow.links;
    rights.send_polls = !allow.polls;
    rights.invite_users = !allow.invite;
    rights.pin_messages = !allow.pin;
    rights.change_info = !allow.info;
    rights.manage_topics = !allow.topics;
    rights
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untouched_restrictions_survive() {
        let mut current = no_bans();
        current.send_videos = true;
        current.pin_messages = true;
        let before = allowed(Some(&current.clone().into()));
        assert!(before.media && !before.pin && before.text);
        let after = banned(Some(current.into()), GroupPermissions { text: false, ..before });
        assert!(after.send_videos, "отдельный запрет видео остался");
        assert!(after.send_plain && !after.send_messages && after.pin_messages);
        assert_eq!(allowed(Some(&after.into())), GroupPermissions { text: false, ..before });
    }

    #[test]
    fn media_switch_covers_every_kind() {
        let before = allowed(None);
        let off = banned(None, GroupPermissions { media: false, ..before });
        assert!(off.send_photos && off.send_voices && off.send_docs && !off.send_plain);
        let on = banned(Some(off.into()), before);
        assert_eq!(allowed(Some(&on.clone().into())), before);
        assert!(!on.send_photos && !on.send_voices);
    }
}
