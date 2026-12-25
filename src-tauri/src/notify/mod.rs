//! Уведомления о сообщениях.
//!
//! О каждом чате — одно уведомление с последними сообщениями. Все решения принимает одна
//! задача по очереди: иначе «прочитано» могло бы обогнать само сообщение.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Weak};
use std::time::Duration;

use parking_lot::Mutex;
use serde::Serialize;
use tgd_shared::{AppEvent, AuthState, IncomingCall, Message};
use tokio::sync::{mpsc, watch};

use crate::core::Core;

#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(target_os = "android", path = "android.rs")]
mod platform;

#[cfg(target_os = "android")]
pub use platform::open_settings;
pub use platform::{allow_background, background_allowed};

/// Чат и, если это группа с темами, тема.
pub type Place = (i64, Option<i32>);

/// Сколько последних сообщений помещается в уведомление.
const LINES: usize = 6;
const AVATAR_WAIT: Duration = Duration::from_secs(3);
/// Звонок ждать не может: без фото он всё равно понятен.
const RING_AVATAR_WAIT: Duration = Duration::from_millis(700);
const SETTLE: Duration = Duration::from_millis(150);
const GENERAL_TOPIC: i32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Line {
    pub id: i32,
    pub author: String,
    pub text: String,
    pub date: i64,
    pub avatar: Option<PathBuf>,
}

/// Готовое уведомление об одном чате.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Card {
    pub chat: i64,
    pub topic: Option<i32>,
    pub title: String,
    pub group: bool,
    pub lines: Vec<Line>,
    pub avatar: Option<PathBuf>,
    /// Без звука: так просил автор или настройки.
    pub quiet: bool,
}

impl Card {
    pub fn place(&self) -> Place {
        (self.chat, self.topic)
    }

    /// Текст для систем, которые не умеют показывать переписку.
    #[cfg(not(target_os = "android"))]
    pub fn body(&self) -> String {
        let line = |line: &Line| match self.group {
            true => format!("{}: {}", line.author, line.text),
            false => line.text.clone(),
        };
        self.lines.iter().map(line).collect::<Vec<_>>().join("\n")
    }
}

/// Входящий звонок, каким его показывает система.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Ring {
    pub user: i64,
    pub name: String,
    pub video: bool,
    pub avatar: Option<PathBuf>,
}

impl Ring {
    #[cfg(not(target_os = "android"))]
    fn body(&self) -> &'static str {
        if self.video { "Звонит вам с видео" } else { "Звонит вам" }
    }
}

enum Job {
    Message(Box<Message>),
    Read {
        place: Place,
        up_to: i32,
    },
    Deleted {
        chat: Option<i64>,
        ids: Vec<i32>,
    },
    /// Смахнули, не читая: в следующем уведомлении этих строк уже не будет.
    #[cfg(target_os = "android")]
    Dismissed(Place),
    Settings,
}

#[derive(Default)]
pub struct Notifier {
    jobs: Mutex<Option<mpsc::UnboundedSender<Job>>>,
    viewing: Mutex<Option<Place>>,
    visible: AtomicBool,
    requested: Mutex<Option<Place>>,
    ringing: watch::Sender<Option<IncomingCall>>,
}

fn place((chat, topic): Place) -> Place {
    // Тема «General» и группа без тем — одно и то же место.
    (chat, topic.filter(|topic| *topic != GENERAL_TOPIC))
}

impl Notifier {
    pub fn start(&self, core: &Arc<Core>) {
        let (sender, jobs) = mpsc::unbounded_channel();
        *self.jobs.lock() = Some(sender);
        tauri::async_runtime::spawn(work(Arc::downgrade(core), jobs));
        tauri::async_runtime::spawn(ring(Arc::downgrade(core), self.ringing.subscribe()));
        platform::start(core);
    }

    /// Нам звонят; `None` — уже нет.
    pub fn ring(&self, call: Option<IncomingCall>) {
        self.ringing.send_replace(call);
    }

    fn push(&self, job: Job) {
        if let Some(jobs) = &*self.jobs.lock() {
            let _ = jobs.send(job);
        }
    }

    /// Смотрит, что приходит из Telegram.
    pub fn observe(&self, event: &AppEvent) {
        match event {
            AppEvent::NewMessage(message)
                if !message.outgoing
                    && (!message.service || message.pins || message.missed_call) =>
            {
                self.push(Job::Message(Box::new(message.clone())));
            }
            AppEvent::MessagesDeleted { chat_id, ids } => {
                self.push(Job::Deleted { chat: *chat_id, ids: ids.clone() });
            }
            AppEvent::Read { chat_id, topic_id, up_to, .. } => {
                self.read((*chat_id, *topic_id), *up_to);
            }
            _ => {}
        }
    }

    pub fn read(&self, chat: Place, up_to: i32) {
        self.push(Job::Read { place: place(chat), up_to });
    }

    #[cfg(target_os = "android")]
    pub fn dismissed(&self, chat: Place) {
        self.push(Job::Dismissed(place(chat)));
    }

    /// Поменяли настройки либо вошли или вышли.
    pub fn settings_changed(&self) {
        self.push(Job::Settings);
    }

    pub fn set_viewing(&self, chat: Option<Place>) {
        *self.viewing.lock() = chat.map(place);
    }

    pub fn set_visible(&self, visible: bool) {
        self.visible.store(visible, Relaxed);
    }

    pub fn is_visible(&self) -> bool {
        self.visible.load(Relaxed)
    }

    fn is_seen(&self, chat: Place) -> bool {
        self.visible.load(Relaxed) && *self.viewing.lock() == Some(chat)
    }

    pub fn take_requested(&self) -> Option<Place> {
        self.requested.lock().take()
    }
}

/// Нажали на уведомление. Интерфейс либо услышит событие, либо спросит сам, когда загрузится.
pub fn open(core: &Core, chat: Place) {
    *core.notifier.requested.lock() = Some(chat);
    core.emit(AppEvent::OpenChat { chat_id: chat.0, topic_id: chat.1 });
}

/// «Прочитано» прямо из уведомления. В Windows такой кнопки у нас пока нет.
#[cfg(not(windows))]
pub async fn mark_read(core: &Core, chat: Place, up_to: i32) {
    core.notifier.read(chat, up_to);
    let answer = match core.telegram() {
        Ok(telegram) => telegram.mark_read(chat.0, chat.1, up_to).await,
        Err(error) => Err(error),
    };
    match answer {
        Ok(()) => {
            core.emit(AppEvent::Read { chat_id: chat.0, topic_id: chat.1, up_to, unread: 0 });
        }
        Err(error) => tracing::warn!("прочитано из уведомления: {error:#}"),
    }
}

/// Показывает входящий звонок. Идёт отдельно от сообщений, чтобы не ждать их.
async fn ring(core: Weak<Core>, mut calls: watch::Receiver<Option<IncomingCall>>) {
    while calls.changed().await.is_ok() {
        let call = calls.borrow_and_update().clone();
        let Some(core) = core.upgrade() else { return };
        // Окно на компьютере, если оно перед глазами, покажет звонок само. А на телефоне
        // вместе с уведомлением играет и мелодия.
        let call = call.filter(|_| cfg!(target_os = "android") || !core.notifier.is_visible());
        let ring = match call {
            Some(call) => Some(describe(&core, call).await),
            None => None,
        };
        // Пока грузилось фото, звонок мог закончиться.
        if calls.has_changed().unwrap_or(false) {
            continue;
        }
        if let Err(error) = platform::ring(ring.as_ref()).await {
            tracing::warn!("уведомление о звонке: {error:#}");
        }
    }
}

async fn describe(core: &Core, call: IncomingCall) -> Ring {
    let IncomingCall { user, video } = call;
    if !core.store.settings().notifications.names {
        return Ring {
            user: user.id, name: "Входящий звонок".into(), video, avatar: None
        };
    }
    let avatar = async { core.telegram().ok()?.avatar_file(user.id).await };
    let avatar = tokio::time::timeout(RING_AVATAR_WAIT, avatar).await.ok().flatten();
    Ring { user: user.id, name: user.name, video, avatar }
}

/// Кнопка в уведомлении о звонке. Экран разговора интерфейс откроет сам.
#[cfg(not(target_os = "android"))]
fn pressed(core: &Arc<Core>, answer: bool) {
    let core = core.clone();
    tauri::async_runtime::spawn(async move {
        if !answer {
            core.voice.decline().await;
        } else if let Err(error) = core.voice.answer(None).await {
            core.notice(true, tgd_telegram::explain(&error));
        }
    });
}

async fn work(core: Weak<Core>, mut jobs: mpsc::UnboundedReceiver<Job>) {
    let mut desk = Desk::default();
    while let Some(job) = jobs.recv().await {
        // После обрыва связи новости приходят пачкой, и «прочитано» в ней — рядом с самим
        // сообщением. Разбираем её всю, а показываем один раз то, что осталось.
        if matches!(job, Job::Message(_)) {
            tokio::time::sleep(SETTLE).await;
        }
        let Some(core) = core.upgrade() else { return };
        desk.take(&core, job).await;
        while let Ok(job) = jobs.try_recv() {
            desk.take(&core, job).await;
        }
        desk.show().await;
    }
}

/// Уведомления, которые сейчас перед человеком.
#[derive(Default)]
struct Desk {
    cards: HashMap<Place, Card>,
    /// Что надо показать заново и стоит ли при этом звучать.
    changed: Vec<(Place, bool)>,
    /// До какого сообщения чат прочитан.
    seen: HashMap<Place, i32>,
}

impl Desk {
    async fn take(&mut self, core: &Arc<Core>, job: Job) {
        match job {
            Job::Message(message) => {
                let place = place((message.chat_id, message.topic_id));
                if !self.is_read(place, message.id) {
                    announce(core, self, *message).await;
                }
            }
            Job::Read { place, up_to } => {
                let seen = self.seen.entry(place).or_default();
                *seen = up_to.max(*seen);
                self.forget(|card, line| card.place() == place && line.id <= up_to);
            }
            Job::Deleted { chat, ids } => {
                self.forget(|card, line| {
                    // У лички и простых групп номера сообщений общие, поэтому чат не указан.
                    let here =
                        chat.map_or(card.chat > -1_000_000_000_000, |chat| card.chat == chat);
                    here && ids.contains(&line.id)
                });
            }
            #[cfg(target_os = "android")]
            Job::Dismissed(place) => drop(self.cards.remove(&place)),
            Job::Settings => {
                let settings = core.store.settings().notifications;
                let ready = matches!(core.auth(), AuthState::Ready { .. });
                let connecting = matches!(core.auth(), AuthState::Connecting);
                if !settings.enabled || !(ready || connecting) {
                    self.forget(|_, _| true);
                    self.seen.clear();
                }
                // Переподключение — не выход: службу из-за него не трогаем.
                if !connecting {
                    let stay = ready && settings.enabled && settings.background;
                    platform::stay_connected(stay, ready && settings.enabled).await;
                }
            }
        }
    }
}

impl Desk {
    fn is_read(&self, place: Place, id: i32) -> bool {
        self.seen.get(&place).is_some_and(|seen| id <= *seen)
    }

    fn add(&mut self, place: Place, line: Line) {
        let Some(card) = self.cards.get_mut(&place) else { return };
        card.lines.retain(|known| known.id != line.id);
        card.lines.push(line);
        // Пропущенное может прийти позже нового.
        card.lines.sort_by_key(|line| line.id);
        let extra = card.lines.len().saturating_sub(LINES);
        card.lines.drain(..extra);
        self.change(place, true);
    }

    fn change(&mut self, place: Place, alert: bool) {
        let before = self.changed.iter().position(|(known, _)| *known == place);
        let alert = before.is_some_and(|index| self.changed.remove(index).1) || alert;
        self.changed.push((place, alert));
    }

    /// Убирает строки из уведомлений.
    fn forget(&mut self, gone: impl Fn(&Card, &Line) -> bool) {
        let mut thinner = Vec::new();
        for (place, card) in &mut self.cards {
            let kept: Vec<Line> =
                card.lines.iter().filter(|line| !gone(card, line)).cloned().collect();
            if kept.len() != card.lines.len() {
                card.lines = kept;
                thinner.push(*place);
            }
        }
        for place in thinner {
            self.change(place, false);
        }
    }

    async fn show(&mut self) {
        for (place, alert) in std::mem::take(&mut self.changed) {
            let answer = match self.cards.get(&place) {
                Some(card) if !card.lines.is_empty() => platform::show(card, alert).await,
                _ => {
                    self.cards.remove(&place);
                    platform::hide(place).await
                }
            };
            if let Err(error) = answer {
                tracing::warn!("уведомление: {error:#}");
            }
        }
    }
}

async fn announce(core: &Arc<Core>, desk: &mut Desk, message: Message) {
    let settings = core.store.settings().notifications;
    let place = place((message.chat_id, message.topic_id));
    let Ok(telegram) = core.telegram() else { return };
    if !settings.enabled || core.notifier.is_seen(place) || (message.pins && !settings.pinned) {
        return;
    }
    let Some(attention) = telegram.attention(&message).await else { return };
    let avatar = |id| {
        let telegram = telegram.clone();
        async move { tokio::time::timeout(AVATAR_WAIT, telegram.avatar_file(id)).await.ok().flatten() }
    };
    let group = message.chat_id < 0;
    let card = desk.cards.entry(place).or_insert_with(|| Card {
        chat: place.0,
        topic: place.1,
        title: String::new(),
        group,
        lines: Vec::new(),
        avatar: None,
        quiet: false,
    });
    card.title = match settings.names {
        true => telegram.chat_title(place.0, place.1),
        false => "TgDisco".into(),
    };
    if !settings.names {
        card.avatar = None;
    } else if card.avatar.is_none() {
        card.avatar = avatar(place.0).await;
    }
    card.quiet = !attention.sound || !settings.sound;
    let line = Line {
        id: message.id,
        author: match settings.names {
            true => message.author.name.clone(),
            false => "Сообщение".into(),
        },
        // Без имени и текст показывать незачем: по нему легко узнать автора.
        text: match settings.preview && settings.names && attention.preview {
            true => tgd_telegram::preview(&message),
            false => "Новое сообщение".into(),
        },
        date: message.date,
        avatar: match group {
            true if settings.names => avatar(message.author.id).await,
            _ => card.avatar.clone(),
        },
    };
    desk.add(place, line);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(group: bool) -> Card {
        let line = |id, author: &str, text: &str| Line {
            id,
            author: author.into(),
            text: text.into(),
            date: 0,
            avatar: None,
        };
        Card {
            chat: -5,
            topic: None,
            title: "Друзья".into(),
            group,
            lines: vec![line(1, "Аня", "привет"), line(2, "Боря", "как дела?")],
            avatar: None,
            quiet: true,
        }
    }

    fn line(id: i32) -> Line {
        Line { id, author: "Аня".into(), text: id.to_string(), date: 0, avatar: None }
    }

    #[test]
    fn a_burst_becomes_one_alert_without_what_was_read_elsewhere() {
        let mut desk = Desk::default();
        let place = (-5, None);
        desk.cards.insert(place, Card { lines: Vec::new(), ..card(true) });
        for id in [12, 10, 11, 12] {
            desk.add(place, line(id));
        }
        desk.forget(|card, line| card.place() == place && line.id <= 10);
        assert_eq!(desk.changed, [(place, true)], "звук один на всю пачку");
        let ids: Vec<_> = desk.cards[&place].lines.iter().map(|line| line.id).collect();
        assert_eq!(ids, [11, 12]);
        desk.seen.insert(place, 12);
        assert!(desk.is_read(place, 12) && !desk.is_read(place, 13));
        assert!(!desk.is_read((-6, None), 1));
    }

    #[test]
    fn authors_are_named_only_in_groups() {
        assert_eq!(card(true).body(), "Аня: привет\nБоря: как дела?");
        assert_eq!(card(false).body(), "привет\nкак дела?");
    }

    #[test]
    fn only_the_open_chat_in_a_visible_window_is_seen() {
        let notifier = Notifier::default();
        notifier.set_viewing(Some((-5, Some(GENERAL_TOPIC))));
        assert!(!notifier.is_seen((-5, None)), "окно свёрнуто");
        notifier.set_visible(true);
        assert!(notifier.is_seen((-5, None)));
        assert!(!notifier.is_seen((-5, Some(7))), "открыта другая тема");
        notifier.set_viewing(None);
        assert!(!notifier.is_seen((-5, None)));
    }
}
