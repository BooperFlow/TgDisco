//! Сигнализация видеочатов: кто в звонке, как войти, что показывает.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use grammers_mtsender::InvocationError;
use grammers_session::types::PeerKind;
use grammers_tl_types as tl;
use tgd_shared::User;

use crate::chats::updates_of;
use crate::{Telegram, dialog_id, random_id};

/// Идущий видеочат.
#[derive(Debug, Clone, PartialEq)]
pub struct CallHandle {
    pub id: i64,
    pub(crate) access_hash: i64,
}

impl CallHandle {
    pub(crate) fn from_input(call: &tl::enums::InputGroupCall) -> Option<Self> {
        match call {
            tl::enums::InputGroupCall::Call(c) => {
                Some(Self { id: c.id, access_hash: c.access_hash })
            }
            _ => None,
        }
    }

    fn input(&self) -> tl::enums::InputGroupCall {
        tl::types::InputGroupCall { id: self.id, access_hash: self.access_hash }.into()
    }
}

#[derive(Default)]
pub(crate) struct CallCache {
    /// `None` — точно известно, что видеочата нет.
    by_chat: HashMap<i64, Option<CallHandle>>,
    /// Названия видеочатов по их номерам; пустое — названия нет.
    titles: HashMap<i64, String>,
    /// Дата-центры, куда уже перенесён вход.
    authorized_dcs: Vec<i32>,
}

/// Ответ сервера на вход в звонок.
pub struct JoinedCall {
    /// Параметры соединения для WebRTC.
    pub params: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteVideo {
    pub endpoint: String,
    pub paused: bool,
    /// Группы SSRC: назначение и потоки.
    pub groups: Vec<(String, Vec<u32>)>,
    pub audio_ssrc: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CallParticipant {
    pub user: User,
    pub me: bool,
    pub left: bool,
    pub ssrc: u32,
    pub muted: bool,
    pub can_self_unmute: bool,
    pub camera: Option<RemoteVideo>,
    pub screen: Option<RemoteVideo>,
}

pub enum StreamPart {
    Ready(Vec<u8>),
    NotReady,
    Resync,
}

impl Telegram {
    pub(crate) fn note_call(&self, chat: i64, call: Option<CallHandle>) {
        self.call_cache.lock().by_chat.insert(chat, call);
    }

    pub(crate) fn note_call_title(&self, call: i64, title: Option<String>) {
        self.call_cache.lock().titles.insert(call, title.unwrap_or_default());
    }

    pub(crate) fn known_call_title(&self, chat: i64) -> Option<String> {
        let cache = self.call_cache.lock();
        let call = cache.by_chat.get(&chat)?.as_ref()?;
        cache.titles.get(&call.id).filter(|title| !title.is_empty()).cloned()
    }

    /// Имя, которое дали видеочату группы.
    pub async fn call_title(&self, chat: i64) -> Result<Option<String>> {
        let Some(call) = self.current_call(chat, false).await? else { return Ok(None) };
        if !self.call_cache.lock().titles.contains_key(&call.id) {
            let request = tl::functions::phone::GetGroupCall { call: call.input(), limit: 1 };
            let tl::enums::phone::GroupCall::Call(answer) = self.client.invoke(&request).await?;
            if let tl::enums::GroupCall::Call(info) = answer.call {
                self.note_call_title(call.id, info.title);
            }
        }
        Ok(self.known_call_title(chat))
    }

    /// Называет главный голосовой канал группы: у него нет темы, имя носит сам видеочат.
    pub(crate) async fn rename_call(&self, chat: i64, name: &str) -> Result<()> {
        let call = match self.current_call(chat, true).await? {
            Some(call) => call,
            None => self.start_call(chat).await?,
        };
        let title: String = name.chars().take(64).collect();
        let request =
            tl::functions::phone::EditGroupCallTitle { call: call.input(), title: title.clone() };
        let updates = self.client.invoke(&request).await?;
        self.remember_updates(&updates).await;
        self.note_call_title(call.id, Some(title));
        Ok(())
    }

    pub(crate) fn chat_of_call(&self, call_id: i64) -> Option<i64> {
        let cache = self.call_cache.lock();
        cache
            .by_chat
            .iter()
            .find(|(_, call)| call.as_ref().is_some_and(|c| c.id == call_id))
            .map(|(chat, _)| *chat)
    }

    /// Видеочат группы, если он запущен.
    pub async fn current_call(&self, chat: i64, fresh: bool) -> Result<Option<CallHandle>> {
        if !fresh && let Some(call) = self.call_cache.lock().by_chat.get(&chat) {
            return Ok(call.clone());
        }
        let peer = self.peer(chat).await?;
        let full = if peer.id.kind() == PeerKind::Channel {
            self.client
                .invoke(&tl::functions::channels::GetFullChannel { channel: peer.into() })
                .await?
        } else {
            let chat_id = peer.id.bare_id_unchecked();
            self.client.invoke(&tl::functions::messages::GetFullChat { chat_id }).await?
        };
        let tl::enums::messages::ChatFull::Full(full) = full;
        self.remember(&full.users, &full.chats).await;
        let call = match full.full_chat {
            tl::enums::ChatFull::Full(chat) => chat.call,
            tl::enums::ChatFull::ChannelFull(chat) => chat.call,
            _ => None,
        };
        let call = call.as_ref().and_then(CallHandle::from_input);
        self.note_call(chat, call.clone());
        Ok(call)
    }

    /// Запускает видеочат; нужны права администратора.
    pub async fn start_call(&self, chat: i64) -> Result<CallHandle> {
        let updates = self
            .client
            .invoke(&tl::functions::phone::CreateGroupCall {
                rtmp_stream: false,
                peer: self.input_peer(chat).await?,
                random_id: random_id() as i32,
                title: None,
                schedule_date: None,
            })
            .await?;
        self.remember_updates(&updates).await;
        let call = updates_of(&updates).iter().find_map(|update| match update {
            tl::enums::Update::GroupCall(update) => match &update.call {
                tl::enums::GroupCall::Call(call) => {
                    Some(CallHandle { id: call.id, access_hash: call.access_hash })
                }
                tl::enums::GroupCall::Discarded(_) => None,
            },
            _ => None,
        });
        let call = call.context("Telegram не вернул созданный видеочат")?;
        self.note_call(chat, Some(call.clone()));
        Ok(call)
    }

    pub async fn join_call(
        &self,
        call: &CallHandle,
        params: String,
        muted: bool,
        video_stopped: bool,
    ) -> Result<JoinedCall> {
        let request = tl::functions::phone::JoinGroupCall {
            muted,
            video_stopped,
            call: call.input(),
            join_as: tl::enums::InputPeer::PeerSelf,
            invite_hash: None,
            public_key: None,
            block: None,
            params: tl::types::DataJson { data: params }.into(),
        };
        // Только что созданный видеочат у Telegram не всегда успевает подняться, и он отвечает
        // «Timeout». Повторять безопасно: сервер узнаёт нас по тому же источнику звука.
        let mut attempt = 1;
        let updates = loop {
            match self.client.invoke(&request).await {
                Err(InvocationError::Rpc(error)) if error.code.abs() >= 500 && attempt < 4 => {
                    tracing::warn!("вход в разговор, попытка {attempt}: {error}");
                    tokio::time::sleep(Duration::from_secs(attempt)).await;
                    attempt += 1;
                }
                answer => break answer?,
            }
        };
        self.connection_params(updates).await
    }

    pub async fn join_presentation(&self, call: &CallHandle, params: String) -> Result<JoinedCall> {
        let request = tl::functions::phone::JoinGroupCallPresentation {
            call: call.input(),
            params: tl::types::DataJson { data: params }.into(),
        };
        let updates = self.client.invoke(&request).await?;
        self.connection_params(updates).await
    }

    async fn connection_params(&self, updates: tl::enums::Updates) -> Result<JoinedCall> {
        self.remember_updates(&updates).await;
        let params = updates_of(&updates).iter().find_map(|update| match update {
            tl::enums::Update::GroupCallConnection(update) => {
                let tl::enums::DataJson::Json(params) = &update.params;
                Some(params.data.clone())
            }
            _ => None,
        });
        match params {
            Some(params) => Ok(JoinedCall { params }),
            None => bail!("Telegram не прислал параметры звонка"),
        }
    }

    pub async fn leave_presentation(&self, call: &CallHandle) -> Result<()> {
        let request = tl::functions::phone::LeaveGroupCallPresentation { call: call.input() };
        self.client.invoke(&request).await?;
        Ok(())
    }

    pub async fn leave_call(&self, call: &CallHandle, ssrc: u32) -> Result<()> {
        let request =
            tl::functions::phone::LeaveGroupCall { call: call.input(), source: ssrc as i32 };
        self.client.invoke(&request).await?;
        Ok(())
    }

    /// Сообщает остальным о своём микрофоне и камере.
    pub async fn update_self(
        &self,
        call: &CallHandle,
        muted: bool,
        video_stopped: bool,
    ) -> Result<()> {
        let request = tl::functions::phone::EditGroupCallParticipant {
            call: call.input(),
            participant: tl::enums::InputPeer::PeerSelf,
            muted: Some(muted),
            volume: None,
            raise_hand: None,
            video_stopped: Some(video_stopped),
            video_paused: Some(false),
            presentation_paused: Some(false),
        };
        match self.client.invoke(&request).await {
            Err(error) if !error.is("GROUPCALL_NOT_MODIFIED") => Err(error.into()),
            _ => Ok(()),
        }
    }

    /// Считает ли сервер, что мы всё ещё в звонке.
    pub async fn still_in_call(&self, call: &CallHandle, ssrc: u32) -> Result<bool> {
        let request =
            tl::functions::phone::CheckGroupCall { call: call.input(), sources: vec![ssrc as i32] };
        match self.client.invoke(&request).await {
            Ok(sources) => Ok(sources.contains(&(ssrc as i32))),
            Err(error) if error.is("GROUPCALL_JOIN_MISSING") => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    pub async fn call_participants(&self, call: &CallHandle) -> Result<Vec<CallParticipant>> {
        let mut participants = Vec::new();
        let mut offset = String::new();
        // Дальше пятисот человек список в интерфейсе бесполезен.
        while participants.len() < 500 {
            let answer = self
                .client
                .invoke(&tl::functions::phone::GetGroupParticipants {
                    call: call.input(),
                    ids: Vec::new(),
                    sources: Vec::new(),
                    offset,
                    limit: 100,
                })
                .await?;
            let tl::enums::phone::GroupParticipants::Participants(page) = answer;
            self.remember(&page.users, &page.chats).await;
            participants.extend(page.participants.iter().map(|p| self.call_participant(p)));
            offset = page.next_offset;
            if offset.is_empty() || page.participants.is_empty() {
                break;
            }
        }
        Ok(participants)
    }

    /// Кто сидит в голосовом канале — для списка каналов, без входа в звонок.
    pub async fn voice_presence(&self, room: i64) -> Result<Option<Vec<User>>> {
        let Some(call) = self.current_call(room, false).await? else {
            return Ok(None);
        };
        match self.call_participants(&call).await {
            Ok(people) => {
                Ok(Some(people.into_iter().filter(|p| !p.left).map(|p| p.user).collect()))
            }
            Err(error) => {
                // Звонок закончился, а обновление до нас не дошло.
                self.call_cache.lock().by_chat.remove(&room);
                Err(error)
            }
        }
    }

    pub(crate) fn call_participant(
        &self,
        raw: &tl::enums::GroupCallParticipant,
    ) -> CallParticipant {
        let tl::enums::GroupCallParticipant::Participant(p) = raw;
        let id = dialog_id(p.peer.clone());
        CallParticipant {
            user: self.directory.get(id),
            me: p.is_self || id == self.directory.me(),
            left: p.left,
            ssrc: p.source as u32,
            muted: p.muted,
            can_self_unmute: p.can_self_unmute,
            camera: p.video.as_ref().map(remote_video),
            screen: p.presentation.as_ref().map(remote_video),
        }
    }

    /// Время последнего фрагмента трансляции большого звонка.
    pub async fn stream_time(&self, call: &CallHandle) -> Result<i64> {
        let dc = self.stream_dc(call).await?;
        let request = tl::functions::phone::GetGroupCallStreamChannels { call: call.input() };
        let tl::enums::phone::GroupCallStreamChannels::Channels(answer) =
            self.client.invoke_in_dc(dc, &request).await?;
        let tl::enums::GroupCallStreamChannel::Channel(channel) =
            answer.channels.into_iter().next().context("у трансляции нет каналов")?;
        Ok(channel.last_timestamp_ms)
    }

    pub async fn stream_part(
        &self,
        call: &CallHandle,
        timestamp: i64,
        channel: i32,
        quality: i32,
        limit: i32,
    ) -> Result<StreamPart> {
        let dc = self.stream_dc(call).await?;
        let video = channel != 0;
        let request = tl::functions::upload::GetFile {
            precise: false,
            cdn_supported: false,
            location: tl::types::InputGroupCallStream {
                call: call.input(),
                time_ms: timestamp,
                scale: 0,
                video_channel: video.then_some(channel),
                video_quality: video.then_some(quality),
            }
            .into(),
            offset: 0,
            limit,
        };
        match self.client.invoke_in_dc(dc, &request).await {
            Ok(tl::enums::upload::File::File(file)) => Ok(StreamPart::Ready(file.bytes)),
            Ok(_) => Ok(StreamPart::NotReady),
            Err(error) if error.is("TIME_TOO_BIG") || error.is("FLOOD_*") => {
                Ok(StreamPart::NotReady)
            }
            Err(error) if error.is("TIME_INVALID") || error.is("TIME_TOO_SMALL") => {
                Ok(StreamPart::Resync)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Дата-центр трансляции; при первом обращении переносит туда вход.
    async fn stream_dc(&self, call: &CallHandle) -> Result<i32> {
        use grammers_session::Session;
        let home = self.session.home_dc_id()?;
        let request = tl::functions::phone::GetGroupCall { call: call.input(), limit: 1 };
        let tl::enums::phone::GroupCall::Call(answer) = self.client.invoke(&request).await?;
        let dc = match answer.call {
            tl::enums::GroupCall::Call(call) => call.stream_dc_id.unwrap_or(home),
            tl::enums::GroupCall::Discarded(_) => bail!("видеочат завершён"),
        };
        if dc == home || self.call_cache.lock().authorized_dcs.contains(&dc) {
            return Ok(dc);
        }
        let export = tl::functions::auth::ExportAuthorization { dc_id: dc };
        let tl::enums::auth::ExportedAuthorization::Authorization(exported) =
            self.client.invoke(&export).await?;
        let import =
            tl::functions::auth::ImportAuthorization { id: exported.id, bytes: exported.bytes };
        self.client.invoke_in_dc(dc, &import).await?;
        self.call_cache.lock().authorized_dcs.push(dc);
        Ok(dc)
    }
}

fn remote_video(raw: &tl::enums::GroupCallParticipantVideo) -> RemoteVideo {
    let tl::enums::GroupCallParticipantVideo::Video(video) = raw;
    RemoteVideo {
        endpoint: video.endpoint.clone(),
        paused: video.paused,
        groups: video
            .source_groups
            .iter()
            .map(|tl::enums::GroupCallParticipantVideoSourceGroup::Group(g)| {
                (g.semantics.clone(), g.sources.iter().map(|s| *s as u32).collect())
            })
            .collect(),
        audio_ssrc: video.audio_source.map(|s| s as u32),
    }
}
