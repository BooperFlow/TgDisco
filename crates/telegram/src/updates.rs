use std::sync::{Arc, Weak};

use grammers_client::peer::Peer;
use grammers_mtsender::UpdatesConfiguration;
use grammers_session::types::PeerId;
use grammers_session::updates::UpdatesLike;
use grammers_tl_types as tl;
use tgd_shared::AppEvent;
use tokio::sync::mpsc;

use crate::calls::{CallHandle, CallParticipant};
use crate::directory::is_online;
use crate::{Telegram, dialog_id, rooms};

/// Новости звонков для голосового контроллера.
#[derive(Debug)]
pub enum CallSignal {
    Participants { chat: i64, changed: Vec<CallParticipant> },
    Ended { chat: i64 },
}

/// Группа, в которой это сообщение меняет список каналов: тему создали или переименовали либо
/// в новую тему пришла ссылка на её голосовую комнату.
fn changes_channels(message: &tl::enums::Message) -> Option<i64> {
    use tl::enums::MessageAction::{TopicCreate, TopicEdit};
    match message {
        tl::enums::Message::Service(message) => {
            matches!(message.action, TopicCreate(_) | TopicEdit(_))
                .then(|| dialog_id(message.peer_id.clone()))
        }
        tl::enums::Message::Message(message) => {
            message.message.contains(rooms::MARKER).then(|| dialog_id(message.peer_id.clone()))
        }
        tl::enums::Message::Empty(_) => None,
    }
}

impl Telegram {
    pub(crate) fn listen(self: &Arc<Self>, updates: mpsc::Receiver<UpdatesLike>) {
        // Слабая ссылка: иначе фоновая задача не дала бы клиенту закрыться.
        let weak = Arc::downgrade(self);
        let client = self.client.clone();
        let task = tokio::spawn(async move {
            let configuration = UpdatesConfiguration { catch_up: false };
            let mut stream = match client.stream_updates(updates, configuration).await {
                Ok(stream) => stream,
                Err(error) => return tracing::error!("поток обновлений: {error}"),
            };
            loop {
                match stream.next_raw().await {
                    Ok((update, _, peers)) => {
                        let Some(telegram) = Weak::upgrade(&weak) else { return };
                        for peer in peers.iter_peers() {
                            telegram.directory.remember_peer(peer);
                            if let Peer::Channel(channel) = peer {
                                telegram.rules.note_broadcast(dialog_id(channel.id()));
                            }
                        }
                        telegram.handle(update);
                    }
                    Err(error) => {
                        tracing::warn!("обновление: {error}");
                        if weak.strong_count() == 0 {
                            return;
                        }
                        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    }
                }
            }
        });
        self.tasks.lock().push(task);
    }

    fn handle(&self, update: tl::enums::Update) {
        use tl::enums::Update as U;
        match update {
            U::NewMessage(u) => self.emit(AppEvent::NewMessage(self.convert(&u.message))),
            U::NewChannelMessage(u) => {
                if let Some(server_id) = changes_channels(&u.message) {
                    self.emit(AppEvent::ChannelsChanged { server_id });
                }
                self.emit(AppEvent::NewMessage(self.convert(&u.message)));
            }
            U::EditMessage(u) => self.emit(AppEvent::MessageEdited(self.convert(&u.message))),
            U::EditChannelMessage(u) => {
                self.emit(AppEvent::MessageEdited(self.convert(&u.message)));
            }
            U::DeleteMessages(u) => {
                self.emit(AppEvent::MessagesDeleted { chat_id: None, ids: u.messages });
            }
            U::DeleteChannelMessages(u) => self.emit(AppEvent::MessagesDeleted {
                chat_id: Some(dialog_id(PeerId::channel_unchecked(u.channel_id))),
                ids: u.messages,
            }),
            U::ReadHistoryInbox(u) => self.emit(AppEvent::Read {
                chat_id: dialog_id(u.peer),
                topic_id: u.top_msg_id,
                up_to: u.max_id,
                unread: u.still_unread_count,
            }),
            U::ReadChannelInbox(u) => self.emit(AppEvent::Read {
                chat_id: dialog_id(PeerId::channel_unchecked(u.channel_id)),
                topic_id: None,
                up_to: u.max_id,
                unread: u.still_unread_count,
            }),
            // Сколько осталось в теме, Telegram не говорит; обычно её дочитывают до конца.
            U::ReadChannelDiscussionInbox(u) => self.emit(AppEvent::Read {
                chat_id: dialog_id(PeerId::channel_unchecked(u.channel_id)),
                topic_id: Some(u.top_msg_id),
                up_to: u.read_max_id,
                unread: 0,
            }),
            U::NotifySettings(u) => self.rules_changed(&u),
            U::UserTyping(u) => self.typing_event(u.user_id, u.top_msg_id, u.user_id, &u.action),
            U::ChannelUserTyping(u) => {
                let chat = dialog_id(PeerId::channel_unchecked(u.channel_id));
                self.typing_event(chat, u.top_msg_id, dialog_id(u.from_id), &u.action);
            }
            U::ChatUserTyping(u) => {
                let chat = dialog_id(PeerId::chat_unchecked(u.chat_id));
                self.typing_event(chat, None, dialog_id(u.from_id), &u.action);
            }
            U::UserStatus(u) => {
                let online = is_online(&u.status);
                self.directory.set_online(u.user_id, online);
                self.emit(AppEvent::UserStatus { user_id: u.user_id, online });
            }
            U::Channel(_) | U::Chat(_) => self.emit(AppEvent::ServersChanged),
            U::GroupCall(u) => self.call_changed(u),
            U::GroupCallParticipants(u) => {
                let call = CallHandle::from_input(&u.call);
                if let Some(chat) = call.and_then(|call| self.chat_of_call(call.id)) {
                    let changed = u.participants.iter().map(|p| self.call_participant(p)).collect();
                    (self.listeners.call)(CallSignal::Participants { chat, changed });
                }
            }
            _ => {}
        }
    }

    fn call_changed(&self, update: tl::types::UpdateGroupCall) {
        let chat = update.peer.map(dialog_id).or_else(|| self.chat_of_call(update.call.id()));
        let Some(chat) = chat else { return };
        match update.call {
            tl::enums::GroupCall::Call(call) => {
                self.note_call(
                    chat,
                    Some(CallHandle { id: call.id, access_hash: call.access_hash }),
                );
            }
            tl::enums::GroupCall::Discarded(_) => {
                self.note_call(chat, None);
                (self.listeners.call)(CallSignal::Ended { chat });
            }
        }
    }

    fn typing_event(
        &self,
        chat_id: i64,
        topic_id: Option<i32>,
        user_id: i64,
        action: &tl::enums::SendMessageAction,
    ) {
        let typing = matches!(action, tl::enums::SendMessageAction::SendMessageTypingAction);
        if typing && user_id != self.directory.me() && self.directory.knows(user_id) {
            let name = self.directory.get(user_id).name;
            self.emit(AppEvent::Typing { chat_id, topic_id, user_id, name });
        }
    }
}
