use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use anyhow::Result;
use grammers_client::peer::Peer;
use grammers_mtsender::{InvocationError, SenderPoolHandle, UpdatesConfiguration};
use grammers_session::Session;
use grammers_session::types::{ChannelState, PeerId};
use grammers_session::updates::UpdatesLike;
use grammers_tl_types as tl;
use parking_lot::Mutex;
use tgd_shared::AppEvent;
use tokio::sync::{Notify, mpsc};
use tokio::time::{sleep, timeout};

use crate::calls::{CallHandle, CallParticipant};
use crate::phone::PhoneSignal;
use crate::{Telegram, dialog_id, rooms};

/// Новости звонков для голосового контроллера.
#[derive(Debug)]
pub enum CallSignal {
    Participants {
        chat: i64,
        changed: Vec<CallParticipant>,
    },
    Ended {
        chat: i64,
    },
    /// Личный звонок.
    Phone(PhoneSignal),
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

/// Сколько последних номеров помнить в каждом чате, чтобы не принять одно сообщение дважды.
const REMEMBERED: usize = 64;
/// Как часто убеждаться, что связь жива, пока приложение перед глазами. В фоне хватает
/// ежеминутной проверки самой библиотеки: лишние будили бы телефон.
const CHECK_EVERY: Duration = Duration::from_secs(15);
const ANSWER_WAIT: Duration = Duration::from_secs(6);
/// Обрыв короче этого человеку не показываем.
const BLINK: Duration = Duration::from_secs(2);
const RETRY: Duration = Duration::from_secs(3);
const NAME_WAIT: Duration = Duration::from_secs(4);

/// Соединение с Telegram: замечает обрывы и пропускает через себя обновления.
pub(crate) struct Link {
    pool: SenderPoolHandle,
    feed: mpsc::Sender<UpdatesLike>,
    state: Arc<LinkState>,
    recent: Mutex<HashMap<i64, VecDeque<i32>>>,
}

#[derive(Default)]
struct LinkState {
    lost: AtomicBool,
    /// Приложение перед глазами.
    visible: AtomicBool,
    changed: Notify,
}

impl LinkState {
    fn lose(&self) {
        self.lost.store(true, Relaxed);
        self.changed.notify_one();
    }

    /// Ждёт обрыва, а пока на приложение смотрят — и очередной проверки.
    async fn next(&self) {
        match self.visible.load(Relaxed) {
            true => drop(timeout(CHECK_EVERY, self.changed.notified()).await),
            false => self.changed.notified().await,
        }
    }
}

impl Link {
    pub fn new(
        pool: SenderPoolHandle,
        mut updates: mpsc::Receiver<UpdatesLike>,
    ) -> (Self, mpsc::Receiver<UpdatesLike>) {
        let (feed, relayed) = mpsc::channel(256);
        let state = Arc::new(LinkState::default());
        let (out, link) = (feed.clone(), state.clone());
        tokio::spawn(async move {
            while let Some(update) = updates.recv().await {
                if matches!(update, UpdatesLike::ConnectionClosed) {
                    link.lose();
                }
                if out.send(update).await.is_err() {
                    return;
                }
            }
        });
        (Self { pool, feed, state, recent: Default::default() }, relayed)
    }

    /// Пока навёрстываем пропущенное, одно сообщение может прийти двумя путями.
    fn is_new(&self, chat: i64, id: i32) -> bool {
        let mut recent = self.recent.lock();
        let ids = recent.entry(chat).or_default();
        if ids.contains(&id) {
            return false;
        }
        if ids.len() == REMEMBERED {
            ids.pop_front();
        }
        ids.push_back(id);
        true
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
                        telegram.handle(update).await;
                    }
                    Err(error) => {
                        tracing::warn!("обновление: {error}");
                        let Some(telegram) = Weak::upgrade(&weak) else { return };
                        if matches!(error, InvocationError::Io(_)) {
                            telegram.link.state.lose();
                        }
                        drop(telegram);
                        sleep(Duration::from_secs(2)).await;
                    }
                }
            }
        });
        let watching = tokio::spawn(watch_link(Arc::downgrade(self), self.link.state.clone()));
        self.tasks.lock().extend([task, watching]);
    }

    /// Смотрят ли на приложение. Пока телефон спал или менял сеть, соединение могло тихо
    /// умереть, поэтому вернувшемуся человеку связь проверяем сразу.
    pub fn set_visible(&self, visible: bool) {
        self.visible.send_replace(visible);
        self.link.state.visible.store(visible, Relaxed);
        self.link.state.changed.notify_one();
    }

    /// С какого места следить за группами: иначе первое же пропущенное в тихой группе
    /// сообщение осталось бы незамеченным.
    pub(crate) fn know_channels(&self, channels: Vec<ChannelState>) {
        if self.link.feed.try_send(UpdatesLike::ChannelStates(channels)).is_err() {
            tracing::warn!("связь: очередь обновлений переполнена");
        }
    }

    /// Узнаёт имя, если Telegram прислал только номер. Без этого автором был бы «Неизвестный».
    pub(crate) async fn meet(&self, id: i64) {
        if id == 0 || self.directory.knows(id) {
            return;
        }
        match timeout(NAME_WAIT, self.look_up(id)).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!("кто это: {error:#}"),
            Err(_) => tracing::warn!("кто это: ответа нет"),
        }
    }

    pub(crate) async fn look_up(&self, id: i64) -> Result<()> {
        use tl::enums::InputPeer;
        use tl::functions::{channels, messages, users};
        let chats = match self.input_peer(id).await? {
            InputPeer::User(peer) => {
                let user =
                    tl::types::InputUser { user_id: peer.user_id, access_hash: peer.access_hash };
                let found = self.client.invoke(&users::GetUsers { id: vec![user.into()] }).await?;
                self.remember(&found, &[]).await;
                return Ok(());
            }
            InputPeer::Chat(peer) => {
                self.client.invoke(&messages::GetChats { id: vec![peer.chat_id] }).await?
            }
            InputPeer::Channel(peer) => {
                let channel = tl::types::InputChannel {
                    channel_id: peer.channel_id,
                    access_hash: peer.access_hash,
                };
                self.client.invoke(&channels::GetChannels { id: vec![channel.into()] }).await?
            }
            _ => return Ok(()),
        };
        let chats = match chats {
            tl::enums::messages::Chats::Chats(found) => found.chats,
            tl::enums::messages::Chats::Slice(found) => found.chats,
        };
        self.remember(&[], &chats).await;
        Ok(())
    }

    pub(crate) async fn new_message(&self, raw: &tl::enums::Message) {
        let (peer, author) = match raw {
            tl::enums::Message::Message(m) => (&m.peer_id, &m.from_id),
            tl::enums::Message::Service(m) => (&m.peer_id, &m.from_id),
            tl::enums::Message::Empty(_) => return,
        };
        let chat = dialog_id(peer.clone());
        if !self.link.is_new(chat, raw.id()) {
            return;
        }
        self.meet(chat).await;
        if let Some(author) = author {
            self.meet(dialog_id(author.clone())).await;
        }
        // Нового чата в списке ещё нет: пора его перечитать, но только один раз.
        if chat != self.directory.me() && self.is_shown(chat) && self.listed.write().insert(chat) {
            self.emit(AppEvent::ServersChanged);
        }
        self.emit(AppEvent::NewMessage(self.convert(raw)));
    }

    async fn handle(&self, update: tl::enums::Update) {
        use tl::enums::Update as U;
        match update {
            U::NewMessage(u) => self.new_message(&u.message).await,
            U::NewChannelMessage(u) => {
                if let Some(server_id) = changes_channels(&u.message) {
                    self.emit(AppEvent::ChannelsChanged { server_id });
                }
                self.new_message(&u.message).await;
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
                let seen = self.directory.set_status(u.user_id, &u.status);
                self.emit(AppEvent::UserStatus { user_id: u.user_id, seen });
            }
            U::PhoneCall(u) => self.phone_changed(u.phone_call).await,
            U::PhoneCallSignalingData(u) => {
                self.phone_signal(PhoneSignal::Data { id: u.phone_call_id, data: u.data });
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
                self.note_call_title(call.id, call.title);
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

/// Сообщает интерфейсу, что связь пропала, а когда вернулась — что пора всё перечитать.
async fn watch_link(telegram: Weak<Telegram>, link: Arc<LinkState>) {
    let mut checked = Instant::now();
    'watch: loop {
        link.next().await;
        let Some(telegram) = telegram.upgrade() else { return };
        if !link.lost.load(Relaxed) {
            if link.visible.load(Relaxed) && checked.elapsed() >= CHECK_EVERY {
                checked = Instant::now();
                if let Ok(home) = telegram.session.home_dc_id() {
                    telegram.link.pool.probe(home);
                }
            }
            continue;
        }
        let question = tl::functions::updates::GetState {};
        let mut hidden = true;
        loop {
            let wait = if hidden { BLINK } else { ANSWER_WAIT };
            match timeout(wait, telegram.client.invoke(&question)).await {
                Ok(Ok(_)) => break,
                // Вход ещё не выполнен: перечитывать нечего.
                Ok(Err(InvocationError::Rpc(error))) if error.code == 401 => {
                    link.lost.store(false, Relaxed);
                    continue 'watch;
                }
                _ => {}
            }
            if hidden {
                hidden = false;
                telegram.emit(AppEvent::Link(false));
            }
            sleep(RETRY).await;
        }
        link.lost.store(false, Relaxed);
        // Пропущенные сообщения приходят следом за соединением.
        sleep(BLINK).await;
        telegram.emit(AppEvent::Link(true));
    }
}

#[cfg(test)]
mod tests {
    use grammers_session::updates::MessageBoxes;

    use super::*;

    const GROUP: i64 = 77;

    fn message(id: i32) -> tl::enums::Message {
        tl::types::MessageEmpty { id, peer_id: None }.into()
    }

    fn state(pts: i32) -> tl::types::updates::State {
        tl::types::updates::State { pts, qts: 1, date: 1, seq: 1, unread_count: 0 }
    }

    /// Так Telegram отвечает после обрыва: в группе новости, личное и «прочитано» — сразу.
    fn after_a_break() -> tl::enums::updates::Difference {
        let peer = tl::types::PeerUser { user_id: 5 }.into();
        tl::types::updates::Difference {
            new_messages: vec![message(100)],
            new_encrypted_messages: Vec::new(),
            other_updates: vec![
                tl::types::UpdateReadHistoryInbox {
                    folder_id: None,
                    peer,
                    top_msg_id: None,
                    max_id: 100,
                    still_unread_count: 0,
                    pts: 12,
                    pts_count: 0,
                }
                .into(),
                tl::types::UpdateChannelTooLong { channel_id: GROUP, pts: Some(40) }.into(),
            ],
            chats: Vec::new(),
            users: Vec::new(),
            state: state(12).into(),
        }
        .into()
    }

    #[test]
    fn nothing_is_lost_in_groups_after_a_break() {
        let mut boxes = MessageBoxes::new();
        boxes.set_state(state(10));
        let known = vec![ChannelState { id: GROUP, pts: 33 }];
        boxes.process_updates(UpdatesLike::ChannelStates(known)).unwrap();
        assert!(boxes.process_updates(UpdatesLike::ConnectionClosed).is_err());
        assert!(boxes.get_difference().is_some(), "обрыв — повод спросить о пропущенном");
        let (updates, ..) = boxes.apply_difference(after_a_break());
        let asked = boxes.get_channel_difference().expect("о группе надо спросить отдельно");
        assert_eq!(asked.pts, 33, "спрашиваем с того места, где остановились сами");
        let kinds: Vec<_> = updates.iter().map(|(update, _)| update).collect();
        assert!(
            matches!(
                kinds[..],
                [tl::enums::Update::NewMessage(_), tl::enums::Update::ReadHistoryInbox(_)]
            ),
            "«прочитано» раньше самого сообщения ничего бы не убрало"
        );
    }

    #[tokio::test]
    async fn one_message_is_taken_once() {
        let (_sender, updates) = mpsc::channel(1);
        let session = grammers_session::storages::MemorySession::default();
        let pool = grammers_mtsender::SenderPool::new(Arc::new(session), 1);
        let (link, _relayed) = Link::new(pool.handle.thin.clone(), updates);
        assert!(link.is_new(1, 5));
        assert!(!link.is_new(1, 5));
        assert!(link.is_new(2, 5), "в другом чате свои номера");
        assert!((6..200).all(|id| link.is_new(1, id)));
    }
}
