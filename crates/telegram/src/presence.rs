//! Кто в сети: и собеседники, и мы сами.

use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use grammers_mtsender::InvocationError;
use grammers_tl_types as tl;
use tgd_shared::{AppEvent, Seen};
use tokio::sync::watch;
use tokio::time::{Instant, sleep, timeout, timeout_at};

use crate::Telegram;

/// Отметку «в сети» Telegram держит пять минут, поэтому продлеваем её с запасом.
const RENEW: Duration = Duration::from_secs(120);
/// Переключиться на миг в другое окно — ещё не уход.
const LEAVE_AFTER: Duration = Duration::from_secs(5);
const SWEEP: Duration = Duration::from_secs(10);

fn local_time() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs() as i64)
}

impl Telegram {
    /// Время по часам Telegram: часы компьютера нередко врут на минуты.
    fn server_time(&self) -> i64 {
        local_time() + self.clock_shift.load(Relaxed)
    }

    async fn learn_time(&self) -> Result<(), InvocationError> {
        let answer = self.client.invoke(&tl::functions::updates::GetState {}).await?;
        let tl::enums::updates::State::State(state) = answer;
        self.clock_shift.store(i64::from(state.date) - local_time(), Relaxed);
        Ok(())
    }

    async fn tell_status(&self, offline: bool) -> Result<(), InvocationError> {
        self.client.invoke(&tl::functions::account::UpdateStatus { offline }).await.map(drop)
    }

    /// Спрашивает, когда человек был в сети: открытому диалогу нужен свежий ответ.
    pub async fn refresh_seen(&self, id: i64) -> Result<Seen> {
        self.look_up(id).await?;
        let seen = self.directory.get(id).seen;
        self.emit(AppEvent::UserStatus { user_id: id, seen });
        Ok(seen)
    }

    fn sweep_online(&self) {
        for (user_id, seen) in self.directory.expire(self.server_time()) {
            self.emit(AppEvent::UserStatus { user_id, seen });
        }
    }
}

/// Пока на приложение смотрят, мы в сети; отвернулись — вышли. В фоне задача спит.
pub(crate) async fn keep(telegram: Weak<Telegram>, mut visible: watch::Receiver<bool>) {
    let mut told: Option<Instant> = None;
    let mut knows_time = false;
    loop {
        let here = *visible.borrow_and_update();
        let Some(strong) = telegram.upgrade() else { return };
        if here {
            if !knows_time {
                knows_time = strong.learn_time().await.is_ok();
            }
            if knows_time {
                strong.sweep_online();
            }
            if told.is_none_or(|at| at.elapsed() >= RENEW) {
                // До входа Telegram откажет — спросим в следующий раз.
                told = strong.tell_status(false).await.is_ok().then(Instant::now);
            }
            drop(strong);
            let _ = timeout(SWEEP, visible.changed()).await;
            continue;
        }
        drop(strong);
        if told.is_some() {
            let back = async {
                while !*visible.borrow_and_update() {
                    if visible.changed().await.is_err() {
                        return;
                    }
                }
            };
            if timeout_at(Instant::now() + LEAVE_AFTER, back).await.is_ok() {
                continue;
            }
            let Some(strong) = telegram.upgrade() else { return };
            if strong.tell_status(true).await.is_ok() {
                told = None;
            } else {
                drop(strong);
                sleep(LEAVE_AFTER).await;
                continue;
            }
        }
        if !*visible.borrow() && visible.changed().await.is_err() {
            return;
        }
    }
}

pub(crate) fn start(telegram: &Arc<Telegram>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(keep(Arc::downgrade(telegram), telegram.visible.subscribe()))
}
