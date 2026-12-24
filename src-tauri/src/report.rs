//! Журнал сбоев на устройстве и текст отчёта о проблеме.
//!
//! Сам журнал никуда не отправляется: отчёт показывается пользователю, и отправляет его он.
//! Issues публичные, поэтому личное вырезается ещё до записи на диск.

use std::fmt::Write as _;
use std::fs::File;
use std::io::Write as _;
use std::path::Path;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use regex::{Captures, Regex};
use tgd_shared::Settings;
use tracing::{Event, Level, Subscriber, field::Field};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;

/// Это же имя использует `CrashLog.kt`.
const FILE: &str = "journal.log";
const STARTED: &str = "— запуск";
/// С этого слова начинаются записи о падениях — и здесь, и в `CrashLog.kt`.
const CRASH: &str = "СБОЙ";
/// Сколько журнала переживает перезапуск и сколько можно дописать за один запуск.
const KEEP: usize = 64 * 1024;
const PER_RUN: usize = 512 * 1024;
const LINES_IN_REPORT: usize = 60;

struct Journal {
    file: File,
    written: usize,
    began: Instant,
}

static JOURNAL: Mutex<Option<Journal>> = Mutex::new(None);

/// Начинает запись нового запуска. Возвращает `true`, если предыдущий закончился сбоем.
pub fn open(folder: &Path) -> bool {
    let path = folder.join(FILE);
    let old = std::fs::read(&path).unwrap_or_default();
    let old = String::from_utf8_lossy(&old);
    let kept = tail(&old, KEEP);
    let crashed = last_run_crashed(kept);
    if let Err(error) = start(&path, kept) {
        tracing::warn!("журнал: {error:#}");
    }
    crashed
}

fn start(path: &Path, kept: &str) -> anyhow::Result<()> {
    crate::store::write_private(path, kept.as_bytes())?;
    let file = File::options().append(true).open(path)?;
    *JOURNAL.lock() = Some(Journal { file, written: 0, began: Instant::now() });
    append(&format!("{STARTED} {} —", env!("CARGO_PKG_VERSION")));
    Ok(())
}

fn tail(text: &str, limit: usize) -> &str {
    if text.len() <= limit {
        return text;
    }
    let from = text.len() - limit;
    // Байт перевода строки не встречается внутри букв UTF-8, поэтому граница всегда целая.
    let line = text.as_bytes()[from..].iter().position(|byte| *byte == b'\n');
    line.map_or("", |at| &text[from + at + 1..])
}

fn last_run_crashed(journal: &str) -> bool {
    journal
        .lines()
        .rev()
        .take_while(|line| !line.contains(STARTED))
        .any(|line| line.contains(CRASH))
}

fn append(line: &str) {
    // Сюда приходит и обработчик паники: ждать бесконечно ему нельзя.
    let Some(mut journal) = JOURNAL.try_lock_for(Duration::from_millis(200)) else { return };
    let Some(journal) = journal.as_mut() else { return };
    let line = format!("[{} с] {}\n", journal.began.elapsed().as_secs(), scrub(line));
    if journal.written + line.len() <= PER_RUN && journal.file.write_all(line.as_bytes()).is_ok() {
        journal.written += line.len();
    }
}

/// Прячет то, что может указать на человека или дать доступ: ссылки, имена и тексты в кавычках,
/// ники, телефоны, номера чатов, ключи и имя учётной записи в путях.
pub fn scrub(text: &str) -> String {
    static RULES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r#"(?P<link>\w+://\S+|\bt\.me/\S+)"#,
            r#"|(?P<quoted>«[^»]*»|"[^"]*"|“[^”]*”)"#,
            r#"|(?P<nick>\S*@\S+)"#,
            r#"|(?P<phone>\+\d[\d ()-]{6,}\d)"#,
            r#"|(?P<token>[A-Za-z0-9_+=-]{20,})"#,
            r#"|(?P<number>\d{5,})"#,
        ))
        .expect("правила проверены тестом")
    });
    static HOME: LazyLock<Option<String>> = LazyLock::new(|| {
        ["HOME", "USERPROFILE"]
            .into_iter()
            .find_map(|name| std::env::var(name).ok())
            .filter(|home| home.len() > 3)
    });
    let text = match &*HOME {
        Some(home) => text.replace(home.as_str(), "~"),
        None => text.to_owned(),
    };
    let text = RULES.replace_all(&text, |found: &Captures| {
        if found.name("link").is_some() {
            "<ссылка>".to_owned()
        } else if found.name("quoted").is_some() {
            "«…»".to_owned()
        } else if found.name("nick").is_some() {
            "<ник>".to_owned()
        } else if let Some(token) = found.name("token")
            && !token.as_str().contains(|c: char| c.is_ascii_digit())
        {
            // Длинные слова без цифр — это имена функций и ошибок, они нужны.
            token.as_str().to_owned()
        } else {
            "<скрыто>".to_owned()
        }
    });
    text.into_owned()
}

/// Предупреждения и ошибки самого TgDisco. Чужие библиотеки в журнал не попадают:
/// что они пишут, мы не контролируем.
pub struct ToJournal;

impl<S: Subscriber> Layer<S> for ToJournal {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let meta = event.metadata();
        // Так сюда приходят записи библиотек, которые пишут через `log`.
        if meta.target() == "log" {
            let (mut from, mut text) = (String::new(), String::new());
            event.record(&mut |field: &Field, value: &dyn std::fmt::Debug| match field.name() {
                "log.target" => from = format!("{value:?}"),
                "message" => text = format!("{value:?}"),
                _ => {}
            });
            if from.trim_matches('"').starts_with("ntgcalls") {
                crate::call_trace::line(&text);
            }
            return;
        }
        if *meta.level() > Level::WARN || !meta.target().starts_with("tgd") {
            return;
        }
        let mut text = String::new();
        event.record(&mut |field: &Field, value: &dyn std::fmt::Debug| {
            if field.name() == "message" {
                let _ = write!(text, "{value:?}");
            }
        });
        append(&format!("{} {}: {}", meta.level(), meta.target(), text.replace('\n', " ")));
    }
}

pub fn watch_panics() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        append(&format!("{CRASH}: {}", info.to_string().replace('\n', " ")));
        previous(info);
    }));
}

/// Технические данные для отчёта; свежие записи сверху, чтобы при обрезке терялись старые.
pub fn compose(folder: &Path, settings: &Settings) -> String {
    let plugins: Vec<_> = settings.plugins.keys().map(String::as_str).collect();
    let mut text = format!(
        "TgDisco {} ({}, {})\nСистема: {}\nWebView: {}\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::ARCH,
        if cfg!(debug_assertions) { "отладочная" } else { "релиз" },
        system(),
        tauri::webview_version().unwrap_or_else(|_| "неизвестно".into()),
    );
    let _ = writeln!(
        text,
        "Шумодав: {:?}, эхоподавление: {}, рация: {}, оверлей: {}",
        settings.audio.processing.noise,
        yes(settings.audio.processing.echo_cancellation),
        yes(settings.audio.push_to_talk),
        yes(settings.overlay.enabled),
    );
    let plugins = if plugins.is_empty() { "нет".to_owned() } else { plugins.join(", ") };
    let _ = writeln!(text, "Плагины: {plugins}\n\nЖурнал, новое сверху:");
    let journal = std::fs::read(folder.join(FILE)).unwrap_or_default();
    // Строки из Kotlin вырезку ещё не проходили.
    let journal = scrub(&String::from_utf8_lossy(&journal));
    for line in journal.lines().rev().take(LINES_IN_REPORT) {
        let _ = writeln!(text, "{line}");
    }
    text
}

fn yes(on: bool) -> &'static str {
    if on { "да" } else { "нет" }
}

#[cfg(target_os = "linux")]
fn system() -> String {
    let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let name = release
        .lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME="))
        .map_or("Linux", |name| name.trim_matches('"'));
    let variable = |name| std::env::var(name).unwrap_or_else(|_| "?".into());
    format!("{name}, {}, {}", variable("XDG_CURRENT_DESKTOP"), variable("XDG_SESSION_TYPE"))
}

#[cfg(windows)]
fn system() -> String {
    format!("Windows {}", windows_version::OsVersion::current().build)
}

#[cfg(target_os = "android")]
fn system() -> String {
    let property = |name: &str| {
        std::process::Command::new("getprop")
            .arg(name)
            .output()
            .ok()
            .and_then(|output| String::from_utf8(output.stdout).ok())
            .map_or("?".into(), |value| value.trim().to_owned())
    };
    format!(
        "Android {}, {} {}",
        property("ro.build.version.release"),
        property("ro.product.manufacturer"),
        property("ro.product.model")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_log_reaches_the_call_trace() {
        use tracing_subscriber::prelude::*;
        tracing_subscriber::registry().with(ToJournal).init();
        crate::call_trace::begin();
        crate::call_trace::server("{}");
        log::info!(target: "ntgcalls::webrtc", "connection.cc:1652 x: Sent STUN BINDING request");
        assert_eq!(crate::call_trace::sent(), 1);
        crate::call_trace::forget();
    }

    #[test]
    fn personal_data_is_hidden() {
        for (text, clean) in [
            ("комната «Вечер у Кости»: нет прав", "комната «…»: нет прав"),
            ("вход https://t.me/+AbCd123 не удался", "вход <ссылка> не удался"),
            ("t.me/joinchat/abc закрыт", "<ссылка> закрыт"),
            ("номер +7 999 123-45-67 занят", "номер <скрыто> занят"),
            ("чат -1001234567890 не найден", "чат -<скрыто> не найден"),
            ("код 48213 неверный", "код <скрыто> неверный"),
            ("hash 0123456789abcdef0123456789abcdef", "hash <скрыто>"),
            ("пользователь @kostya_1 вышел", "пользователь <ник> вышел"),
            (r#"message: "привет, это я""#, "message: «…»"),
        ] {
            assert_eq!(scrub(text), clean);
        }
    }

    #[test]
    fn useful_details_survive() {
        for text in [
            "rpc error 400: CHAT_ADMIN_REQUIRED caused by phone.createGroupCall",
            "panicked at src-tauri/src/voice.rs:301:17: index out of bounds: the len is 3",
            "at app.tgdisco.CallService.onStartCommand(CallService.kt:199)",
            "ForegroundServiceDidNotStartInTimeException",
        ] {
            assert_eq!(scrub(text), text);
        }
    }

    #[test]
    fn only_the_last_run_counts_as_crashed() {
        assert!(last_run_crashed("[0 с] — запуск 0.1.0 —\n[5 с] СБОЙ: panicked\n"));
        assert!(!last_run_crashed("[5 с] СБОЙ: panicked\n[0 с] — запуск 0.1.0 —\n[1 с] WARN x\n"));
        assert!(!last_run_crashed(""));
    }

    #[test]
    fn tail_starts_from_a_whole_line() {
        assert_eq!(tail("первая\nвторая\nтретья\n", 20), "третья\n");
        assert_eq!(tail("коротко\n", 100), "коротко\n");
    }
}
