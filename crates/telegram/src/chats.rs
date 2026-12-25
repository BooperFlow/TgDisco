use std::io::Cursor;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use grammers_client::media::{Attribute, Media};
use grammers_client::message::{InputMessage, InputReactions};
use grammers_client::peer::Peer;
use grammers_session::types::{ChannelState, PeerId, PeerKind};
use grammers_tl_types as tl;
use tgd_shared::{
    AppEvent, Attachment, AttachmentKind, DirectChat, Entity, EntityKind, Message, Overview,
    Reaction, ReplyPreview, Server, ServerChannels, TextChannel, User, VoiceChannel, pack_waveform,
    unpack_waveform,
};
use tl::enums::MessageEntity as E;

use crate::directory::chat_id;
use crate::media::{frame_key, message_key};
use crate::{Telegram, dialog_id, markup, random_id, rooms};

/// Тема «General» есть в каждом форуме; писать в неё надо как в группу без тем.
pub(crate) const GENERAL_TOPIC: i32 = 1;

const DIALOG_LIMIT: usize = 300;
const PAGE: i32 = 50;
/// Под этим номером Telegram держит архив.
const ARCHIVE: i32 = 1;

impl Telegram {
    pub async fn overview(&self) -> Result<Overview> {
        let mut overview = Overview::default();
        let mut channels = Vec::new();
        let mut dialogs = self.client.iter_dialogs().limit(DIALOG_LIMIT);
        while let Some(dialog) = dialogs.next().await? {
            let card = self.directory.remember_peer(&dialog.peer);
            let tl::enums::Dialog::Dialog(raw) = &dialog.raw else { continue };
            self.rules.note(card.id, None, &raw.notify_settings);
            let (unread, mentions) = (raw.unread_count, raw.unread_mentions_count);
            let archived = raw.folder_id == Some(ARCHIVE);
            if let Peer::Channel(_) = &dialog.peer {
                self.rules.note_broadcast(card.id);
            }
            match &dialog.peer {
                Peer::User(user) if !user.is_self() && !user.deleted() => {
                    let last = dialog.last_message.as_ref().map(|m| self.convert(&m.raw));
                    overview.directs.push(DirectChat {
                        id: card.id,
                        user: card,
                        unread,
                        last_message: last.map(|m| preview(&m)).unwrap_or_default(),
                        muted: self.is_muted(dialog_id(dialog.peer.id()), None),
                        archived,
                        last_id: raw.top_message,
                        pinned: raw.pinned,
                    });
                }
                Peer::Group(group) if !rooms::is_room_title(&card.name) => {
                    if let (PeerKind::Channel, Some(pts)) = (dialog.peer.id().kind(), raw.pts) {
                        let id = dialog.peer.id().bare_id_unchecked();
                        channels.push(ChannelState { id, pts });
                    }
                    if let Some(facts) = GroupFacts::of(&group.raw) {
                        overview.servers.push(Server {
                            id: card.id,
                            title: card.name,
                            avatar: card.avatar,
                            unread,
                            mentions,
                            forum: facts.forum,
                            can_manage: facts.can_manage,
                            call_active: facts.call_active,
                            muted: self.is_muted(dialog_id(dialog.peer.id()), None),
                            archived,
                            last_id: raw.top_message,
                        });
                    }
                }
                _ => {}
            }
        }
        let ids = overview.directs.iter().map(|d| d.id);
        self.listed.write().extend(ids.chain(overview.servers.iter().map(|s| s.id)));
        self.know_channels(channels);
        Ok(overview)
    }

    /// Имена и аватары с прошлого раза: пока свежих нет, уведомлениям хватит и их.
    pub fn recall(&self, me: &User, known: &Overview) {
        self.directory.set_me(me.id);
        self.directory.recall(me.clone());
        known.directs.iter().for_each(|direct| self.directory.recall(direct.user.clone()));
        for server in &known.servers {
            self.directory.recall(User {
                id: server.id,
                name: server.title.clone(),
                username: None,
                seen: Default::default(),
                bot: false,
                avatar: server.avatar.clone(),
            });
        }
    }

    pub async fn channels(&self, server_id: i64) -> Result<ServerChannels> {
        let peer = self.peer(server_id).await?;
        let topics =
            if peer.id.kind() == PeerKind::Channel { self.topics(server_id).await? } else { None };

        let mut channels = ServerChannels { text: Vec::new(), voice: Vec::new() };
        channels.voice.push(VoiceChannel {
            server_id,
            topic_id: None,
            name: self.known_call_title(server_id).unwrap_or_else(|| "Общий".into()),
            room_id: Some(server_id),
            active: false,
            participants: Vec::new(),
        });
        let Some(topics) = topics else {
            channels.text.push(TextChannel {
                server_id,
                topic_id: None,
                name: "общий".into(),
                unread: 0,
                mentions: 0,
                closed: false,
                muted: self.is_muted(server_id, None),
            });
            return Ok(channels);
        };
        for topic in topics {
            if let Some(name) = rooms::voice_topic_name(&topic.title) {
                let room_id = self.room_of(server_id, &topic).await.unwrap_or_else(|error| {
                    tracing::warn!("комната «{name}»: {error:#}");
                    None
                });
                channels.voice.push(VoiceChannel {
                    server_id,
                    topic_id: Some(topic.id),
                    name: name.into(),
                    room_id,
                    active: false,
                    participants: Vec::new(),
                });
            } else if !topic.hidden {
                self.rules.note(server_id, Some(topic.id), &topic.notify_settings);
                self.rules.note_topic(server_id, topic.id, &topic.title);
                channels.text.push(TextChannel {
                    server_id,
                    topic_id: Some(topic.id),
                    name: topic.title,
                    unread: topic.unread_count,
                    mentions: topic.unread_mentions_count,
                    closed: topic.closed,
                    muted: self.is_muted(server_id, Some(topic.id)),
                });
            }
        }
        // «General» сверху, остальное — в порядке создания, чтобы каналы не прыгали.
        channels.text.sort_by_key(|c| c.topic_id);
        channels.voice.sort_by_key(|c| c.topic_id);
        Ok(channels)
    }

    /// `None`, если темы в группе выключены.
    async fn topics(&self, server_id: i64) -> Result<Option<Vec<tl::types::ForumTopic>>> {
        let request = tl::functions::messages::GetForumTopics {
            peer: self.input_peer(server_id).await?,
            q: None,
            offset_date: 0,
            offset_id: 0,
            offset_topic: 0,
            limit: 100,
        };
        let answer = match self.client.invoke(&request).await {
            Err(error) if error.is("CHANNEL_FORUM_MISSING") => return Ok(None),
            answer => answer?,
        };
        let tl::enums::messages::ForumTopics::Topics(answer) = answer;
        self.remember(&answer.users, &answer.chats).await;
        let topics = answer
            .topics
            .into_iter()
            .filter_map(|topic| match topic {
                tl::enums::ForumTopic::Topic(topic) => Some(topic),
                tl::enums::ForumTopic::Deleted(_) => None,
            })
            .collect();
        Ok(Some(topics))
    }

    /// Страница истории, от старых к новым; `before` — id, раньше которого читать.
    pub async fn history(
        &self,
        chat: i64,
        topic: Option<i32>,
        before: Option<i32>,
    ) -> Result<Vec<Message>> {
        let peer = self.input_peer(chat).await?;
        let offset_id = before.unwrap_or(0);
        let answer = match topic {
            Some(topic) => self.replies(peer, topic, offset_id, 0, PAGE).await?,
            None => {
                self.client
                    .invoke(&tl::functions::messages::GetHistory {
                        peer,
                        offset_id,
                        offset_date: 0,
                        add_offset: 0,
                        limit: PAGE,
                        max_id: 0,
                        min_id: 0,
                        hash: 0,
                    })
                    .await?
            }
        };
        let mut messages: Vec<Message> = self
            .unpack(answer)
            .await
            .iter()
            .filter(|m| !matches!(m, tl::enums::Message::Empty(_)))
            .map(|m| self.convert(m))
            .collect();
        messages.reverse();
        fill_reply_previews(&mut messages);
        Ok(messages)
    }

    pub(crate) async fn replies(
        &self,
        peer: tl::enums::InputPeer,
        topic: i32,
        offset_id: i32,
        add_offset: i32,
        limit: i32,
    ) -> Result<tl::enums::messages::Messages> {
        let request = tl::functions::messages::GetReplies {
            peer,
            msg_id: topic,
            offset_id,
            offset_date: 0,
            add_offset,
            limit,
            max_id: 0,
            min_id: 0,
            hash: 0,
        };
        Ok(self.client.invoke(&request).await?)
    }

    pub(crate) async fn unpack(
        &self,
        answer: tl::enums::messages::Messages,
    ) -> Vec<tl::enums::Message> {
        use tl::enums::messages::Messages as M;
        let (messages, users, chats) = match answer {
            M::Messages(m) => (m.messages, m.users, m.chats),
            M::Slice(m) => (m.messages, m.users, m.chats),
            M::ChannelMessages(m) => (m.messages, m.users, m.chats),
            M::NotModified(_) => return Vec::new(),
        };
        self.remember(&users, &chats).await;
        messages
    }

    pub async fn send_text(
        &self,
        chat: i64,
        topic: Option<i32>,
        reply_to: Option<i32>,
        text: &str,
    ) -> Result<Message> {
        let (text, entities) = markup::parse(text.trim());
        if text.is_empty() {
            bail!("Сообщение пустое");
        }
        let message = InputMessage::new().text(text).fmt_entities(entities).link_preview(true);
        self.send(chat, topic, reply_to, message).await
    }

    /// `plain` — фото уйдёт файлом, без пережатия.
    #[expect(clippy::too_many_arguments)]
    pub async fn send_file(
        &self,
        chat: i64,
        topic: Option<i32>,
        reply_to: Option<i32>,
        name: &str,
        data: Vec<u8>,
        caption: &str,
        plain: bool,
    ) -> Result<Message> {
        if data.is_empty() {
            bail!("Файл пустой");
        }
        let mime = mime_guess::from_path(name).first_or_octet_stream();
        let size = data.len();
        let uploaded =
            self.client.upload_stream(&mut Cursor::new(data), size, name.to_owned()).await?;
        let (caption, entities) = markup::parse(caption.trim());
        let message = InputMessage::new().text(caption).fmt_entities(entities);
        // Telegram принимает как фото только эти форматы и не больше 10 МБ.
        let photo = !plain
            && matches!(mime.essence_str(), "image/jpeg" | "image/png" | "image/webp")
            && size < 10 * 1024 * 1024;
        let message = if photo {
            message.photo(uploaded)
        } else {
            message.mime_type(mime.essence_str()).document(uploaded)
        };
        self.send(chat, topic, reply_to, message).await
    }

    /// `ogg` — Opus в контейнере Ogg, моно 48 кГц: иначе Telegram покажет файл, а не голосовое.
    pub async fn send_voice(
        &self,
        chat: i64,
        topic: Option<i32>,
        reply_to: Option<i32>,
        ogg: Vec<u8>,
        seconds: u32,
        levels: &[u8],
    ) -> Result<Message> {
        let size = ogg.len();
        let uploaded =
            self.client.upload_stream(&mut Cursor::new(ogg), size, "voice.ogg".into()).await?;
        let message = InputMessage::new().mime_type("audio/ogg").document(uploaded).attribute(
            Attribute::Voice {
                duration: Duration::from_secs(seconds.into()),
                waveform: Some(pack_waveform(levels)),
            },
        );
        self.send(chat, topic, reply_to, message).await
    }

    /// Отмечает голосовое или видеосообщение прослушанным.
    pub async fn mark_heard(&self, chat: i64, id: i32) -> Result<()> {
        let peer = self.peer(chat).await?;
        if peer.id.kind() == PeerKind::Channel {
            let request =
                tl::functions::channels::ReadMessageContents { channel: peer.into(), id: vec![id] };
            self.client.invoke(&request).await?;
        } else {
            let request = tl::functions::messages::ReadMessageContents { id: vec![id] };
            self.client.invoke(&request).await?;
        }
        Ok(())
    }

    /// Убирает чат в архив Telegram или достаёт из него.
    pub async fn set_archived(&self, chat: i64, archived: bool) -> Result<()> {
        let folder = tl::types::InputFolderPeer {
            peer: self.input_peer(chat).await?,
            folder_id: if archived { ARCHIVE } else { 0 },
        };
        let request = tl::functions::folders::EditPeerFolders { folder_peers: vec![folder.into()] };
        self.client.invoke(&request).await?;
        Ok(())
    }

    pub(crate) async fn send(
        &self,
        chat: i64,
        topic: Option<i32>,
        reply_to: Option<i32>,
        message: InputMessage,
    ) -> Result<Message> {
        // Ответ на первое сообщение темы и есть отправка в тему.
        let anchor = reply_to.or(topic.filter(|t| *t != GENERAL_TOPIC));
        let sent =
            self.client.send_message(self.peer(chat).await?, message.reply_to(anchor)).await?;
        let mut sent = self.convert(&sent.raw);
        sent.topic_id = topic;
        Ok(sent)
    }

    pub async fn edit(&self, chat: i64, id: i32, text: &str) -> Result<()> {
        let (text, entities) = markup::parse(text.trim());
        let message = InputMessage::new().text(text).fmt_entities(entities).link_preview(true);
        self.client.edit_message(self.peer(chat).await?, id, message).await?;
        Ok(())
    }

    pub async fn delete(&self, chat: i64, id: i32) -> Result<()> {
        let removed = self.client.delete_messages(self.peer(chat).await?, &[id]).await?;
        if removed == 0 {
            bail!("Удалить это сообщение нельзя");
        }
        Ok(())
    }

    /// `None` убирает реакцию.
    pub async fn react(&self, chat: i64, id: i32, emoji: Option<&str>) -> Result<()> {
        let custom = emoji.and_then(Reaction::custom_id).and_then(|id| id.parse().ok());
        let reaction = match (custom, emoji) {
            (Some(id), _) => InputReactions::custom_emoji(id),
            (None, Some(emoji)) => InputReactions::emoticon(emoji),
            (None, None) => InputReactions::remove(),
        };
        self.client.send_reactions(self.peer(chat).await?, id, reaction).await?;
        Ok(())
    }

    pub async fn mark_read(&self, chat: i64, topic: Option<i32>, up_to: i32) -> Result<()> {
        match topic {
            Some(topic) => {
                self.client
                    .invoke(&tl::functions::messages::ReadDiscussion {
                        peer: self.input_peer(chat).await?,
                        msg_id: topic,
                        read_max_id: up_to,
                    })
                    .await?;
            }
            // Только до показанного: пришедшее следом человек ещё не видел.
            None => match self.input_peer(chat).await? {
                tl::enums::InputPeer::Channel(peer) => {
                    let channel = tl::types::InputChannel {
                        channel_id: peer.channel_id,
                        access_hash: peer.access_hash,
                    };
                    let request = tl::functions::channels::ReadHistory {
                        channel: channel.into(),
                        max_id: up_to,
                    };
                    self.client.invoke(&request).await?;
                }
                peer => {
                    let request = tl::functions::messages::ReadHistory { peer, max_id: up_to };
                    self.client.invoke(&request).await?;
                }
            },
        }
        Ok(())
    }

    pub async fn typing(&self, chat: i64, topic: Option<i32>) -> Result<()> {
        self.client
            .invoke(&tl::functions::messages::SetTyping {
                peer: self.input_peer(chat).await?,
                top_msg_id: topic,
                action: tl::enums::SendMessageAction::SendMessageTypingAction,
            })
            .await?;
        Ok(())
    }

    /// До двухсот участников сервера; сначала те, кто в сети.
    pub async fn members(&self, server_id: i64) -> Result<Vec<User>> {
        let peer = self.peer(server_id).await?;
        let users = if peer.id.kind() == PeerKind::Channel {
            let answer = self
                .client
                .invoke(&tl::functions::channels::GetParticipants {
                    channel: peer.into(),
                    filter: tl::enums::ChannelParticipantsFilter::ChannelParticipantsRecent,
                    offset: 0,
                    limit: 200,
                    hash: 0,
                })
                .await?;
            match answer {
                tl::enums::channels::ChannelParticipants::Participants(p) => p.users,
                tl::enums::channels::ChannelParticipants::NotModified => Vec::new(),
            }
        } else {
            let request =
                tl::functions::messages::GetFullChat { chat_id: peer.id.bare_id_unchecked() };
            let tl::enums::messages::ChatFull::Full(full) = self.client.invoke(&request).await?;
            full.users
        };
        self.remember(&users, &[]).await;
        let mut members: Vec<User> =
            users.iter().map(|user| self.directory.remember_user(user)).collect();
        members.sort_by_cached_key(|u| (!u.online(), u.bot, u.name.to_lowercase()));
        Ok(members)
    }

    /// Создаёт супергруппу с темами — новый сервер.
    pub async fn create_server(&self, title: &str) -> Result<i64> {
        let title = title.trim();
        if title.is_empty() {
            bail!("Введите название");
        }
        let id = self.create_group(title, "Сервер TgDisco", true).await?;
        let toggle = tl::functions::channels::ToggleForum {
            channel: self.input_channel(id).await?,
            enabled: true,
            tabs: false,
            sidebar: false,
        };
        match self.client.invoke(&toggle).await {
            // Темы уже включены при создании.
            Err(error) if !error.is("CHAT_NOT_MODIFIED") => return Err(error.into()),
            _ => {}
        }
        Ok(id)
    }

    pub(crate) async fn create_group(&self, title: &str, about: &str, forum: bool) -> Result<i64> {
        let updates = self
            .client
            .invoke(&tl::functions::channels::CreateChannel {
                broadcast: false,
                megagroup: true,
                for_import: false,
                forum,
                title: title.into(),
                about: about.into(),
                geo_point: None,
                address: None,
                ttl_period: None,
            })
            .await?;
        self.remember_updates(&updates)
            .await
            .into_iter()
            .next()
            .context("Telegram не вернул созданную группу")
    }

    pub async fn create_text_channel(&self, server_id: i64, name: &str) -> Result<i32> {
        let name = name.trim();
        if name.is_empty() {
            bail!("Введите название");
        }
        if rooms::voice_topic_name(name).is_some() {
            bail!("Название не может начинаться с 🔊");
        }
        self.create_topic(server_id, name).await
    }

    pub(crate) async fn create_topic(&self, server_id: i64, title: &str) -> Result<i32> {
        let updates = self
            .client
            .invoke(&tl::functions::messages::CreateForumTopic {
                title_missing: false,
                peer: self.input_peer(server_id).await?,
                title: title.into(),
                icon_color: None,
                icon_emoji_id: None,
                random_id: random_id(),
                send_as: None,
            })
            .await?;
        self.remember_updates(&updates).await;
        // Id темы — это id служебного сообщения о её создании.
        updates_of(&updates)
            .iter()
            .find_map(|update| match update {
                tl::enums::Update::MessageId(update) => Some(update.id),
                tl::enums::Update::NewChannelMessage(update) => Some(update.message.id()),
                _ => None,
            })
            .context("Telegram не вернул созданную тему")
    }

    /// Переименовывает канал для всех. `topic` пуст у каналов, которые есть в группе и без тем.
    pub async fn rename_channel(
        &self,
        server_id: i64,
        topic: Option<i32>,
        voice: bool,
        name: &str,
    ) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            bail!("Введите название");
        }
        if rooms::voice_topic_name(name).is_some() {
            bail!("Название не может начинаться с 🔊");
        }
        match (topic, voice) {
            (None, true) => self.rename_call(server_id, name).await?,
            (Some(topic), true) => {
                self.edit_topic(server_id, topic, &rooms::voice_title(name)).await?;
                self.rename_room(server_id, topic, name).await;
            }
            (Some(topic), false) => self.edit_topic(server_id, topic, name).await?,
            (None, false) => {
                if self.peer(server_id).await?.id.kind() != PeerKind::Channel {
                    bail!(
                        "Это простая группа, и канал в ней всегда один. Откройте новичкам историю \
                         переписки в официальном Telegram: группа станет супергруппой, и каналы \
                         можно будет называть"
                    );
                }
                // Имя бывает только у темы, поэтому сначала включаем их.
                self.set_forum(server_id, true).await?;
                self.edit_topic(server_id, GENERAL_TOPIC, name).await?;
                self.emit(AppEvent::ServersChanged);
            }
        }
        self.emit(AppEvent::ChannelsChanged { server_id });
        Ok(())
    }

    async fn edit_topic(&self, server_id: i64, topic_id: i32, title: &str) -> Result<()> {
        let request = tl::functions::messages::EditForumTopic {
            peer: self.input_peer(server_id).await?,
            topic_id,
            title: Some(title.chars().take(128).collect()),
            icon_emoji_id: None,
            closed: None,
            hidden: None,
        };
        let updates = self.client.invoke(&request).await?;
        self.remember_updates(&updates).await;
        Ok(())
    }

    pub async fn invite_link(&self, chat: i64) -> Result<String> {
        let answer = self
            .client
            .invoke(&tl::functions::messages::ExportChatInvite {
                legacy_revoke_permanent: false,
                request_needed: false,
                peer: self.input_peer(chat).await?,
                expire_date: None,
                usage_limit: None,
                title: None,
                subscription_pricing: None,
            })
            .await?;
        match answer {
            tl::enums::ExportedChatInvite::ChatInviteExported(invite) => Ok(invite.link),
            _ => bail!("В эту группу вступают по заявкам"),
        }
    }

    /// Вступает по ссылке `t.me/+…`, `t.me/joinchat/…`, `t.me/name` или `@name`.
    pub async fn join_server(&self, link: &str) -> Result<i64> {
        match JoinTarget::parse(link).context("Не похоже на ссылку Telegram")? {
            JoinTarget::Invite(hash) => self.accept_invite(&hash).await,
            JoinTarget::Username(name) => {
                let peer =
                    self.client.resolve_username(&name).await?.context("Группа не найдена")?;
                if !matches!(peer, Peer::Group(_)) {
                    bail!("Это не группа");
                }
                self.directory.remember_peer(&peer);
                let reference = peer
                    .to_ref()
                    .await
                    .map_err(anyhow::Error::from_boxed)?
                    .context("Группа недоступна")?;
                self.client.join_chat(reference).await?;
                Ok(dialog_id(peer.id()))
            }
        }
    }

    pub(crate) async fn accept_invite(&self, hash: &str) -> Result<i64> {
        use tl::enums::messages::ChatInviteJoinResult as Joined;
        let request = tl::functions::messages::ImportChatInvite { hash: hash.into() };
        match self.client.invoke(&request).await {
            Ok(Joined::Ok(joined)) => self
                .remember_updates(&joined.updates)
                .await
                .into_iter()
                .next()
                .context("Telegram не вернул группу"),
            Ok(Joined::WebView(_)) => {
                bail!("Группа просит пройти проверку — вступите в неё через Telegram")
            }
            Err(error) if error.is("USER_ALREADY_PARTICIPANT") => {
                self.invited_chat(hash).await?.context("Группа недоступна")
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Чат по приглашению, если мы уже в нём.
    pub(crate) async fn invited_chat(&self, hash: &str) -> Result<Option<i64>> {
        let request = tl::functions::messages::CheckChatInvite { hash: hash.into() };
        match self.client.invoke(&request).await? {
            tl::enums::ChatInvite::Already(invite) => {
                self.remember(&[], std::slice::from_ref(&invite.chat)).await;
                Ok(Some(chat_id(&invite.chat)))
            }
            _ => Ok(None),
        }
    }

    pub async fn leave_server(&self, server_id: i64) -> Result<()> {
        self.client.delete_dialog(self.peer(server_id).await?).await?;
        Ok(())
    }

    /// Запоминает людей и чаты из ответа: и карточки, и право к ним обращаться.
    pub(crate) async fn remember(&self, users: &[tl::enums::User], chats: &[tl::enums::Chat]) {
        use grammers_session::Session;
        let mut peers = Vec::with_capacity(users.len() + chats.len());
        for user in users {
            self.directory.remember_user(user);
            peers.push(Peer::User(grammers_client::peer::User::from_raw(
                &self.client,
                user.clone(),
            )));
        }
        for chat in chats {
            self.directory.remember_chat(chat);
            peers.push(Peer::from_raw(&self.client, chat.clone()));
        }
        let infos = peers.iter().map(Into::into).collect();
        if let Err(error) = self.session.cache_peers(infos).await {
            tracing::warn!("кэш собеседников: {error}");
        }
    }

    /// То же для ответа-обновления; возвращает id упомянутых чатов.
    pub(crate) async fn remember_updates(&self, updates: &tl::enums::Updates) -> Vec<i64> {
        let (users, chats) = match updates {
            tl::enums::Updates::Updates(u) => (&u.users, &u.chats),
            tl::enums::Updates::Combined(u) => (&u.users, &u.chats),
            _ => return Vec::new(),
        };
        self.remember(users, chats).await;
        chats.iter().map(chat_id).collect()
    }

    pub(crate) fn convert(&self, raw: &tl::enums::Message) -> Message {
        let me = self.directory.me();
        match raw {
            tl::enums::Message::Empty(empty) => Message {
                id: empty.id,
                chat_id: empty.peer_id.clone().map(dialog_id).unwrap_or_default(),
                topic_id: None,
                author: self.directory.get(0),
                text: String::new(),
                entities: Vec::new(),
                date: 0,
                edited: false,
                outgoing: false,
                mentioned: false,
                silent: false,
                reply_to: None,
                attachment: None,
                reactions: Vec::new(),
                service: true,
                pins: false,
                missed_call: false,
            },
            tl::enums::Message::Message(m) => {
                let chat_id = dialog_id(m.peer_id.clone());
                let author = author_id(m.from_id.as_ref(), chat_id, m.out, me);
                let (topic_id, reply_id) = thread(m.reply_to.as_ref());
                Message {
                    id: m.id,
                    chat_id,
                    topic_id,
                    author: self.directory.get(author),
                    text: m.message.clone(),
                    entities: m.entities.iter().flatten().filter_map(convert_entity).collect(),
                    date: m.date.into(),
                    edited: m.edit_date.is_some() && !m.edit_hide,
                    outgoing: m.out,
                    mentioned: m.mentioned,
                    silent: m.silent,
                    reply_to: reply_id.map(|id| ReplyPreview {
                        id,
                        author: String::new(),
                        text: String::new(),
                    }),
                    attachment: m
                        .media
                        .clone()
                        .and_then(|media| attachment(media, chat_id, m.id, m.media_unread)),
                    reactions: m.reactions.as_ref().map(reactions).unwrap_or_default(),
                    service: false,
                    pins: false,
                    missed_call: false,
                }
            }
            tl::enums::Message::Service(m) => {
                let chat_id = dialog_id(m.peer_id.clone());
                let author = author_id(m.from_id.as_ref(), chat_id, m.out, me);
                let topic_id = match m.action {
                    tl::enums::MessageAction::TopicCreate(_) => Some(m.id),
                    _ => thread(m.reply_to.as_ref()).0,
                };
                Message {
                    id: m.id,
                    chat_id,
                    topic_id,
                    author: self.directory.get(author),
                    text: service_text(&m.action),
                    entities: Vec::new(),
                    date: m.date.into(),
                    edited: false,
                    outgoing: m.out,
                    mentioned: false,
                    silent: m.silent,
                    reply_to: None,
                    attachment: None,
                    reactions: Vec::new(),
                    service: true,
                    pins: matches!(m.action, tl::enums::MessageAction::PinMessage),
                    missed_call: !m.out
                        && matches!(&m.action, tl::enums::MessageAction::PhoneCall(call)
                        if matches!(call.reason, Some(tl::enums::PhoneCallDiscardReason::Missed))),
                }
            }
        }
    }
}

pub(crate) fn updates_of(updates: &tl::enums::Updates) -> &[tl::enums::Update] {
    match updates {
        tl::enums::Updates::Updates(u) => &u.updates,
        tl::enums::Updates::Combined(u) => &u.updates,
        _ => &[],
    }
}

struct GroupFacts {
    forum: bool,
    can_manage: bool,
    call_active: bool,
}

impl GroupFacts {
    /// `None` — группа недоступна: из неё вышли или она переехала в супергруппу.
    fn of(chat: &tl::enums::Chat) -> Option<Self> {
        let manages = |rights: &Option<tl::enums::ChatAdminRights>| {
            rights.as_ref().is_some_and(|tl::enums::ChatAdminRights::Rights(r)| {
                r.manage_call && r.manage_topics
            })
        };
        match chat {
            tl::enums::Chat::Chat(c) if !c.left && !c.deactivated && c.migrated_to.is_none() => {
                Some(Self {
                    forum: false,
                    can_manage: c.creator || c.admin_rights.is_some(),
                    call_active: c.call_active && c.call_not_empty,
                })
            }
            tl::enums::Chat::Channel(c) if !c.left && !c.monoforum => Some(Self {
                forum: c.forum,
                can_manage: c.creator || manages(&c.admin_rights),
                call_active: c.call_active && c.call_not_empty,
            }),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq)]
enum JoinTarget {
    Invite(String),
    Username(String),
}

impl JoinTarget {
    fn parse(link: &str) -> Option<Self> {
        let link = link.trim();
        if let Some(name) = link.strip_prefix('@') {
            return username(name);
        }
        let link = link.trim_start_matches("https://").trim_start_matches("http://");
        let path = ["t.me/", "telegram.me/", "telegram.dog/"]
            .into_iter()
            .find_map(|host| link.strip_prefix(host))?;
        let path = path.split(['?', '#']).next()?;
        let hash = path.strip_prefix('+').or_else(|| path.strip_prefix("joinchat/"));
        match hash {
            Some(hash) => rooms::is_invite_hash(hash).then(|| Self::Invite(hash.into())),
            None => username(path.trim_end_matches('/')),
        }
    }
}

fn username(name: &str) -> Option<JoinTarget> {
    let valid = name.len() >= 4 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    valid.then(|| JoinTarget::Username(name.into()))
}

fn author_id(from: Option<&tl::enums::Peer>, chat: i64, out: bool, me: i64) -> i64 {
    match from {
        Some(peer) => dialog_id(PeerId::from(peer.clone())),
        None if out && chat > 0 => me,
        // Анонимный админ пишет от имени группы, в личке автор — собеседник.
        None => chat,
    }
}

/// Тема сообщения и id сообщения, на которое ответили.
fn thread(reply: Option<&tl::enums::MessageReplyHeader>) -> (Option<i32>, Option<i32>) {
    let Some(tl::enums::MessageReplyHeader::Header(header)) = reply else {
        return (None, None);
    };
    if !header.forum_topic {
        return (None, header.reply_to_msg_id);
    }
    match header.reply_to_top_id {
        Some(topic) => (Some(topic), header.reply_to_msg_id),
        // Без «верхнего» id ответ на корень темы — это просто сообщение в ней.
        None => (header.reply_to_msg_id, None),
    }
}

fn fill_reply_previews(messages: &mut [Message]) {
    let known: std::collections::HashMap<i32, (String, String)> =
        messages.iter().map(|m| (m.id, (m.author.name.clone(), preview(m)))).collect();
    for message in messages {
        if let Some(reply) = &mut message.reply_to
            && let Some((author, text)) = known.get(&reply.id)
        {
            reply.author.clone_from(author);
            reply.text.clone_from(text);
        }
    }
}

/// Одна строка о сообщении — для списка диалогов и уведомлений.
pub fn preview(message: &Message) -> String {
    let text = if !message.text.is_empty() {
        message.text.as_str()
    } else {
        match message.attachment.as_ref().map(|a| a.kind) {
            Some(AttachmentKind::Photo) => "Фото",
            Some(AttachmentKind::Video) => "Видео",
            Some(AttachmentKind::Audio) => "Аудио",
            Some(AttachmentKind::Voice) => "Голосовое сообщение",
            Some(AttachmentKind::Round) => "Видеосообщение",
            Some(AttachmentKind::Sticker) => "Стикер",
            Some(AttachmentKind::File) => "Файл",
            None => "Сообщение",
        }
    };
    text.lines().next().unwrap_or_default().chars().take(120).collect()
}

fn convert_entity(entity: &E) -> Option<Entity> {
    let kind = match entity {
        E::Bold(_) => EntityKind::Bold,
        E::Italic(_) => EntityKind::Italic,
        E::Underline(_) => EntityKind::Underline,
        E::Strike(_) => EntityKind::Strike,
        E::Code(_) => EntityKind::Code,
        E::Pre(_) => EntityKind::Pre,
        E::Spoiler(_) => EntityKind::Spoiler,
        E::Blockquote(_) => EntityKind::Quote,
        E::Mention(_) | E::MentionName(_) => EntityKind::Mention,
        E::TextUrl(e) => EntityKind::Link(e.url.clone()),
        // Адрес — сам текст, интерфейс возьмёт его оттуда.
        E::Url(_) => EntityKind::Link(String::new()),
        E::CustomEmoji(e) => EntityKind::Emoji(e.document_id.to_string()),
        _ => return None,
    };
    Some(Entity {
        offset: entity.offset().try_into().ok()?,
        length: entity.length().try_into().ok()?,
        kind,
    })
}

fn attachment(
    media: tl::enums::MessageMedia,
    chat: i64,
    id: i32,
    unheard: bool,
) -> Option<Attachment> {
    let photo_size = photo_size(&media);
    let sound = SoundFacts::of(&media);
    let media = Media::from_raw(media)?;
    let mut attachment = Attachment {
        kind: AttachmentKind::File,
        name: String::new(),
        mime: "application/octet-stream".into(),
        size: media.size().unwrap_or(0) as u64,
        width: None,
        height: None,
        duration: sound.duration,
        waveform: sound.waveform,
        unheard: false,
        preview: None,
        key: message_key(chat, id),
    };
    match &media {
        Media::Photo(_) => {
            attachment.kind = AttachmentKind::Photo;
            attachment.name = format!("photo_{id}.jpg");
            attachment.mime = "image/jpeg".into();
            attachment.width = photo_size.map(|s| s.0);
            attachment.height = photo_size.map(|s| s.1);
        }
        Media::Document(document) => {
            if let Some(mime) = document.mime_type() {
                attachment.mime = mime.to_owned();
            }
            attachment.kind = match attachment.mime.split('/').next() {
                _ if sound.voice => AttachmentKind::Voice,
                _ if sound.round => AttachmentKind::Round,
                Some("video") => AttachmentKind::Video,
                Some("audio") => AttachmentKind::Audio,
                Some("image") => AttachmentKind::Photo,
                _ => AttachmentKind::File,
            };
            attachment.unheard = unheard && (sound.voice || sound.round);
            if matches!(attachment.kind, AttachmentKind::Video | AttachmentKind::Round)
                && let Some(tl::enums::Document::Document(raw)) = &document.raw.document
                && crate::stickers::preview_size(raw, 480).is_some()
            {
                attachment.preview = Some(frame_key(chat, id));
            }
            let extension = mime_guess::get_mime_extensions_str(&attachment.mime)
                .and_then(|list| list.first())
                .unwrap_or(&"bin");
            attachment.name = match (sound.title, document.name()) {
                (Some(title), _) if attachment.kind == AttachmentKind::Audio => title,
                (_, Some(name)) if !name.is_empty() => name.into(),
                _ => format!("file_{id}.{extension}"),
            };
            let resolution = document.resolution();
            attachment.width = resolution.map(|r| r.0);
            attachment.height = resolution.map(|r| r.1);
        }
        Media::Sticker(sticker) => {
            attachment.kind = AttachmentKind::Sticker;
            attachment.name = sticker.emoji().to_owned();
            attachment.mime = sticker.document.mime_type().unwrap_or("image/webp").into();
            attachment.width = Some(180);
            attachment.height = Some(180);
        }
        _ => return None,
    }
    Some(attachment)
}

/// Что Telegram знает о звуке: голосовое ли это, сколько длится и как выглядит.
#[derive(Default)]
struct SoundFacts {
    voice: bool,
    round: bool,
    duration: Option<u32>,
    waveform: Vec<u8>,
    title: Option<String>,
}

impl SoundFacts {
    fn of(media: &tl::enums::MessageMedia) -> Self {
        let mut facts = Self::default();
        let tl::enums::MessageMedia::Document(media) = media else { return facts };
        let Some(tl::enums::Document::Document(document)) = &media.document else { return facts };
        for attribute in &document.attributes {
            match attribute {
                tl::enums::DocumentAttribute::Audio(audio) => {
                    facts.voice = audio.voice;
                    facts.duration = audio.duration.try_into().ok();
                    facts.waveform =
                        audio.waveform.as_deref().map(unpack_waveform).unwrap_or_default();
                    let parts = [audio.performer.as_deref(), audio.title.as_deref()];
                    let title: Vec<&str> =
                        parts.into_iter().flatten().filter(|part| !part.is_empty()).collect();
                    facts.title = (!title.is_empty()).then(|| title.join(" — "));
                }
                tl::enums::DocumentAttribute::Video(video) => {
                    facts.round = video.round_message;
                    facts.duration = Some(video.duration.round() as u32);
                }
                _ => {}
            }
        }
        facts
    }
}

/// Размер самого большого варианта фото: зная его, лента не прыгает при загрузке.
fn photo_size(media: &tl::enums::MessageMedia) -> Option<(i32, i32)> {
    let tl::enums::MessageMedia::Photo(media) = media else { return None };
    let Some(tl::enums::Photo::Photo(photo)) = &media.photo else { return None };
    let sizes = photo.sizes.iter().filter_map(|size| match size {
        tl::enums::PhotoSize::Size(s) => Some((s.w, s.h)),
        tl::enums::PhotoSize::Progressive(s) => Some((s.w, s.h)),
        tl::enums::PhotoSize::PhotoCachedSize(s) => Some((s.w, s.h)),
        _ => None,
    });
    sizes.max_by_key(|(width, height)| width * height)
}

fn reactions(raw: &tl::enums::MessageReactions) -> Vec<Reaction> {
    let tl::enums::MessageReactions::Reactions(raw) = raw;
    raw.results
        .iter()
        .filter_map(|tl::enums::ReactionCount::Count(r)| {
            let emoji = match &r.reaction {
                tl::enums::Reaction::Emoji(emoji) => emoji.emoticon.clone(),
                tl::enums::Reaction::CustomEmoji(emoji) => Reaction::custom(emoji.document_id),
                _ => return None,
            };
            Some(Reaction { emoji, count: r.count, mine: r.chosen_order.is_some() })
        })
        .collect()
}

fn service_text(action: &tl::enums::MessageAction) -> String {
    use tl::enums::MessageAction as A;
    match action {
        A::ChatAddUser(_) | A::ChatJoinedByLink(_) | A::ChatJoinedByRequest => {
            "теперь на сервере".into()
        }
        A::ChatDeleteUser(_) => "больше не на сервере".into(),
        A::TopicCreate(topic) => format!("создаёт канал «{}»", topic.title),
        A::TopicEdit(_) => "меняет настройки канала".into(),
        A::ChatEditTitle(edit) => format!("меняет название на «{}»", edit.title),
        A::ChatEditPhoto(_) => "меняет картинку сервера".into(),
        A::PinMessage => "закрепляет сообщение".into(),
        A::ChannelCreate(_) | A::ChatCreate(_) => "создаёт сервер".into(),
        A::GroupCall(call) if call.duration.is_some() => "завершает голосовой чат".into(),
        A::GroupCall(_) => "запускает голосовой чат".into(),
        A::InviteToGroupCall(_) => "зовёт в голосовой чат".into(),
        A::PhoneCall(call) => phone_text(call),
        _ => "обновляет сервер".into(),
    }
}

fn phone_text(call: &tl::types::MessageActionPhoneCall) -> String {
    use tl::enums::PhoneCallDiscardReason as R;
    let calls = if call.video { "звонит с видео" } else { "звонит" };
    match (call.duration.filter(|seconds| *seconds > 0), &call.reason) {
        (Some(seconds), _) => format!("{calls}: разговор {}:{:02}", seconds / 60, seconds % 60),
        (None, Some(R::Busy)) => format!("{calls}: вызов отклонён"),
        (None, Some(R::Missed)) => format!("{calls}: без ответа"),
        (None, _) => calls.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_are_told_in_words() {
        let call = |video, duration, reason| {
            phone_text(&tl::types::MessageActionPhoneCall { video, call_id: 1, reason, duration })
        };
        use tl::enums::PhoneCallDiscardReason as R;
        assert_eq!(call(false, Some(65), Some(R::Hangup)), "звонит: разговор 1:05");
        assert_eq!(call(true, None, Some(R::Missed)), "звонит с видео: без ответа");
        assert_eq!(call(false, None, Some(R::Busy)), "звонит: вызов отклонён");
    }

    #[test]
    fn recognises_invite_links() {
        let invite = |hash: &str| Some(JoinTarget::Invite(hash.into()));
        let name = |name: &str| Some(JoinTarget::Username(name.into()));
        assert_eq!(JoinTarget::parse("https://t.me/+AbCdEf123_-x"), invite("AbCdEf123_-x"));
        assert_eq!(JoinTarget::parse("t.me/joinchat/AbCdEf123456"), invite("AbCdEf123456"));
        assert_eq!(JoinTarget::parse(" https://t.me/rustlang_ru?x=1 "), name("rustlang_ru"));
        assert_eq!(JoinTarget::parse("@rustlang"), name("rustlang"));
        for bad in ["", "привет", "https://evil.com/+AbCdEf123456", "https://t.me/+", "t.me/a/b"]
        {
            assert_eq!(JoinTarget::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn topic_and_reply_are_told_apart() {
        let header = |forum_topic, reply_to_msg_id, reply_to_top_id| {
            Some(
                tl::types::MessageReplyHeader {
                    reply_to_scheduled: false,
                    forum_topic,
                    quote: false,
                    reply_to_ephemeral: false,
                    reply_to_msg_id,
                    reply_to_peer_id: None,
                    reply_from: None,
                    reply_media: None,
                    reply_to_top_id,
                    quote_text: None,
                    quote_entities: None,
                    quote_offset: None,
                    todo_item_id: None,
                    poll_option: None,
                    quote_rich: None,
                }
                .into(),
            )
        };
        let run = |h: Option<tl::enums::MessageReplyHeader>| thread(h.as_ref());
        assert_eq!(run(None), (None, None));
        assert_eq!(run(header(false, Some(5), None)), (None, Some(5)));
        assert_eq!(run(header(true, Some(7), None)), (Some(7), None));
        assert_eq!(run(header(true, Some(9), Some(7))), (Some(7), Some(9)));
    }
}
