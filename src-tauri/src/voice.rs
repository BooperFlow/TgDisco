//! Голосовой контроллер: связывает звук, WebRTC и сигнализацию Telegram в один разговор.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use parking_lot::Mutex;
use tgd_audio::{AudioCallbacks, AudioEngine};
use tgd_calls::{
    AudioTrack, CallControl, CallEngine, Capture, ConnectionMode, ConnectionState, EngineEvent,
    FrameSource, PartStatus, SourceGroup, VideoInput,
};
use tgd_shared::{
    AppEvent, IncomingCall, MicLevel, Settings, StreamQuality, VideoSources, VideoStream,
    VoiceParticipant, VoiceState, VoiceStatus,
};
use tgd_telegram::{CallHandle, CallParticipant, CallSignal, StreamPart, Telegram};
use tokio::sync::{Mutex as AsyncMutex, mpsc, oneshot};

use crate::call_trace;
use crate::video::VideoHub;

mod direct;

type Emit = Arc<dyn Fn(AppEvent) + Send + Sync>;
type Bell = Box<dyn Fn(Option<IncomingCall>) + Send + Sync>;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const RECONNECT_ATTEMPTS: u32 = 6;

/// Ключи собственного видео в команде `video_frame`.
pub const OWN_CAMERA: &str = "own-camera";
pub const OWN_SCREEN: &str = "own-screen";

pub struct Voice {
    calls: CallEngine,
    pub audio: AudioEngine,
    pub video: VideoHub,
    emit: Emit,
    telegram: Mutex<Option<Arc<Telegram>>>,
    /// Держится на время долгих операций, чтобы вход и выход не перемешались.
    operation: AsyncMutex<()>,
    live: Mutex<Live>,
    /// Кто сейчас звонит нам.
    incoming: Mutex<Option<direct::Incoming>>,
    calls_allowed: AtomicBool,
    bell: OnceLock<Bell>,
    mail: direct::Mail,
    #[cfg(target_os = "android")]
    phone: tokio::sync::watch::Sender<Option<String>>,
}

/// Всё, что известно о текущем разговоре. Замок берётся ненадолго и не держится через await.
#[derive(Default)]
struct Live {
    state: VoiceState,
    session: Option<Session>,
    /// Был ли микрофон выключен до того, как заглушили всё.
    muted_before_deafen: bool,
    volumes: Volumes,
    last_level: MicLevel,
}

/// Громкость людей и, отдельно, звука их стримов.
#[derive(Default)]
struct Volumes {
    voice: BTreeMap<i64, f32>,
    stream: BTreeMap<i64, f32>,
}

impl Volumes {
    /// Что и как громко играть от этого человека.
    fn of(&self, person: &CallParticipant) -> impl Iterator<Item = (u32, f32)> {
        let volume =
            |known: &BTreeMap<i64, f32>| known.get(&person.user.id).copied().unwrap_or(1.0);
        let stream = person.screen.as_ref().and_then(|s| s.audio_ssrc);
        let stream = stream.map(|ssrc| (ssrc, volume(&self.stream)));
        std::iter::once((person.ssrc, volume(&self.voice))).chain(stream)
    }
}

struct Session {
    /// Группа голосового канала, а в личном звонке — собеседник.
    room: i64,
    line: Line,
    ssrc: u32,
    /// Отличает этот вход от прошлых: запоздавшие события их не касаются.
    generation: u64,
    capture: Capture,
    presenting: bool,
    people: HashMap<i64, CallParticipant>,
    watching: HashMap<String, u32>,
    connected: Option<oneshot::Sender<Result<()>>>,
    presentation_connected: Option<oneshot::Sender<Result<()>>>,
}

#[derive(Clone)]
enum Line {
    Room(CallHandle),
    Direct(direct::Direct),
}

impl Line {
    fn room(&self) -> Option<&CallHandle> {
        match self {
            Self::Room(call) => Some(call),
            Self::Direct(_) => None,
        }
    }

    fn direct(&self) -> Option<&direct::Direct> {
        match self {
            Self::Room(_) => None,
            Self::Direct(direct) => Some(direct),
        }
    }
}

impl Live {
    /// Обновляет список, который видит интерфейс.
    fn show_people(&mut self) {
        let Some(session) = &self.session else { return };
        let mut people: Vec<_> = session.people.values().map(present).collect();
        people.sort_by_cached_key(|p: &VoiceParticipant| (p.user.name.to_lowercase(), p.user.id));
        self.state.participants = people;
    }
}

/// Вход прервал сам человек: сообщать ему об этом незачем.
#[derive(Debug)]
struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("вход отменён")
    }
}

impl std::error::Error for Cancelled {}

impl Voice {
    pub fn new(settings: &Settings, emit: Emit) -> Result<Arc<Self>> {
        let (outgoing, mut to_send) = mpsc::channel::<(AudioTrack, Vec<i16>)>(64);
        let (events, mut inbox) = mpsc::unbounded_channel();

        // Обработчикам нужен контроллер, а ему — готовые движки, поэтому ссылка появляется позже.
        let owner: Arc<OnceLock<Weak<Self>>> = Arc::default();
        let find = move |owner: &OnceLock<Weak<Self>>| owner.get().and_then(Weak::upgrade);

        let call_owner = owner.clone();
        let calls = CallEngine::new(Box::new(move |event| match event {
            // Звук и видео идут напрямую: очередь добавила бы задержку.
            EngineEvent::Audio(frames) => {
                if let Some(voice) = find(&call_owner) {
                    let mut mixer = voice.audio.mixer();
                    frames.iter().for_each(|(ssrc, samples)| mixer.push(*ssrc, samples));
                }
            }
            EngineEvent::Video(frame) => {
                if let Some(voice) = find(&call_owner) {
                    voice.video.store(frame);
                }
            }
            other => drop(events.send(other)),
        }))?;

        let level_owner = owner.clone();
        let (microphone, system) = (outgoing.clone(), outgoing);
        let (device_emit, error_emit) = (emit.clone(), emit.clone());
        let audio = AudioEngine::new(
            &settings.audio,
            AudioCallbacks {
                voice: Box::new(move |samples| {
                    let _ = microphone.try_send((AudioTrack::Microphone, samples.to_vec()));
                }),
                system: Box::new(move |samples| {
                    let _ = system.try_send((AudioTrack::System, samples.to_vec()));
                }),
                level: Box::new(move |level| {
                    if let Some(voice) = find(&level_owner) {
                        voice.live.lock().last_level = level;
                    }
                }),
                devices_changed: Box::new(move || device_emit(AppEvent::DevicesChanged)),
                error: Box::new(move |text| error_emit(AppEvent::Notice { error: true, text })),
            },
        );
        #[cfg(target_os = "android")]
        let phone = {
            let (phone, states) = tokio::sync::watch::channel(None);
            mirror_to_phone(states);
            phone
        };
        let mail = direct::Mail::new(&owner);
        let voice = Arc::new(Self {
            calls,
            audio,
            video: VideoHub::default(),
            emit,
            telegram: Mutex::default(),
            operation: AsyncMutex::default(),
            live: Mutex::new(Live {
                volumes: Volumes {
                    voice: settings.user_volumes.clone(),
                    stream: settings.stream_volumes.clone(),
                },
                ..Default::default()
            }),
            incoming: Mutex::default(),
            calls_allowed: AtomicBool::new(settings.notifications.calls),
            bell: OnceLock::new(),
            mail,
            #[cfg(target_os = "android")]
            phone,
        });
        let _ = owner.set(Arc::downgrade(&voice));

        let weak = Arc::downgrade(&voice);
        tokio::spawn(async move {
            // Кадры идут строго по порядку, поэтому отправляет их одна задача.
            let mut blend = direct::Blend::default();
            while let Some((track, samples)) = to_send.recv().await {
                let Some(voice) = weak.upgrade() else { return };
                let room =
                    voice.live.lock().session.as_ref().map(|s| (s.room, s.line.room().is_some()));
                let (track, samples) = match (room, track) {
                    (Some((_, false)), AudioTrack::Microphone) => {
                        (track, blend.voice(Instant::now(), samples))
                    }
                    (Some((_, false)), AudioTrack::System) => {
                        match blend.stream(Instant::now(), &samples) {
                            Some(mixed) => (AudioTrack::Microphone, mixed),
                            None => continue,
                        }
                    }
                    _ => (track, samples),
                };
                if let Some((room, _)) = room {
                    // До подключения источник ещё не готов — такие кадры просто теряются.
                    let _ = voice.calls.send_audio(room, track, &samples).await;
                }
            }
        });

        let weak = Arc::downgrade(&voice);
        tokio::spawn(async move {
            while let Some(event) = inbox.recv().await {
                let Some(voice) = weak.upgrade() else { return };
                voice.on_engine_event(event);
            }
        });

        let weak = Arc::downgrade(&voice);
        tokio::spawn(async move {
            let mut said = Vec::new();
            let mut sent_level = MicLevel::default();
            loop {
                tokio::time::sleep(Duration::from_millis(80)).await;
                let Some(voice) = weak.upgrade() else { return };
                let now = voice.speaking();
                if now != said {
                    (voice.emit)(AppEvent::Speaking(now.clone()));
                    said = now;
                }
                let level = voice.live.lock().last_level;
                if level != sent_level {
                    (voice.emit)(AppEvent::MicLevel(level));
                    sent_level = level;
                }
            }
        });
        Ok(voice)
    }

    pub fn set_telegram(&self, telegram: Option<Arc<Telegram>>) {
        let gone = telegram.is_none();
        *self.telegram.lock() = telegram;
        if gone {
            self.stop_ringing(None);
        }
    }

    fn telegram(&self) -> Result<Arc<Telegram>> {
        self.telegram.lock().clone().context("сначала войдите в Telegram")
    }

    pub fn state(&self) -> VoiceState {
        self.live.lock().state.clone()
    }

    // ---------------------------------------------------------------- вход и выход

    pub async fn join(
        self: &Arc<Self>,
        server: i64,
        topic: Option<i32>,
        channel_name: String,
    ) -> Result<()> {
        let _guard = self.operation.lock().await;
        request_permission("microphone", "Без доступа к микрофону в голосовой канал не войти")
            .await?;
        self.leave_now().await;
        {
            let mut live = self.live.lock();
            live.state.status = VoiceStatus::Connecting;
            live.state.server_id = Some(server);
            live.state.topic_id = topic;
            live.state.channel_name = channel_name;
        }
        self.publish();

        let result = async {
            let telegram = self.telegram()?;
            let room = match topic {
                Some(topic) => telegram.enter_room(server, topic).await?,
                None => server,
            };
            self.connect(&telegram, room).await
        }
        .await;
        if result.is_err() {
            self.leave_now().await;
        }
        result
    }

    pub async fn leave(&self) {
        // Не ждём операцию входа: пользователь мог нажать «выйти» посреди неё.
        self.abort_connecting();
        let _guard = self.operation.lock().await;
        self.leave_now().await;
    }

    fn abort_connecting(&self) {
        let mut live = self.live.lock();
        if let Some(waiter) = live.session.as_mut().and_then(|s| s.connected.take()) {
            let _ = waiter.send(Err(Cancelled.into()));
        }
    }

    async fn connect(self: &Arc<Self>, telegram: &Arc<Telegram>, room: i64) -> Result<()> {
        let call = match telegram.current_call(room, true).await? {
            Some(call) => call,
            None => telegram.start_call(room).await.map_err(|error| {
                let text = tgd_telegram::explain(&error);
                error.context(format!(
                    "Голосовой чат здесь ещё не запущен, а начать его не вышло: {text}"
                ))
            })?,
        };

        call_trace::begin();
        // Прошлый звонок в той же группе мог остаться после обрыва, а с ним и показ экрана.
        self.audio.set_system_capture(None);
        let _ = self.calls.stop(room).await;
        self.video.forget(FrameSource::OwnScreen);
        self.video.forget(FrameSource::OwnCamera);
        let params = self.calls.create(room).await?;
        let ssrc = parse_ssrc(&params)?;
        let (connected, wait) = oneshot::channel();
        let muted = {
            let mut live = self.live.lock();
            live.state.room_id = Some(room);
            live.session = Some(Session {
                room,
                line: Line::Room(call.clone()),
                ssrc,
                generation: next_generation(),
                capture: Capture::default(),
                presenting: false,
                people: HashMap::new(),
                watching: HashMap::new(),
                connected: Some(connected),
                presentation_connected: None,
            });
            live.state.muted
        };

        self.calls.set_capture(room, &Capture::default()).await?;
        self.calls.enable_playback(room).await?;
        let joined = telegram.join_call(&call, params, muted, true).await?;
        call_trace::server(&joined.params);
        self.calls.connect(room, &joined.params, false).await?;
        if muted {
            self.calls.set_muted(room, true).await?;
        }
        self.audio.set_in_call(true);
        if let Err(error) = wait_connected(wait).await {
            return Err(match call_trace::explain() {
                Some(reason) => error.context(reason),
                None => error,
            });
        }
        call_trace::forget();

        let people = telegram.call_participants(&call).await?;
        self.update_people(room, people, true);
        self.live.lock().state.status = VoiceStatus::Connected;
        self.publish();
        self.start_keepalive();
        Ok(())
    }

    async fn leave_now(&self) {
        let session = self.live.lock().session.take();
        let mut goodbye = None;
        if let Some(session) = session {
            self.audio.set_in_call(false);
            self.audio.set_tone(None);
            let _ = self.calls.stop(session.room).await;
            match (session.line, self.telegram()) {
                (Line::Direct(direct), _) => goodbye = Some(direct),
                (Line::Room(call), Ok(telegram)) => {
                    if let Err(error) = telegram.leave_call(&call, session.ssrc).await {
                        tracing::debug!("выход из звонка: {error:#}");
                    }
                }
                (Line::Room(_), Err(_)) => {}
            }
        }
        self.video.clear();
        {
            let mut live = self.live.lock();
            // Выключенный микрофон остаётся выключенным и в следующем канале.
            let (muted, deafened) = (live.state.muted, live.state.deafened);
            live.state = VoiceState { muted, deafened, ..Default::default() };
        }
        self.publish();
        if let Some(direct) = goodbye {
            self.say_goodbye(direct).await;
        }
    }

    /// Раз в 15 секунд сверяется с сервером: тот мог забыть нас после смены сети.
    fn start_keepalive(self: &Arc<Self>) {
        let Some(generation) = self.generation() else { return };
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            // Изредка сервер отвечает «нет», хотя связь цела, а новый вход обрывает стрим.
            // Поэтому переспрашиваем.
            let mut missed = false;
            loop {
                tokio::time::sleep(Duration::from_secs(if missed { 3 } else { 15 })).await;
                let Some(voice) = weak.upgrade() else { return };
                if voice.generation() != Some(generation) {
                    return;
                }
                let Some((call, ssrc)) = voice
                    .live
                    .lock()
                    .session
                    .as_ref()
                    .and_then(|s| Some((s.line.room()?.clone(), s.ssrc)))
                else {
                    return;
                };
                let Ok(telegram) = voice.telegram() else { return };
                match telegram.still_in_call(&call, ssrc).await {
                    Ok(false) if missed => {
                        tracing::warn!("сервер дважды не нашёл нас в канале, входим заново");
                        voice.reconnect(generation);
                        return;
                    }
                    Ok(present) => {
                        if !present {
                            tracing::warn!("сервер не нашёл нас в канале, переспрашиваем");
                        }
                        missed = !present;
                    }
                    Err(error) => tracing::debug!("проверка присутствия: {error:#}"),
                }
            }
        });
    }

    fn generation(&self) -> Option<u64> {
        self.live.lock().session.as_ref().map(|s| s.generation)
    }

    fn reconnect(self: &Arc<Self>, generation: u64) {
        let voice = self.clone();
        tokio::spawn(async move {
            let _guard = voice.operation.lock().await;
            // Пока ждали, пользователь мог выйти или перейти в другой канал.
            if voice.generation() != Some(generation) {
                return;
            }
            let (room, had_stream) = {
                let mut live = voice.live.lock();
                live.state.status = VoiceStatus::Reconnecting;
                let Some(session) = &live.session else { return };
                (session.room, session.presenting)
            };
            voice.publish();
            for attempt in 0..RECONNECT_ATTEMPTS {
                tokio::time::sleep(Duration::from_millis(500 << attempt)).await;
                let Ok(telegram) = voice.telegram() else { break };
                match voice.connect(&telegram, room).await {
                    Ok(()) => {
                        {
                            let mut live = voice.live.lock();
                            live.state.screen = false;
                            live.state.camera = false;
                        }
                        voice.publish();
                        if had_stream {
                            voice.notice(false, "Связь восстановлена. Стрим нужно начать заново.");
                        }
                        return;
                    }
                    Err(error) => tracing::warn!("переподключение: {error:#}"),
                }
            }
            voice.leave_now().await;
            voice.notice(true, "Не удалось восстановить связь с голосовым каналом");
        });
    }

    // ---------------------------------------------------------------- микрофон и звук

    pub async fn set_muted(&self, muted: bool) -> Result<()> {
        {
            let mut live = self.live.lock();
            live.state.muted = muted;
            // Включить микрофон, не слыша остальных, нельзя — как и в Discord.
            if !muted {
                live.state.deafened = false;
            }
        }
        self.apply_mute().await
    }

    pub async fn set_deafened(&self, deafened: bool) -> Result<()> {
        {
            let mut live = self.live.lock();
            if deafened && !live.state.deafened {
                live.muted_before_deafen = live.state.muted;
                live.state.muted = true;
            } else if !deafened && live.state.deafened {
                live.state.muted = live.muted_before_deafen;
            }
            live.state.deafened = deafened;
        }
        self.apply_mute().await
    }

    async fn apply_mute(&self) -> Result<()> {
        let (muted, deafened, camera, call) = {
            let mut live = self.live.lock();
            let live = &mut *live;
            let muted = live.state.muted;
            if let Some(session) = &mut live.session
                && session.line.direct().is_some()
            {
                // О своём микрофоне в личном звонке сервер нам не сообщает.
                session.people.values_mut().filter(|p| p.me).for_each(|me| me.muted = muted);
            }
            let direct = live.session.as_ref().is_some_and(|s| s.line.direct().is_some());
            if direct {
                live.show_people();
            }
            let call = live.session.as_ref().map(|s| {
                (s.room, s.line.room().cloned(), s.capture.system_audio, s.connected.is_some())
            });
            (live.state.muted, live.state.deafened, live.state.camera, call)
        };
        // Сначала — локально и мгновенно: тишина не должна зависеть от сети.
        self.audio.set_muted(muted);
        self.audio.set_deafened(deafened);
        self.publish();
        match call {
            Some((room, Some(call), ..)) => {
                self.calls.set_muted(room, muted).await?;
                self.telegram()?.update_self(&call, muted, !camera).await?;
            }
            // До соединения глушить нечего: микрофон выключат, когда оно появится. А со звуком
            // стрима дорожка общая — голос из неё уже убрал звуковой движок.
            Some((user, None, stream_sound, false)) => {
                self.calls.set_muted(user, muted && !stream_sound).await?;
            }
            Some((_, None, _, true)) | None => {}
        }
        Ok(())
    }

    /// `stream` — менять громкость не голоса, а звука стрима.
    pub fn set_user_volume(&self, user: i64, volume: f32, stream: bool) {
        let mut live = self.live.lock();
        let volumes = if stream { &mut live.volumes.stream } else { &mut live.volumes.voice };
        volumes.insert(user, volume);
        if let Some(person) = live.session.as_ref().and_then(|s| s.people.get(&user)) {
            let mut mixer = self.audio.mixer();
            live.volumes.of(person).for_each(|(ssrc, volume)| mixer.set_volume(ssrc, volume));
        }
    }

    fn speaking(&self) -> Vec<i64> {
        let heard = self.audio.mixer().speaking();
        let live = self.live.lock();
        let Some(session) = &live.session else { return Vec::new() };
        let mut ids: Vec<i64> = session
            .people
            .iter()
            .filter(|(_, p)| {
                if p.me {
                    live.last_level.open && live.last_level.output > 0.02 && !live.state.muted
                } else {
                    // Звук чужого стрима — не речь, рамку он не зажигает.
                    heard.contains(&p.ssrc)
                }
            })
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        ids
    }

    /// Строки оверлея Android: кто в канале и кто говорит.
    #[cfg(target_os = "android")]
    pub fn overlay_people(&self, speaking_only: bool) -> Option<Vec<serde_json::Value>> {
        let speaking = self.speaking();
        let state = self.state();
        let people: Vec<_> = state
            .participants
            .iter()
            .map(|p| (p, speaking.contains(&p.user.id)))
            .filter(|(_, speaks)| !speaking_only || *speaks)
            .take(12)
            .map(|(p, speaks)| {
                serde_json::json!({ "name": p.user.name, "speaking": speaks, "muted": p.muted })
            })
            .collect();
        (!people.is_empty()).then_some(people)
    }

    // ---------------------------------------------------------------- камера и стрим

    pub async fn video_sources(&self) -> Result<VideoSources> {
        CallEngine::video_sources().await
    }

    pub async fn start_screen(
        &self,
        device: String,
        quality: StreamQuality,
        system_audio: Option<String>,
    ) -> Result<()> {
        let _guard = self.operation.lock().await;
        let (room, line, mut capture) = self.capture_context()?;
        if self.live.lock().state.screen {
            bail!("Стрим уже идёт");
        }
        let Some(call) = line.room().cloned() else {
            request_permission("screen", "Без разрешения показать экран нельзя").await?;
            return self.show_direct(Some(video_input(device, quality)), system_audio, None).await;
        };
        if self.calls.mode(room).await? != ConnectionMode::Rtc {
            bail!("Стримить пока нельзя: вы здесь только слушатель");
        }
        request_permission("screen", "Без разрешения показать экран нельзя").await?;
        capture.screen = Some(video_input(device, quality));
        capture.system_audio = system_audio.is_some();
        self.calls.set_capture(room, &capture).await?;

        let (connected, wait) = oneshot::channel();
        if let Some(session) = &mut self.live.lock().session {
            session.presentation_connected = Some(connected);
            session.capture = capture.clone();
        }
        let started = async {
            let params = self.calls.init_presentation(room).await?;
            let telegram = self.telegram()?;
            let joined = telegram.join_presentation(&call, params).await?;
            self.calls.connect(room, &joined.params, true).await?;
            wait_connected(wait).await
        }
        .await;
        if let Err(error) = started {
            self.stop_screen_now().await;
            return Err(error);
        }
        self.audio.set_system_capture(system_audio);
        {
            let mut live = self.live.lock();
            live.state.screen = true;
            if let Some(session) = &mut live.session {
                session.presenting = true;
            }
        }
        self.publish();
        Ok(())
    }

    pub async fn stop_screen(&self) {
        let _guard = self.operation.lock().await;
        self.stop_screen_now().await;
    }

    async fn stop_screen_now(&self) {
        self.audio.set_system_capture(None);
        let Ok((room, line, mut capture)) = self.capture_context() else { return };
        let Some(call) = line.room().cloned() else {
            if let Err(error) = self.show_direct(None, None, None).await {
                tracing::warn!("остановка стрима: {error:#}");
            }
            return;
        };
        capture.screen = None;
        capture.system_audio = false;
        let _ = self.calls.stop_presentation(room).await;
        if let Err(error) = self.calls.set_capture(room, &capture).await {
            tracing::warn!("остановка захвата: {error:#}");
        }
        if let Ok(telegram) = self.telegram() {
            let _ = telegram.leave_presentation(&call).await;
        }
        self.video.forget(FrameSource::OwnScreen);
        {
            let mut live = self.live.lock();
            live.state.screen = false;
            if let Some(session) = &mut live.session {
                session.presenting = false;
                session.presentation_connected = None;
                session.capture = capture;
            }
        }
        self.publish();
    }

    /// `None` выключает камеру.
    pub async fn set_camera(&self, device: Option<String>) -> Result<()> {
        let _guard = self.operation.lock().await;
        if device.is_some() {
            request_permission("camera", "Нет доступа к камере").await?;
        }
        self.set_camera_now(device).await
    }

    async fn set_camera_now(&self, device: Option<String>) -> Result<()> {
        let (room, line, mut capture) = self.capture_context()?;
        let enabled = device.is_some();
        let camera = device.map(|id| video_input(id, StreamQuality::P720F30));
        let Some(call) = line.room().cloned() else {
            if !enabled && capture.camera.is_none() {
                return Ok(());
            }
            return self.show_direct(None, None, camera).await;
        };
        capture.camera = camera;
        self.calls.set_capture(room, &capture).await?;
        let muted = {
            let mut live = self.live.lock();
            live.state.camera = enabled;
            if let Some(session) = &mut live.session {
                session.capture = capture;
            }
            live.state.muted
        };
        if !enabled {
            self.video.forget(FrameSource::OwnCamera);
        }
        self.publish();
        self.telegram()?.update_self(&call, muted, !enabled).await
    }

    fn capture_context(&self) -> Result<(i64, Line, Capture)> {
        let live = self.live.lock();
        let session = live.session.as_ref().context("Сначала войдите в голосовой канал")?;
        Ok((session.room, session.line.clone(), session.capture.clone()))
    }

    /// Начинает или прекращает смотреть чужую камеру или стрим. Пока не смотрим — не качаем.
    pub async fn watch(&self, endpoint: String, active: bool) -> Result<()> {
        let (room, target) = {
            let live = self.live.lock();
            let session = live.session.as_ref().context("Вы не в голосовом канале")?;
            if session.watching.contains_key(&endpoint) == active {
                return Ok(());
            }
            let target = session.people.values().find_map(|p| {
                [&p.camera, &p.screen]
                    .into_iter()
                    .flatten()
                    .find(|v| v.endpoint == endpoint)
                    .map(|v| (p.user.id, v.groups.clone()))
            });
            (session.room, target)
        };
        if !active {
            self.forget_video(&endpoint);
            if tgd_calls::is_direct(room) {
                return Ok(());
            }
            return self.calls.remove_video(room, &endpoint).await;
        }
        let (user, groups) = target.context("Трансляция уже закончилась")?;
        if tgd_calls::is_direct(room) {
            // Видео личного звонка приходит и так, просить о нём не нужно.
            if let Some(session) = &mut self.live.lock().session {
                session.watching.insert(endpoint, tgd_calls::PEER);
            }
            return Ok(());
        }
        let groups: Vec<_> =
            groups.into_iter().map(|(semantics, ssrcs)| SourceGroup { semantics, ssrcs }).collect();
        let ssrc = self.calls.add_video(room, user, &endpoint, &groups).await?;
        if let Some(session) = &mut self.live.lock().session {
            session.watching.insert(endpoint, ssrc);
        }
        Ok(())
    }

    fn forget_video(&self, endpoint: &str) {
        let ssrc = self.live.lock().session.as_mut().and_then(|s| s.watching.remove(endpoint));
        if let Some(ssrc) = ssrc {
            self.video.forget(FrameSource::Remote(ssrc));
        }
    }

    /// Кадр для интерфейса: `key` — endpoint участника или [`OWN_CAMERA`]/[`OWN_SCREEN`].
    pub fn frame(&self, key: &str, after: u32, max_width: u32) -> Vec<u8> {
        let source = match key {
            OWN_CAMERA => FrameSource::OwnCamera,
            OWN_SCREEN => FrameSource::OwnScreen,
            endpoint => {
                let live = self.live.lock();
                match live.session.as_ref().and_then(|s| s.watching.get(endpoint)) {
                    Some(ssrc) => FrameSource::Remote(*ssrc),
                    None => return Vec::new(),
                }
            }
        };
        self.video.packet(source, after, max_width)
    }

    // ---------------------------------------------------------------- события

    fn on_engine_event(self: &Arc<Self>, event: EngineEvent) {
        match event {
            EngineEvent::Connection { chat, presentation, state } => {
                self.on_connection(chat, presentation, state);
            }
            EngineEvent::UnknownSpeaker { chat } => {
                let voice = self.clone();
                tokio::spawn(async move {
                    let Ok((room, Line::Room(call), _)) = voice.capture_context() else { return };
                    if room != chat {
                        return;
                    }
                    let Ok(telegram) = voice.telegram() else { return };
                    if let Ok(people) = telegram.call_participants(&call).await {
                        voice.update_people(room, people, true);
                    }
                });
            }
            EngineEvent::CaptureEnded { chat, screen } => {
                if self.live.lock().session.as_ref().is_none_or(|s| s.room != chat) {
                    return;
                }
                let voice = self.clone();
                tokio::spawn(async move {
                    if screen {
                        voice.stop_screen().await;
                        voice.notice(false, "Показ экрана остановлен");
                    } else {
                        let _ = voice.set_camera(None).await;
                        voice.notice(true, "Камера отключилась");
                    }
                });
            }
            EngineEvent::Control(control) => {
                let voice = self.clone();
                tokio::spawn(async move {
                    match control {
                        CallControl::Leave => voice.leave().await,
                        CallControl::Answer => {
                            if let Err(error) = voice.answer(None).await {
                                voice.notice(true, &tgd_telegram::explain(&error));
                            }
                        }
                        CallControl::Decline => voice.decline().await,
                        CallControl::ToggleMute => {
                            let muted = voice.live.lock().state.muted;
                            if let Err(error) = voice.set_muted(!muted).await {
                                voice.notice(true, &tgd_telegram::explain(&error));
                            }
                        }
                    }
                });
            }
            EngineEvent::BroadcastTime { chat } => {
                let voice = self.clone();
                tokio::spawn(async move {
                    let Ok((_, Line::Room(call), _)) = voice.capture_context() else { return };
                    let Ok(telegram) = voice.telegram() else { return };
                    let time = telegram.stream_time(&call).await.unwrap_or(0);
                    let _ = voice.calls.send_broadcast_time(chat, time).await;
                });
            }
            EngineEvent::BroadcastPart { chat, request } => {
                let voice = self.clone();
                tokio::spawn(async move {
                    let Ok((_, Line::Room(call), _)) = voice.capture_context() else { return };
                    let Ok(telegram) = voice.telegram() else { return };
                    let part = telegram
                        .stream_part(
                            &call,
                            request.timestamp,
                            request.channel_id,
                            request.quality,
                            request.limit,
                        )
                        .await;
                    let (status, data) = match part {
                        Ok(StreamPart::Ready(data)) => (PartStatus::Success, Some(data)),
                        Ok(StreamPart::Resync) => (PartStatus::ResyncNeeded, None),
                        Ok(StreamPart::NotReady) | Err(_) => (PartStatus::NotReady, None),
                    };
                    let _ = voice
                        .calls
                        .send_broadcast_part(chat, &request, status, data.as_deref())
                        .await;
                });
            }
            EngineEvent::Signal { chat, data } => self.on_signal(chat, data),
            EngineEvent::PeerMedia { chat, media, active } => {
                self.on_peer_media(chat, media, active);
            }
            EngineEvent::Audio(_) | EngineEvent::Video(_) => {}
        }
    }

    fn on_connection(self: &Arc<Self>, chat: i64, presentation: bool, state: ConnectionState) {
        let mut lost = None;
        {
            let mut live = self.live.lock();
            let connected = live.state.status == VoiceStatus::Connected;
            let Some(session) = live.session.as_mut().filter(|s| s.room == chat) else { return };
            if session.line.direct().is_some() && session.connected.is_none() {
                drop(live);
                return self.on_direct_connection(state);
            }
            let waiter = if presentation {
                &mut session.presentation_connected
            } else {
                &mut session.connected
            };
            match state {
                ConnectionState::Connecting => {}
                ConnectionState::Connected => {
                    if let Some(waiter) = waiter.take() {
                        let _ = waiter.send(Ok(()));
                    }
                }
                ConnectionState::Failed | ConnectionState::Closed => match waiter.take() {
                    Some(waiter) => {
                        let _ = waiter.send(Err(anyhow!("Соединение не установилось")));
                    }
                    None if !presentation && connected => lost = Some(session.generation),
                    None => {}
                },
            }
        }
        if let Some(generation) = lost {
            tracing::warn!("соединение с каналом пропало: {state:?}");
            self.reconnect(generation);
        }
    }

    pub fn on_call_signal(self: &Arc<Self>, signal: CallSignal) {
        match signal {
            CallSignal::Phone(signal) => self.on_phone(signal),
            CallSignal::Participants { chat, changed } => self.update_people(chat, changed, false),
            CallSignal::Ended { chat } => {
                if self.live.lock().session.as_ref().is_some_and(|s| s.room == chat) {
                    let voice = self.clone();
                    tokio::spawn(async move {
                        voice.leave().await;
                        voice.notice(false, "Голосовой чат завершён");
                    });
                }
            }
        }
    }

    /// `full` — пришёл весь список, а не изменения.
    fn update_people(self: &Arc<Self>, chat: i64, changed: Vec<CallParticipant>, full: bool) {
        let mut stopped = Vec::new();
        let mut rejoin = None;
        {
            let mut live = self.live.lock();
            let live = &mut *live;
            let Some(session) = live.session.as_mut().filter(|s| s.room == chat) else { return };
            let mut mixer = self.audio.mixer();
            let before: Vec<String> = endpoints(session.people.values());
            if full {
                session.people.clear();
            }
            for person in changed {
                let id = person.user.id;
                if person.left {
                    // Наш собственный прошлый вход тоже приходит как «вышел».
                    if person.me && person.ssrc != session.ssrc {
                        continue;
                    }
                    if let Some(gone) = session.people.remove(&id) {
                        live.volumes.of(&gone).for_each(|(ssrc, _)| mixer.remove(ssrc));
                    }
                    continue;
                }
                if person.me {
                    let blocked = person.muted && !person.can_self_unmute;
                    // Из зрителя в собеседники: нужен новый вход с настоящим соединением.
                    if live.state.muted_by_admin && !blocked {
                        rejoin = Some(session.generation);
                    }
                    live.state.muted_by_admin = blocked;
                } else {
                    let volumes = live.volumes.of(&person);
                    volumes.for_each(|(ssrc, volume)| mixer.set_volume(ssrc, volume));
                }
                session.people.insert(id, person);
            }
            let after = endpoints(session.people.values());
            stopped.extend(before.into_iter().filter(|e| !after.contains(e)));

            live.show_people();
        }
        for endpoint in stopped {
            self.forget_video(&endpoint);
            let voice = self.clone();
            tokio::spawn(async move {
                let _ = voice.calls.remove_video(chat, &endpoint).await;
            });
        }
        if let Some(generation) = rejoin {
            let voice = self.clone();
            tokio::spawn(async move {
                if voice.calls.mode(chat).await.is_ok_and(|m| m != ConnectionMode::Rtc) {
                    voice.reconnect(generation);
                }
            });
        }
        self.publish();
    }

    fn publish(&self) {
        let state = self.state();
        #[cfg(target_os = "android")]
        {
            let next = describe_for_phone(&state);
            self.phone.send_if_modified(|shown| {
                let changed = *shown != next;
                *shown = next;
                changed
            });
        }
        (self.emit)(AppEvent::Voice(state));
    }

    fn notice(&self, error: bool, text: &str) {
        (self.emit)(AppEvent::Notice { error, text: text.into() });
    }
}

fn endpoints<'a>(people: impl Iterator<Item = &'a CallParticipant>) -> Vec<String> {
    people
        .flat_map(|p| [&p.camera, &p.screen])
        .flatten()
        .map(|video| video.endpoint.clone())
        .collect()
}

fn present(person: &CallParticipant) -> VoiceParticipant {
    let stream = |video: &Option<tgd_telegram::RemoteVideo>| {
        video.as_ref().map(|v| VideoStream { endpoint: v.endpoint.clone(), paused: v.paused })
    };
    VoiceParticipant {
        user: person.user.clone(),
        me: person.me,
        muted: person.muted,
        camera: stream(&person.camera),
        screen: stream(&person.screen),
    }
}

fn video_input(device: String, quality: StreamQuality) -> VideoInput {
    let (width, height, fps) = quality.dimensions();
    VideoInput { device, width, height, fps }
}

async fn wait_connected(wait: oneshot::Receiver<Result<()>>) -> Result<()> {
    match tokio::time::timeout(CONNECT_TIMEOUT, wait).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => bail!("Подключение прервано"),
        Err(_) => bail!("Голосовой сервер Telegram не отвечает"),
    }
}

/// SSRC микрофона из параметров, которые отправляются в Telegram.
fn parse_ssrc(params: &str) -> Result<u32> {
    let json: serde_json::Value = serde_json::from_str(params)?;
    let ssrc = json.get("ssrc").and_then(serde_json::Value::as_i64).context("нет ssrc")?;
    // Библиотека пишет его знаковым, Telegram принимает так же.
    Ok(ssrc as u32)
}

fn next_generation() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Relaxed)
}

pub(crate) async fn request_permission(_kind: &'static str, _refusal: &str) -> Result<()> {
    #[cfg(target_os = "android")]
    if !tgd_calls::platform::request_permission(_kind).await? {
        bail!("{_refusal}");
    }
    Ok(())
}

/// Держит уведомление и сервис Android в ногу с разговором. Промежуточные состояния, не
/// успевшие показаться, пропускаются.
#[cfg(target_os = "android")]
fn mirror_to_phone(mut states: tokio::sync::watch::Receiver<Option<String>>) {
    tokio::spawn(async move {
        while states.changed().await.is_ok() {
            let state = states.borrow_and_update().clone();
            if let Err(error) = tgd_calls::platform::set_call_state(state).await {
                tracing::warn!("сервис разговора: {error:#}");
            }
        }
    });
}

#[cfg(target_os = "android")]
fn describe_for_phone(state: &VoiceState) -> Option<String> {
    (state.status != VoiceStatus::Idle).then(|| {
        serde_json::json!({
            "title": state.channel_name,
            "status": state.status,
            "muted": state.muted,
            "people": if state.direct.is_some() { 0 } else { state.participants.len() },
        })
        .to_string()
    })
}
