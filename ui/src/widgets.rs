//! Мелкие детали, общие для всех экранов.

use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use tgd_shared::User;

use crate::api;
use crate::state::app;

/// Контуры иконок на сетке 24×24.
#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Mic,
    MicOff,
    Headphones,
    HeadphonesOff,
    Settings,
    Leave,
    Screen,
    ScreenOff,
    Camera,
    CameraOff,
    Chevron,
    Plus,
    Close,
    Back,
    Attach,
    Send,
    Reply,
    Edit,
    Trash,
    Smile,
    Speaker,
    SpeakerOff,
    Download,
    Users,
    Link,
    Puzzle,
    Chat,
    Expand,
    Focus,
    Bell,
    BellOff,
    Archive,
    Folder,
    User,
    Ban,
    Phone,
    Info,
    Lock,
    Keyboard,
    Play,
    Pause,
    Disk,
    Power,
    Call,
}

#[component]
pub fn Glyph(icon: Icon) -> impl IntoView {
    const SLASH: &str = "M4 4l16 16";
    let paths: &[&str] = match icon {
        Icon::Mic => &[
            "M12 3a3 3 0 0 0-3 3v5a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3z",
            "M5 11a7 7 0 0 0 14 0",
            "M12 18v3",
        ],
        Icon::MicOff => &[
            "M12 3a3 3 0 0 0-3 3v5a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3z",
            "M5 11a7 7 0 0 0 14 0",
            "M12 18v3",
            SLASH,
        ],
        Icon::Headphones => &[
            "M4 14v-2a8 8 0 0 1 16 0v2",
            "M4 14h3v6H5a1 1 0 0 1-1-1z",
            "M20 14h-3v6h2a1 1 0 0 0 1-1z",
        ],
        Icon::HeadphonesOff => &[
            "M4 14v-2a8 8 0 0 1 16 0v2",
            "M4 14h3v6H5a1 1 0 0 1-1-1z",
            "M20 14h-3v6h2a1 1 0 0 0 1-1z",
            SLASH,
        ],
        Icon::Settings => &["M4 7h9M17 7h3M4 17h3M11 17h9", "M15 5v4M9 15v4"],
        Icon::Leave => &["M14 4h5v16h-5", "M4 12h10M10 8l4 4-4 4"],
        Icon::Screen => &["M3 5h18v11H3z", "M9 20h6M12 16v4"],
        Icon::ScreenOff => &["M3 5h18v11H3z", "M9 20h6M12 16v4", SLASH],
        Icon::Camera => &["M3 7h12v10H3z", "M15 11l6-3v8l-6-3"],
        Icon::CameraOff => &["M3 7h12v10H3z", "M15 11l6-3v8l-6-3", SLASH],
        Icon::Chevron => &["M7 10l5 5 5-5"],
        Icon::Plus => &["M12 5v14M5 12h14"],
        Icon::Close => &["M6 6l12 12M18 6L6 18"],
        Icon::Back => &["M15 5l-7 7 7 7"],
        Icon::Attach => &[
            "M19 11l-7.5 7.5a4.5 4.5 0 0 1-6.4-6.4L13 4.300a3 3 0 0 1 4.300 4.300L9.500 16.400a1.500 1.500 0 0 1-2.100-2.100L14 7.700",
        ],
        Icon::Send => &["M4 5l16 7-16 7 3-7z", "M7 12h6"],
        Icon::Reply => &["M10 6l-6 6 6 6", "M4 12h9a6 6 0 0 1 6 6"],
        Icon::Edit => &["M5 19l1-4L16 5l3 3L9 18z"],
        Icon::Trash => &["M5 7h14M9 7V4h6v3M7 7l1 13h8l1-13"],
        Icon::Smile => &[
            "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z",
            "M8.500 14a4 4 0 0 0 7 0M9 9.500v.1M15 9.500v.1",
        ],
        Icon::Speaker => {
            &["M4 10v4h4l5 4V6L8 10z", "M16 9a4 4 0 0 1 0 6M18.500 6.500a8 8 0 0 1 0 11"]
        }
        Icon::SpeakerOff => &["M4 10v4h4l5 4V6L8 10z", "M17 9.500l5 5M22 9.500l-5 5"],
        Icon::Download => &["M12 4v11M7 11l5 5 5-5M5 20h14"],
        Icon::Users => &[
            "M9 11a3.500 3.500 0 1 0 0-7 3.500 3.500 0 0 0 0 7z",
            "M3 20a6 6 0 0 1 12 0M16 4.500a3.500 3.500 0 0 1 0 6.500M18 14.500a6 6 0 0 1 3 5.500",
        ],
        Icon::Link => &[
            "M10 14a4 4 0 0 0 6 0l3-3a4 4 0 0 0-6-6l-1 1",
            "M14 10a4 4 0 0 0-6 0l-3 3a4 4 0 0 0 6 6l1-1",
        ],
        Icon::Puzzle => {
            &["M9 5a2 2 0 1 1 4 0v1h5v5h-1a2 2 0 1 0 0 4h1v5H4v-5h1a2 2 0 1 0 0-4H4V6h5z"]
        }
        Icon::Chat => &["M4 5h16v11H10l-5 4v-4H4z"],
        Icon::Expand => &["M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"],
        Icon::Focus => &["M3 5h18v14H3z", "M7 9h10v6H7z"],
        Icon::Bell => &["M6 16V11a6 6 0 0 1 12 0v5l2 2H4z", "M10 21h4"],
        Icon::BellOff => &["M6 16V11a6 6 0 0 1 12 0v5l2 2H4z", "M10 21h4", SLASH],
        Icon::Archive => &["M3 5h18v4H3z", "M5 9v11h14V9M10 13h4"],
        Icon::Folder => &["M3 6h7l2 2h9v11H3z"],
        Icon::User => &["M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8z", "M4 21a8 8 0 0 1 16 0"],
        Icon::Ban => &["M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z", "M5.700 5.700l12.600 12.600"],
        Icon::Phone => &["M7 3h10v18H7z", "M11 18h2"],
        Icon::Info => &["M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z", "M12 11v5M12 8v.1"],
        Icon::Lock => &["M6 11h12v9H6z", "M8.500 11V8a3.500 3.500 0 0 1 7 0v3"],
        Icon::Keyboard => &["M3 6h18v12H3z", "M7 10v.1M11 10v.1M15 10v.1M8 14h8"],
        Icon::Play => &["M8 5l11 7-11 7z"],
        Icon::Pause => &["M9 5v14M15 5v14"],
        Icon::Disk => &["M4 6h16v5H4zM4 13h16v5H4z", "M7.500 8.500v.1M7.500 15.500v.1"],
        Icon::Call => &[
            "M5 4h4l2 5-2.500 1.500a11 11 0 0 0 5 5L15 13l5 2v4a2 2 0 0 1-2 2A16 16 0 0 1 3 6a2 2 0 0 1 2-2z",
        ],
        Icon::Power => &["M12 4v8", "M7 7a7.500 7.500 0 1 0 10 0"],
    };
    view! {
        <svg class="glyph" viewBox="0 0 24 24" aria-hidden="true">
            {paths.iter().map(|path| view! { <path d=*path /> }).collect_view()}
        </svg>
    }
}

/// Кнопка-иконка с подсказкой.
#[component]
pub fn IconButton(
    #[prop(into)] icon: Signal<Icon>,
    #[prop(into)] label: Signal<String>,
    #[prop(optional, into)] class: String,
    #[prop(optional, into)] active: Signal<bool>,
    on_press: impl Fn() + 'static,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class=format!("icon-button {class}")
            class:active=move || active.get()
            title=move || label.get()
            aria-label=move || label.get()
            on:click=move |event| {
                event.stop_propagation();
                on_press();
            }
        >
            {move || view! { <Glyph icon=icon.get() /> }}
        </button>
    }
}

/// Аватар: картинка из Telegram или инициалы на постоянном для этого человека цвете.
#[component]
pub fn Avatar(id: i64, name: String, key: Option<String>) -> impl IntoView {
    let url = RwSignal::new(None::<String>);
    if let Some(key) = key {
        spawn_local(async move {
            // Нет аватара — не беда, останутся инициалы.
            let loaded = api::media_url(&key, "image/jpeg").await.ok();
            url.try_set(loaded);
        });
    }
    let hue = id.unsigned_abs() % 12 * 30;
    view! {
        <span class="avatar" style=format!("--hue:{hue}")>
            {initials(&name)}
            {move || url.get().map(|url| view! { <img src=url alt="" /> })}
        </span>
    }
}

#[component]
pub fn UserAvatar(user: User) -> impl IntoView {
    view! { <Avatar id=user.id name=user.name key=user.avatar /> }
}

pub fn initials(name: &str) -> String {
    let mut words =
        name.split_whitespace().filter_map(|word| word.chars().find(|c| c.is_alphanumeric()));
    let letters: String = words.next().into_iter().chain(words.next()).collect();
    if letters.is_empty() { "?".into() } else { letters.to_uppercase() }
}

#[component]
pub fn Badge(count: i32) -> impl IntoView {
    let text = if count > 99 { "99+".into() } else { count.to_string() };
    (count > 0).then(|| view! { <span class="badge">{text}</span> })
}

/// Сколько непрочитано. Числа можно выключить: тогда видны только обращения лично к вам.
#[component]
pub fn Unread(count: i32, #[prop(optional)] mentions: i32) -> impl IntoView {
    let app = app();
    let counters = Memo::new(move |_| app.settings.with(|s| s.notifications.counters));
    move || view! { <Badge count=if counters.get() { count } else { mentions } /> }
}

#[component]
pub fn Toggle(
    #[prop(into)] label: String,
    #[prop(optional, into)] hint: String,
    #[prop(into)] value: Signal<bool>,
    on_change: impl Fn(bool) + 'static,
) -> impl IntoView {
    view! {
        <label class="row">
            <span class="row-text">
                {label}
                {(!hint.is_empty()).then(|| view! { <small>{hint}</small> })}
            </span>
            <input
                type="checkbox"
                class="switch"
                prop:checked=move || value.get()
                on:change=move |event| on_change(event_target_checked(&event))
            />
        </label>
    }
}

/// Выбор одного из списка.
#[component]
pub fn Choice<T>(
    #[prop(into)] label: String,
    #[prop(optional, into)] hint: String,
    options: Vec<(T, String)>,
    #[prop(into)] value: Signal<T>,
    on_change: impl Fn(T) + 'static,
) -> impl IntoView
where
    T: Copy + PartialEq + Send + Sync + 'static,
{
    let choices: Vec<T> = options.iter().map(|(choice, _)| *choice).collect();
    view! {
        <label class="row">
            <span class="row-text">
                {label}
                {(!hint.is_empty()).then(|| view! { <small>{hint}</small> })}
            </span>
            <select on:change=move |event| {
                let index = event_target_value(&event).parse::<usize>().ok();
                if let Some(choice) = index.and_then(|index| choices.get(index)) {
                    on_change(*choice);
                }
            }>
                {options.into_iter().enumerate().map(|(index, (choice, name))| view! {
                    <option value=index.to_string() prop:selected=move || value.get() == choice>{name}</option>
                }).collect_view()}
            </select>
        </label>
    }
}

/// Варианты срока; нынешний, даже необычный, в списке есть всегда. Ноль — «никогда», он в конце.
pub fn terms(known: &[i32], now: i32, name: fn(i32) -> String) -> Vec<(i32, String)> {
    let mut all = known.to_vec();
    if !all.contains(&now) {
        all.push(now);
    }
    all.sort_by_key(|term| if *term == 0 { i32::MAX } else { *term });
    all.into_iter().map(|term| (term, name(term))).collect()
}

/// Срок словами: неделями, месяцами и годами, когда это ровный срок.
pub fn days(days: i32) -> String {
    let count = |n: i32, forms: [&str; 3]| format!("{n} {}", plural(n, forms));
    match days {
        0 => "Никогда".into(),
        7 => "Неделя".into(),
        30 | 31 => "Месяц".into(),
        365 | 366 => "Год".into(),
        548 => "18 месяцев".into(),
        730 | 731 => "2 года".into(),
        n if n % 30 == 0 => count(n / 30, ["месяц", "месяца", "месяцев"]),
        n if n % 7 == 0 && n < 30 => count(n / 7, ["неделя", "недели", "недель"]),
        n => count(n, ["день", "дня", "дней"]),
    }
}

pub fn plural(n: i32, [one, few, many]: [&str; 3]) -> &str {
    match (n % 100, n % 10) {
        (11..=14, _) => many,
        (_, 1) => one,
        (_, 2..=4) => few,
        _ => many,
    }
}

#[component]
pub fn Slider(
    #[prop(into)] label: String,
    #[prop(into)] value: Signal<f32>,
    min: f32,
    max: f32,
    step: f32,
    format: fn(f32) -> String,
    on_change: impl Fn(f32) + 'static,
) -> impl IntoView {
    view! {
        <label class="slider">
            <span>{label}</span>
            <output>{move || format(value.get())}</output>
            <input
                type="range"
                min=min
                max=max
                step=step
                style=move || fill(value.get(), min, max)
                prop:value=move || value.get().to_string()
                on:input=move |event| {
                    if let Ok(value) = event_target_value(&event).parse() {
                        on_change(value);
                    }
                }
            />
        </label>
    }
}

/// Насколько закрашена полоса ползунка.
pub fn fill(value: f32, min: f32, max: f32) -> String {
    format!("--fill:{:.1}%", ((value - min) / (max - min)).clamp(0.0, 1.0) * 100.0)
}

pub fn percent(value: f32) -> String {
    format!("{:.0} %", value * 100.0)
}

pub fn decibels(value: f32) -> String {
    format!("{value:+.0} дБ")
}

/// Всплывающее меню: закрывается кликом мимо и клавишей Esc.
#[component]
pub fn Popover(
    open: RwSignal<bool>,
    #[prop(optional, into)] class: String,
    children: ChildrenFn,
) -> impl IntoView {
    let app = app();
    let children = StoredValue::new(children);
    Effect::new(move |_| {
        if open.get() {
            app.menu.set(Some(open));
        } else if app.menu.get_untracked() == Some(open) {
            app.menu.set(None);
        }
    });
    on_cleanup(move || {
        if app.menu.try_get_untracked().flatten() == Some(open) {
            app.menu.try_set(None);
        }
    });
    view! {
        <Show when=move || open.get()>
            <div class="popover-back" on:click=move |event| {
                event.stop_propagation();
                open.set(false);
            }></div>
            <div
                class=format!("popover {class}")
                tabindex="-1"
                on:click=|event| event.stop_propagation()
            >
                {children.with_value(|children| children())}
            </div>
        </Show>
    }
}

#[component]
pub fn Toasts() -> impl IntoView {
    let app = app();
    view! {
        <div class="toasts" role="status">
            <For each=move || app.toasts.get() key=|toast| toast.id let:toast>
                <button
                    type="button"
                    class="toast"
                    class:error=toast.error
                    title="Скрыть"
                    on:click=move |_| app.toasts.update(|t| t.retain(|other| other.id != toast.id))
                >
                    {toast.text.clone()}
                </button>
            </For>
        </div>
    }
}

/// Видео участника; `key` — endpoint или собственный поток.
#[component]
pub fn Video(key: String) -> impl IntoView {
    let canvas = NodeRef::<html::Canvas>::new();
    Effect::new(move |_| {
        if let Some(canvas) = canvas.get() {
            let stop = StoredValue::new_local(api::play_video(&canvas, &key));
            on_cleanup(move || {
                stop.with_value(|stop| {
                    let _ = stop.call0(&wasm_bindgen::JsValue::NULL);
                });
            });
        }
    });
    view! { <canvas node_ref=canvas></canvas> }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_read_naturally() {
        let names = [0, 1, 3, 7, 14, 30, 90, 180, 365, 400, 21].map(days);
        let expected = [
            "Никогда",
            "1 день",
            "3 дня",
            "Неделя",
            "2 недели",
            "Месяц",
            "3 месяца",
            "6 месяцев",
            "Год",
            "400 дней",
            "3 недели",
        ];
        assert_eq!(names, expected);
        let list: Vec<i32> = terms(&[1, 7, 0], 3, days).into_iter().map(|(term, _)| term).collect();
        assert_eq!(list, [1, 3, 7, 0]);
    }

    #[test]
    fn initials_cope_with_odd_names() {
        assert_eq!(initials("иван петров сидоров"), "ИП");
        assert_eq!(initials("🔥 rust"), "R");
        assert_eq!(initials("🔥"), "?");
        assert_eq!(initials(""), "?");
    }
}
