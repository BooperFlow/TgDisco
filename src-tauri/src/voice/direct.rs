//! Личные звонки. Всё, кроме установки связи, у них общее с голосовыми каналами: микрофон и
//! шумодав, громкость человека, камера, стрим, оверлей.

use std::collections::VecDeque;
use std::time::Instant;

use tgd_audio::{FRAME, Tone};
use tgd_calls::{PEER, PeerMedia};
use tgd_shared::{DirectCall, IncomingCall, User};
use tgd_telegram::{HangUp, PhoneHandle, PhoneSignal, RemoteVideo};

use super::*;

/// За это время вызов обычно доходит хотя бы до одного устройства.
const REACH_TIMEOUT: Duration = Duration::from_secs(30);
/// Столько звонит и сам Telegram.
const RING_TIMEOUT: Duration = Duration::from_secs(90);
const LINK_TIMEOUT: Duration = Duration::from_secs(30);
const HANG_UP_WAIT: Duration = Duration::from_secs(5);
const BUSY_TONE: Duration = Duration::from_millis(2200);

const CAMERA: &str = "direct-camera";
const SCREEN: &str = "direct-screen";

/// Состояние личного звонка, пока он идёт.
#[derive(Clone)]
pub(super) struct Direct {
    call: Option<PhoneHandle>,
    /// Что сказать Telegram, если разговор закончим мы; `None` — его уже закончили без нас.
    farewell: Option<HangUp>,
    since: Option<Instant>,
    /// Кому интересны шаги Telegram, пока связь устанавливается.
    steps: Option<mpsc::UnboundedSender<PhoneSignal>>,
    /// Служебные данные, которые обогнали само соединение; `None` — оно уже готово.
    early: Option<Vec<Vec<u8>>>,
}

pub(super) struct Incoming {
    call: PhoneHandle,
    user: User,
    video: bool,
    key_hash: Vec<u8>,
}

/// Почему разговор не состоялся.
enum Halt {
    /// Передумали мы сами.
    Cancelled,
    They(HangUp),
    NoAnswer,
    Unreachable,
    Failed(anyhow::Error),
}

impl From<anyhow::Error> for Halt {
    fn from(error: anyhow::Error) -> Self {
        Self::Failed(error)
    }
}

type Steps = mpsc::UnboundedReceiver<PhoneSignal>;
type Waiting = oneshot::Receiver<Result<()>>;

/// Подмешивает звук стрима к микрофону: отдельной дорожки для него в личном звонке нет.
#[derive(Default)]
pub(super) struct Blend {
    stream: VecDeque<i16>,
    voice_at: Option<Instant>,
}

impl Blend {
    /// Микрофон молчит дольше — значит, выключен, и звук стрима пора слать без него.
    const VOICE_GAP: Duration = Duration::from_millis(60);
    const LIMIT: usize = 10 * FRAME;

    pub fn voice(&mut self, now: Instant, mut samples: Vec<i16>) -> Vec<i16> {
        self.voice_at = Some(now);
        if self.stream.len() >= samples.len() {
            for (sample, extra) in samples.iter_mut().zip(self.stream.drain(..FRAME)) {
                *sample = sample.saturating_add(extra);
            }
        }
        samples
    }

    pub fn stream(&mut self, now: Instant, stereo: &[i16]) -> Option<Vec<i16>> {
        let mono = stereo.as_chunks::<2>().0.iter();
        self.stream.extend(mono.map(|[left, right]| left.midpoint(*right)));
        let extra = self.stream.len().saturating_sub(Self::LIMIT);
        self.stream.drain(..extra);
        let silent = self.voice_at.is_none_or(|at| now.duration_since(at) > Self::VOICE_GAP);
        (silent && self.stream.len() >= FRAME).then(|| self.stream.drain(..FRAME).collect())
    }
}

/// Очереди служебных данных. Порядок в них важен, поэтому каждую разбирает одна задача.
pub(super) struct Mail {
    outgoing: mpsc::UnboundedSender<(i64, Vec<u8>)>,
    incoming: mpsc::UnboundedSender<(i64, Vec<u8>)>,
}

impl Mail {
    pub fn new(owner: &Arc<OnceLock<Weak<Voice>>>) -> Self {
        let (outgoing, mut to_telegram) = mpsc::unbounded_channel::<(i64, Vec<u8>)>();
        let (incoming, mut to_engine) = mpsc::unbounded_channel::<(i64, Vec<u8>)>();
        let find = |owner: &OnceLock<Weak<Voice>>| owner.get().and_then(Weak::upgrade);
        let voice = owner.clone();
        tokio::spawn(async move {
            while let Some((user, data)) = to_telegram.recv().await {
                let Some(voice) = find(&voice) else { return };
                let Some(call) = voice.phone_of(user) else { continue };
                let Ok(telegram) = voice.telegram() else { continue };
                if let Err(error) = telegram.send_phone_data(&call, data).await {
                    tracing::debug!("данные звонка не отправлены: {error:#}");
                }
            }
        });
        let voice = owner.clone();
        tokio::spawn(async move {
            while let Some((user, data)) = to_engine.recv().await {
                let Some(voice) = find(&voice) else { return };
                if let Err(error) = voice.calls.signal(user, &data).await {
                    tracing::debug!("данные звонка не приняты: {error:#}");
                }
            }
        });
        Self { outgoing, incoming }
    }
}

impl Voice {
    /// Принимать ли звонки на этом устройстве.
    pub fn allow_calls(&self, allow: bool) {
        self.calls_allowed.store(allow, Relaxed);
        if !allow {
            self.stop_ringing(None);
        }
    }

    /// Кто узнаёт о входящем звонке раньше интерфейса: уведомления.
    pub fn set_bell(&self, bell: impl Fn(Option<IncomingCall>) + Send + Sync + 'static) {
        let _ = self.bell.set(Box::new(bell));
    }

    pub fn incoming(&self) -> Option<IncomingCall> {
        let incoming = self.incoming.lock();
        incoming.as_ref().map(|i| IncomingCall { user: i.user.clone(), video: i.video })
    }

    fn phone_of(&self, user: i64) -> Option<PhoneHandle> {
        let live = self.live.lock();
        let session = live.session.as_ref().filter(|s| s.room == user)?;
        session.line.direct()?.call.clone()
    }

    /// Меняет состояние личного звонка, если он ещё идёт.
    fn with_direct<T>(&self, change: impl FnOnce(&mut VoiceState, &mut Direct) -> T) -> Option<T> {
        let mut live = self.live.lock();
        let live = &mut *live;
        match &mut live.session.as_mut()?.line {
            Line::Direct(direct) => Some(change(&mut live.state, direct)),
            Line::Room(_) => None,
        }
    }

    // ---------------------------------------------------------------- вызов

    /// Звонит человеку. `camera` — начать разговор с включённой камерой.
    pub async fn call(self: &Arc<Self>, user: i64, camera: Option<String>) -> Result<()> {
        // Он уже звонит нам сам: достаточно ответить.
        if self.incoming().is_some_and(|incoming| incoming.user.id == user) {
            return self.answer(camera).await;
        }
        let _guard = self.operation.lock().await;
        self.ask_for_devices(camera.is_some()).await?;
        self.leave_now().await;
        let telegram = self.telegram()?;
        let person = telegram.person(user);
        let (news, wait) = self.begin(&telegram, person, None)?;
        let outcome = self.dial(&telegram, user, camera.is_some(), news, wait).await;
        self.conclude(outcome, camera).await
    }

    /// Отвечает на входящий звонок.
    pub async fn answer(self: &Arc<Self>, camera: Option<String>) -> Result<()> {
        let incoming = self.stop_ringing(None).context("Звонок уже завершён")?;
        self.abort_connecting();
        let _guard = self.operation.lock().await;
        let telegram = self.telegram()?;
        if let Err(error) = self.ask_for_devices(camera.is_some()).await {
            self.refuse(incoming.call).await;
            return Err(error);
        }
        self.leave_now().await;
        let user = incoming.user.id;
        let (news, wait) = self.begin(&telegram, incoming.user, Some(incoming.call.clone()))?;
        let pick_up = self.pick_up(&telegram, user, &incoming.call, &incoming.key_hash, news, wait);
        let outcome = pick_up.await;
        self.conclude(outcome, camera).await
    }

    pub async fn decline(&self) {
        if let Some(incoming) = self.stop_ringing(None) {
            self.refuse(incoming.call).await;
        }
    }

    async fn refuse(&self, call: PhoneHandle) {
        let Ok(telegram) = self.telegram() else { return };
        if let Err(error) = telegram.hang_up(&call, HangUp::Busy, 0).await {
            tracing::debug!("отказ от звонка: {error:#}");
        }
    }

    async fn ask_for_devices(&self, camera: bool) -> Result<()> {
        request_permission("microphone", "Без доступа к микрофону не поговорить").await?;
        if camera {
            request_permission("camera", "Нет доступа к камере").await?;
        }
        Ok(())
    }

    /// Показывает звонок и заводит всё, что нужно до первого ответа Telegram.
    fn begin(
        &self,
        telegram: &Telegram,
        person: User,
        incoming: Option<PhoneHandle>,
    ) -> Result<(Steps, Waiting)> {
        let me = telegram.me()?;
        let (steps, news) = mpsc::unbounded_channel();
        let (connected, wait) = oneshot::channel();
        let calling = incoming.is_none();
        {
            let mut live = self.live.lock();
            let live = &mut *live;
            let side = |user: &User, me: bool, muted: bool| CallParticipant {
                user: user.clone(),
                me,
                left: false,
                ssrc: if me { 0 } else { PEER },
                muted,
                can_self_unmute: true,
                camera: None,
                screen: None,
            };
            let muted = live.state.muted;
            let people = HashMap::from([
                (me.id, side(&me, true, muted)),
                (person.id, side(&person, false, false)),
            ]);
            live.session = Some(Session {
                room: person.id,
                line: Line::Direct(Direct {
                    call: incoming,
                    farewell: Some(if calling { HangUp::Missed } else { HangUp::Ended }),
                    since: None,
                    steps: Some(steps),
                    early: Some(Vec::new()),
                }),
                ssrc: 0,
                generation: next_generation(),
                capture: Capture::default(),
                presenting: false,
                people,
                watching: HashMap::new(),
                connected: Some(connected),
                presentation_connected: None,
            });
            live.state.status =
                if calling { VoiceStatus::Calling } else { VoiceStatus::Connecting };
            live.state.channel_name = person.name.clone();
            live.state.direct =
                Some(DirectCall { user: person, ringing: false, emojis: String::new() });
            live.show_people();
        }
        call_trace::begin();
        self.publish();
        Ok((news, wait))
    }

    /// Общее для обеих сторон: движок, ключи и микрофон ещё до соединения.
    async fn prepare(
        &self,
        telegram: &Telegram,
        user: i64,
        key_hash: Option<&[u8]>,
    ) -> Result<Vec<u8>> {
        let numbers = telegram.key_numbers().await?;
        let _ = self.calls.stop(user).await;
        let key = self.calls.create_direct(user, numbers, key_hash).await?;
        self.calls.set_capture(user, &Capture::default()).await?;
        self.calls.enable_playback(user).await?;
        Ok(key)
    }

    async fn dial(
        &self,
        telegram: &Telegram,
        user: i64,
        video: bool,
        mut news: Steps,
        mut wait: Waiting,
    ) -> Result<(), Halt> {
        let ours = CallEngine::protocol().await?;
        let key_hash = self.prepare(telegram, user, None).await?;
        if let Some(halt) = cancelled(&mut wait) {
            return Err(halt);
        }
        let call = telegram.request_phone(user, key_hash, video, &ours).await?;
        self.with_direct(|_, direct| direct.call = Some(call.clone()));

        let started = tokio::time::Instant::now();
        let mut ringing = false;
        let their_key = loop {
            let deadline = started + if ringing { RING_TIMEOUT } else { REACH_TIMEOUT };
            tokio::select! {
                end = &mut wait => return Err(halt(end)),
                step = news.recv() => match step {
                    Some(PhoneSignal::Ringing { id }) if id == call.id => {
                        ringing = true;
                        self.with_direct(|state, _| {
                            if let Some(direct) = &mut state.direct {
                                direct.ringing = true;
                            }
                        });
                        self.audio.set_tone(Some(Tone::Ringback));
                        self.publish();
                    }
                    Some(PhoneSignal::Accepted { id, key }) if id == call.id => break key,
                    Some(PhoneSignal::Ended { id, reason }) if id == call.id => {
                        return Err(Halt::They(reason));
                    }
                    Some(_) => {}
                    None => return Err(Halt::Cancelled),
                },
                () = tokio::time::sleep_until(deadline) => {
                    return Err(if ringing { Halt::NoAnswer } else { Halt::Unreachable });
                }
            }
        };
        self.audio.set_tone(None);
        self.with_direct(|state, direct| {
            state.status = VoiceStatus::Connecting;
            direct.farewell = Some(HangUp::Ended);
        });
        self.publish();
        let (key, fingerprint) = self.calls.exchange(user, &their_key, 0).await?;
        let route = telegram.confirm_phone(&call, key, fingerprint, &ours).await?;
        self.link_up(user, call.id, &route, news, wait).await
    }

    async fn pick_up(
        &self,
        telegram: &Telegram,
        user: i64,
        call: &PhoneHandle,
        key_hash: &[u8],
        mut news: Steps,
        mut wait: Waiting,
    ) -> Result<(), Halt> {
        let ours = CallEngine::protocol().await?;
        let key = self.prepare(telegram, user, Some(key_hash)).await?;
        telegram.accept_phone(call, key, &ours).await?;
        let deadline = tokio::time::sleep(LINK_TIMEOUT);
        tokio::pin!(deadline);
        let (their_key, fingerprint, route) = loop {
            tokio::select! {
                end = &mut wait => return Err(halt(end)),
                step = news.recv() => match step {
                    Some(PhoneSignal::Ready { id, key, fingerprint, route }) if id == call.id => {
                        break (key, fingerprint, route);
                    }
                    Some(PhoneSignal::Ended { id, reason }) if id == call.id => {
                        return Err(Halt::They(reason));
                    }
                    Some(_) => {}
                    None => return Err(Halt::Cancelled),
                },
                () = &mut deadline => return Err(anyhow!("Собеседник не отвечает").into()),
            }
        };
        // Здесь библиотека сверяет ключ с обещанным отпечатком: подмену она не примет.
        self.calls
            .exchange(user, &their_key, fingerprint)
            .await
            .context("Ключ разговора не совпал, звонок прерван")?;
        self.link_up(user, call.id, &route, news, wait).await
    }

    /// Ключ готов у обоих: соединяемся.
    async fn link_up(
        &self,
        user: i64,
        call: i64,
        route: &tgd_shared::PhoneRoute,
        mut news: Steps,
        mut wait: Waiting,
    ) -> Result<(), Halt> {
        let emojis = self.calls.emojis(user).await.unwrap_or_else(|error| {
            tracing::warn!("эмодзи ключа: {error:#}");
            String::new()
        });
        self.calls.connect_direct(user, route).await?;
        self.with_direct(|state, direct| {
            for data in direct.early.take().into_iter().flatten() {
                let _ = self.mail.incoming.send((user, data));
            }
            if let Some(shown) = &mut state.direct {
                shown.emojis = emojis;
            }
        });
        // Голос при выключенном микрофоне убирает уже звуковой движок, а здесь мы только сообщаем
        // об этом собеседнику: сбой не повод рвать звонок.
        if self.state().muted
            && let Err(error) = self.calls.set_muted(user, true).await
        {
            tracing::warn!("микрофон выключен, но собеседник не узнает: {error:#}");
        }
        self.audio.set_in_call(true);
        self.set_volumes();
        self.publish();
        let deadline = tokio::time::sleep(LINK_TIMEOUT);
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                end = &mut wait => return match end {
                    Ok(Ok(())) => Ok(()),
                    end => Err(halt(end)),
                },
                step = news.recv() => match step {
                    Some(PhoneSignal::Ended { id, reason }) if id == call => {
                        return Err(Halt::They(reason));
                    }
                    Some(_) => {}
                    None => return Err(Halt::Cancelled),
                },
                () = &mut deadline => return Err(anyhow!("Соединение не установилось").into()),
            }
        }
    }

    fn set_volumes(&self) {
        let live = self.live.lock();
        let Some(session) = &live.session else { return };
        let mut mixer = self.audio.mixer();
        for person in session.people.values().filter(|person| !person.me) {
            live.volumes.of(person).for_each(|(ssrc, volume)| mixer.set_volume(ssrc, volume));
        }
    }

    /// Разговор начался или сорвался.
    async fn conclude(
        self: &Arc<Self>,
        outcome: Result<(), Halt>,
        camera: Option<String>,
    ) -> Result<()> {
        self.audio.set_tone(None);
        let name = self.state().channel_name;
        let halt = match outcome {
            Ok(()) => {
                call_trace::forget();
                self.with_direct(|state, direct| {
                    state.status = VoiceStatus::Connected;
                    direct.since = Some(Instant::now());
                    direct.steps = None;
                });
                self.publish();
                if let Some(device) = camera
                    && let Err(error) = self.set_camera_now(Some(device)).await
                {
                    self.notice(true, &tgd_telegram::explain(&error));
                }
                return Ok(());
            }
            Err(halt) => halt,
        };
        let farewell = match &halt {
            Halt::They(_) => None,
            Halt::Failed(_) => Some(HangUp::Lost),
            Halt::NoAnswer | Halt::Unreachable => Some(HangUp::Missed),
            Halt::Cancelled => self.with_direct(|_, direct| direct.farewell).flatten(),
        };
        self.with_direct(|_, direct| direct.farewell = farewell);
        self.leave_now().await;
        let text = match halt {
            Halt::Cancelled => return Ok(()),
            Halt::Failed(error) => {
                return Err(match call_trace::explain() {
                    Some(reason) => error.context(reason),
                    None => error,
                });
            }
            Halt::They(HangUp::Busy) => format!("{name}: занято или вызов отклонён"),
            Halt::They(HangUp::Ended) => format!("{name}: звонок завершён"),
            Halt::They(HangUp::Lost) => format!("{name}: связь не установилась"),
            Halt::They(HangUp::Missed) | Halt::NoAnswer => format!("{name}: никто не ответил"),
            Halt::Unreachable => format!("{name} сейчас не в сети"),
        };
        self.notice(false, &text);
        self.beep();
        Ok(())
    }

    /// Короткие гудки, которые замолкают сами.
    fn beep(self: &Arc<Self>) {
        self.audio.set_tone(Some(Tone::Busy));
        let voice = Arc::downgrade(self);
        tokio::spawn(async move {
            tokio::time::sleep(BUSY_TONE).await;
            if let Some(voice) = voice.upgrade()
                && voice.live.lock().session.is_none()
                && voice.incoming.lock().is_none()
            {
                voice.audio.set_tone(None);
            }
        });
    }

    /// Прощается с Telegram. Вызывается, когда звонок уже убран с экрана.
    pub(super) async fn say_goodbye(&self, direct: Direct) {
        let (Some(call), Some(reason)) = (direct.call, direct.farewell) else { return };
        let Ok(telegram) = self.telegram() else { return };
        let seconds = direct.since.map_or(0, |since| since.elapsed().as_secs() as u32);
        let hang_up = telegram.hang_up(&call, reason, seconds);
        match tokio::time::timeout(HANG_UP_WAIT, hang_up).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::debug!("конец звонка: {error:#}"),
            Err(_) => tracing::debug!("конец звонка: Telegram не ответил"),
        }
    }

    // ---------------------------------------------------------------- новости Telegram

    pub(super) fn on_phone(self: &Arc<Self>, signal: PhoneSignal) {
        match signal {
            PhoneSignal::Incoming { call, user, video, key_hash } => {
                self.on_incoming(Incoming { call, user, video, key_hash });
            }
            PhoneSignal::Data { id, data } => {
                let user = self.live.lock().session.as_ref().map(|session| session.room);
                self.with_direct(|_, direct| {
                    if direct.call.as_ref().is_none_or(|call| call.id != id) {
                        return;
                    }
                    match (&mut direct.early, user) {
                        (Some(early), _) => early.push(data),
                        (None, Some(user)) => drop(self.mail.incoming.send((user, data))),
                        (None, None) => {}
                    }
                });
            }
            PhoneSignal::Ended { id, reason } => {
                if self.stop_ringing(Some(id)).is_some() {
                    return;
                }
                let listened = self.with_direct(|_, direct| match &direct.steps {
                    Some(steps) => steps.send(PhoneSignal::Ended { id, reason }).is_ok(),
                    None => direct.call.as_ref().is_none_or(|call| call.id != id),
                });
                if listened == Some(false) {
                    self.finish(None, reason == HangUp::Lost);
                }
            }
            step => {
                self.with_direct(|_, direct| {
                    if let Some(steps) = &direct.steps {
                        let _ = steps.send(step);
                    }
                });
            }
        }
    }

    /// Разговор закончился не по нашей кнопке.
    pub(super) fn finish(self: &Arc<Self>, farewell: Option<HangUp>, lost: bool) {
        let Some(generation) = self.generation() else { return };
        let voice = self.clone();
        tokio::spawn(async move {
            let _guard = voice.operation.lock().await;
            if voice.generation() != Some(generation) {
                return;
            }
            let name = voice.state().channel_name;
            voice.with_direct(|_, direct| direct.farewell = farewell);
            voice.leave_now().await;
            let what = if lost {
                "связь прервалась"
            } else {
                "звонок завершён"
            };
            voice.notice(lost, &format!("{name}: {what}"));
            voice.beep();
        });
    }

    fn on_incoming(self: &Arc<Self>, incoming: Incoming) {
        if !self.calls_allowed.load(Relaxed) {
            return;
        }
        let id = incoming.call.id;
        {
            let mut ringing = self.incoming.lock();
            // После обрыва связи то же обновление может прийти ещё раз.
            if ringing.as_ref().is_some_and(|known| known.call.id == id) {
                return;
            }
            let talking = self.with_direct(|_, direct| direct.call.as_ref().map(|c| c.id));
            if talking == Some(Some(id)) {
                return;
            }
            // Заняты другим звонком. Отказывать за человека не будем: вызов ещё можно принять
            // на другом его устройстве.
            if ringing.is_some() || talking.is_some() {
                return;
            }
            *ringing = Some(incoming);
        }
        #[cfg(not(target_os = "android"))]
        self.audio.set_tone(Some(Tone::Incoming));
        self.ring_changed();
        let voice = self.clone();
        tokio::spawn(async move {
            let call = voice.incoming.lock().as_ref().map(|incoming| incoming.call.clone());
            if let (Some(call), Ok(telegram)) = (call, voice.telegram())
                && let Err(error) = telegram.phone_received(&call).await
            {
                tracing::debug!("вызов получен: {error:#}");
            }
            tokio::time::sleep(RING_TIMEOUT).await;
            voice.stop_ringing(Some(id));
        });
    }

    /// Замолкает; `id` — только если звонит именно этот звонок.
    pub(super) fn stop_ringing(&self, id: Option<i64>) -> Option<Incoming> {
        let incoming = {
            let mut ringing = self.incoming.lock();
            if id.is_some_and(|id| ringing.as_ref().is_none_or(|known| known.call.id != id)) {
                return None;
            }
            ringing.take()?
        };
        self.audio.set_tone(None);
        self.ring_changed();
        Some(incoming)
    }

    fn ring_changed(&self) {
        let incoming = self.incoming();
        if let Some(bell) = self.bell.get() {
            bell(incoming.clone());
        }
        (self.emit)(AppEvent::IncomingCall(incoming));
    }

    // ---------------------------------------------------------------- новости движка

    pub(super) fn on_signal(&self, user: i64, data: Vec<u8>) {
        let _ = self.mail.outgoing.send((user, data));
    }

    pub(super) fn on_peer_media(&self, user: i64, media: PeerMedia, active: bool) {
        {
            let mut live = self.live.lock();
            let live = &mut *live;
            let Some(session) = live.session.as_mut().filter(|s| s.room == user) else { return };
            // Такая новость приходит уже по установленной связи.
            if let Some(waiter) = session.connected.take() {
                let _ = waiter.send(Ok(()));
            }
            let Some(person) = session.people.get_mut(&user) else { return };
            show(person, media, active);
            if media != PeerMedia::Microphone {
                session.watching.clear();
                self.video.forget(FrameSource::Remote(PEER));
            }
            live.show_people();
        }
        self.publish();
    }

    /// Связь в личном разговоре библиотека восстанавливает сама; мы ждём и показываем это.
    pub(super) fn on_direct_connection(self: &Arc<Self>, state: ConnectionState) {
        let (from, to) = match state {
            ConnectionState::Connected => (VoiceStatus::Reconnecting, VoiceStatus::Connected),
            ConnectionState::Connecting => (VoiceStatus::Connected, VoiceStatus::Reconnecting),
            ConnectionState::Failed | ConnectionState::Closed => {
                let talking = self.with_direct(|_, direct| direct.since.is_some());
                if talking == Some(true) {
                    self.finish(Some(HangUp::Lost), true);
                }
                return;
            }
        };
        let changed = self.with_direct(|voice, _| {
            let changed = voice.status == from;
            if changed {
                voice.status = to;
            }
            changed
        });
        if changed != Some(true) {
            return;
        }
        self.publish();
        if to == VoiceStatus::Reconnecting {
            let (voice, generation) = (self.clone(), self.generation());
            tokio::spawn(async move {
                tokio::time::sleep(LINK_TIMEOUT).await;
                let still = voice.state().status == VoiceStatus::Reconnecting;
                if still && voice.generation() == generation {
                    voice.finish(Some(HangUp::Lost), true);
                }
            });
        }
    }

    // ---------------------------------------------------------------- камера и стрим

    /// Стрим в личном звонке идёт вместо камеры: больше одного видео сразу связь не несёт.
    pub(super) async fn show_direct(
        &self,
        screen: Option<VideoInput>,
        system_audio: Option<String>,
        camera: Option<VideoInput>,
    ) -> Result<()> {
        let (user, _, _) = self.capture_context()?;
        if !matches!(self.state().status, VoiceStatus::Connected | VoiceStatus::Reconnecting) {
            bail!("Подождите, пока человек ответит");
        }
        // Звук стрима подмешивается к микрофону, движку о нём знать незачем.
        let capture = Capture { system_audio: false, camera, screen };
        self.calls.set_capture(user, &capture).await?;
        for (shown, own) in [
            (capture.camera.is_some(), FrameSource::OwnCamera),
            (capture.screen.is_some(), FrameSource::OwnScreen),
        ] {
            if !shown {
                self.video.forget(own);
            }
        }
        let muted = {
            let mut live = self.live.lock();
            live.state.camera = capture.camera.is_some();
            live.state.screen = capture.screen.is_some();
            let muted = live.state.muted;
            if let Some(session) = &mut live.session {
                session.capture = Capture { system_audio: system_audio.is_some(), ..capture };
                session.presenting = session.capture.screen.is_some();
                muted && !session.capture.system_audio
            } else {
                muted
            }
        };
        self.audio.set_system_capture(system_audio);
        self.calls.set_muted(user, muted).await?;
        self.publish();
        Ok(())
    }
}

/// Отмечает, что показывает собеседник.
fn show(person: &mut CallParticipant, media: PeerMedia, active: bool) {
    let video = |endpoint: &str| RemoteVideo {
        endpoint: endpoint.into(),
        paused: false,
        groups: Vec::new(),
        audio_ssrc: None,
    };
    match media {
        PeerMedia::Microphone => person.muted = !active,
        PeerMedia::Camera => {
            person.camera = active.then(|| video(CAMERA));
            if active {
                person.screen = None;
            }
        }
        PeerMedia::Screen => {
            person.screen = active.then(|| video(SCREEN));
            if active {
                person.camera = None;
            }
        }
    }
}

fn halt(end: Result<Result<()>, oneshot::error::RecvError>) -> Halt {
    match end {
        Ok(Err(error)) if error.is::<Cancelled>() => Halt::Cancelled,
        Ok(Err(error)) => Halt::Failed(error),
        Ok(Ok(())) | Err(_) => Halt::Cancelled,
    }
}

fn cancelled(wait: &mut Waiting) -> Option<Halt> {
    match wait.try_recv() {
        Err(oneshot::error::TryRecvError::Empty) => None,
        Err(oneshot::error::TryRecvError::Closed) => Some(Halt::Cancelled),
        Ok(end) => Some(halt(Ok(end))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_sound_joins_the_voice_and_survives_a_muted_microphone() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut blend = Blend::default();
        assert_eq!(blend.voice(at(0), vec![100; FRAME]), [100; FRAME]);
        // Пока микрофон говорит, звук стрима ждёт его кадра.
        assert_eq!(blend.stream(at(5), &[1000, 3000].repeat(FRAME)), None);
        assert_eq!(blend.voice(at(10), vec![100; FRAME]), [2100; FRAME]);
        assert_eq!(blend.voice(at(20), vec![100; FRAME]), [100; FRAME]);
        // Микрофон выключили.
        let alone = blend.stream(at(200), &[500; FRAME * 2]);
        assert_eq!(alone, Some(vec![500; FRAME]));
        // Громкое с громким не перескакивает через край, а отставание не копится.
        blend.voice(at(300), vec![0; FRAME]);
        for _ in 0..50 {
            blend.stream(at(301), &[i16::MAX; FRAME * 2]);
        }
        assert_eq!(blend.stream.len(), Blend::LIMIT);
        assert_eq!(blend.voice(at(310), vec![i16::MAX; FRAME]), [i16::MAX; FRAME]);
    }

    #[test]
    fn the_stream_takes_the_place_of_the_camera() {
        let user = User {
            id: 5,
            name: "Аня".into(),
            username: None,
            seen: Default::default(),
            bot: false,
            avatar: None,
        };
        let mut person = CallParticipant {
            user,
            me: false,
            left: false,
            ssrc: PEER,
            muted: false,
            can_self_unmute: true,
            camera: None,
            screen: None,
        };
        show(&mut person, PeerMedia::Camera, true);
        assert_eq!(present(&person).camera.unwrap().endpoint, CAMERA);
        show(&mut person, PeerMedia::Screen, true);
        assert!(person.camera.is_none() && person.screen.is_some());
        show(&mut person, PeerMedia::Screen, false);
        show(&mut person, PeerMedia::Microphone, false);
        assert!(person.screen.is_none() && person.muted);
    }
}
