use std::time::Duration;

use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{Value, json};
use tgd_shared::{
    Attachment, AttachmentKind, EntityKind, Message, PluginInfo, Span, User, split_spans,
};
use wasm_bindgen::JsCast;
use web_sys::{KeyboardEvent, MouseEvent};

use crate::api::{self, PickedFile};
use crate::state::{App, Dialog, History, OpenChat, Place, Screen, app};
use crate::widgets::{Glyph, Icon, IconButton, Popover, UserAvatar};

const QUICK_REACTIONS: [&str; 8] = ["👍", "❤", "🔥", "😁", "😢", "🎉", "🤔", "👎"];
const MAX_FILE: u32 = 200 * 1024 * 1024;

/// Правая часть окна: чат, сцена голосового канала или приглашение что-нибудь выбрать.
#[component]
pub fn Main() -> impl IntoView {
    let app = app();
    let screen = Memo::new(move |_| app.screen.get());
    view! {
        <section class="main">
            {move || match screen.get() {
                Screen::Chat(chat) => view! { <Chat chat /> }.into_any(),
                Screen::Stage => view! { <crate::stage::Stage /> }.into_any(),
                Screen::Empty => view! { <Empty /> }.into_any(),
            }}
        </section>
    }
}

#[component]
fn Empty() -> impl IntoView {
    let app = app();
    let text = move || match app.place.get() {
        Place::Home if app.loaded.get() && app.overview.with(|o| o.servers.is_empty()) => {
            "Серверов пока нет. Создайте первый кнопкой «+» слева или вступите по ссылке."
        }
        Place::Home => "Выберите собеседника или сервер.",
        Place::Server(_) => "Выберите канал.",
    };
    view! { <p class="empty">{text}</p> }
}

#[derive(Clone, PartialEq)]
struct Row {
    message: Message,
    /// Первое в серии сообщений одного автора: с аватаром и именем.
    head: bool,
    day: Option<String>,
}

fn rows(messages: &[Message]) -> Vec<Row> {
    let mut previous: Option<&Message> = None;
    messages
        .iter()
        .map(|message| {
            let date = day(message.date);
            let same_day = previous.is_some_and(|p| day(p.date) == date);
            let continues = same_day
                && previous.is_some_and(|p| {
                    p.author.id == message.author.id
                        && !p.service
                        && !message.service
                        && message.reply_to.is_none()
                        && message.date - p.date < 7 * 60
                });
            previous = Some(message);
            Row { message: message.clone(), head: !continues, day: (!same_day).then_some(date) }
        })
        .collect()
}

fn date(seconds: i64) -> js_sys::Date {
    js_sys::Date::new(&(seconds as f64 * 1000.0).into())
}

fn day(seconds: i64) -> String {
    const MONTHS: [&str; 12] = [
        "января",
        "февраля",
        "марта",
        "апреля",
        "мая",
        "июня",
        "июля",
        "августа",
        "сентября",
        "октября",
        "ноября",
        "декабря",
    ];
    let date = date(seconds);
    let month = MONTHS.get(date.get_month() as usize).copied().unwrap_or_default();
    format!("{} {month} {}", date.get_date(), date.get_full_year())
}

fn time(seconds: i64) -> String {
    let date = date(seconds);
    format!("{:02}:{:02}", date.get_hours(), date.get_minutes())
}

#[derive(Clone, Copy)]
struct Draft {
    text: RwSignal<String>,
    reply: RwSignal<Option<Message>>,
    editing: RwSignal<Option<Message>>,
    input: NodeRef<html::Textarea>,
}

#[component]
fn Chat(chat: OpenChat) -> impl IntoView {
    let app = app();
    let draft = Draft {
        text: RwSignal::new(String::new()),
        reply: RwSignal::new(None),
        editing: RwSignal::new(None),
        input: NodeRef::new(),
    };
    let show_members = RwSignal::new(true);
    let direct = chat.direct;
    let dropped = chat.clone();
    view! {
        <header class="main-title">
            <BackButton />
            <span class="hash">{if direct { "@" } else { "#" }}</span>
            <strong>{chat.title.clone()}</strong>
            <span class="spacer"></span>
            <PluginPanels />
            {(!direct).then(|| view! {
                <IconButton
                    icon=Icon::Users
                    label="Участники"
                    active=show_members
                    class="wide-only"
                    on_press=move || show_members.update(|shown| *shown = !*shown)
                />
            })}
        </header>
        <div class="columns">
            <div
                class="chat"
                on:dragover=|event| event.prevent_default()
                on:drop=move |event| {
                    event.prevent_default();
                    let transfer = event.data_transfer().map(Into::into).unwrap_or(wasm_bindgen::JsValue::NULL);
                    let chat = dropped.clone();
                    spawn_local(async move {
                        if let Some(file) = api::transferred_file(transfer).await {
                            send_file(app, chat, draft, file);
                        }
                    });
                }
            >
                <Messages draft />
                <Composer chat draft />
            </div>
            <Show when=move || !direct && show_members.get()>
                <Members />
            </Show>
        </div>
    }
}

#[component]
pub fn BackButton() -> impl IntoView {
    let app = app();
    view! {
        <IconButton icon=Icon::Back label="Назад" class="narrow-only" on_press=move || app.detail_open.set(false) />
    }
}

/// Кнопки панелей, которые добавили плагины.
#[component]
pub fn PluginPanels() -> impl IntoView {
    let app = app();
    Effect::new(move |_| api::show_plugin(app.panel.get()));
    let with_panels = move || {
        app.plugins.get().into_iter().filter(|p| p.enabled && p.manifest.panel).collect::<Vec<_>>()
    };
    view! {
        <For each=with_panels key=|p: &PluginInfo| p.manifest.id.clone() let:plugin>
            {
                let id = plugin.manifest.id;
                let shown = id.clone();
                view! {
                    <IconButton
                        icon=Icon::Puzzle
                        label=plugin.manifest.name
                        active=Signal::derive(move || app.panel.get().as_ref() == Some(&shown))
                        on_press=move || app.panel.update(|panel| {
                            *panel = if panel.as_ref() == Some(&id) { None } else { Some(id.clone()) };
                        })
                    />
                }
            }
        </For>
    }
}

#[component]
fn Members() -> impl IntoView {
    let app = app();
    let group = move |online: bool| {
        app.members.get().into_iter().filter(|u| u.online == online).collect::<Vec<_>>()
    };
    let list = move |title: &'static str, online: bool| {
        view! {
            <Show when=move || !group(online).is_empty()>
                <h2>{title} " — " {move || group(online).len()}</h2>
                <For each=move || group(online) key=|user: &User| user.id let:user>
                    <div class="member" class:offline=!online title=user.username.clone().map(|n| format!("@{n}"))>
                        <span class="with-status" class:online=online><UserAvatar user=user.clone() /></span>
                        <span>{user.name}</span>
                        {user.bot.then(|| view! { <small class="tag">"бот"</small> })}
                    </div>
                </For>
            </Show>
        }
    };
    view! {
        <aside class="members">
            {list("В сети", true)}
            {list("Не в сети", false)}
        </aside>
    }
}

#[component]
fn Messages(draft: Draft) -> impl IntoView {
    let app = app();
    let list = NodeRef::<html::Div>::new();
    let rows = Memo::new(move |_| app.messages.with(|messages| rows(messages)));
    // Расстояние до низа ленты переживает и новые сообщения внизу, и старые наверху.
    let below = StoredValue::new(0);
    let edges = Memo::new(move |_| {
        app.messages.with(|m| (m.first().map(|m| m.id), m.last().map(|m| m.id)))
    });
    Effect::new(move |previous: Option<(Option<i32>, Option<i32>)>| {
        let now = edges.get();
        request_animation_frame(move || {
            // Чат могли закрыть до следующего кадра.
            let Some(list) = list.try_get_untracked().flatten() else { return };
            let at_bottom = below.get_value() <= list.client_height() + 60;
            let opened = previous.is_none_or(|(_, last)| last.is_none());
            let older = previous.is_some_and(|(first, last)| first != now.0 && last == now.1);
            if opened || (at_bottom && !older) {
                list.set_scroll_top(list.scroll_height());
            } else if older {
                list.set_scroll_top(list.scroll_height() - below.get_value());
            }
        });
        now
    });
    view! {
        <div class="messages" node_ref=list on:scroll=move |_| {
            let Some(list) = list.get_untracked() else { return };
            below.set_value(list.scroll_height() - list.scroll_top());
            if list.scroll_top() < 200 {
                app.load_older();
            }
        }>
            <Show when=move || app.history_state.get() == History::Loading>
                <div class="spinner"></div>
            </Show>
            <Show when=move || app.history_state.get() == History::Full && rows.with(Vec::is_empty)>
                <p class="empty">"Здесь пока пусто. Напишите первым."</p>
            </Show>
            <For each=move || rows.get() key=version let:row>
                <MessageRow row draft />
            </For>
        </div>
    }
}

/// Строка перерисовывается, только когда меняется что-то из этого.
fn version(row: &Row) -> String {
    let m = &row.message;
    let reactions: String =
        m.reactions.iter().map(|r| format!("{}{}{}", r.emoji, r.count, r.mine)).collect();
    let reply = m.reply_to.as_ref().map(|r| r.text.len());
    format!("{}/{}/{}/{}/{reply:?}/{:?}/{reactions}", m.id, row.head, m.edited, m.text, row.day)
}

#[component]
fn MessageRow(row: Row, draft: Draft) -> impl IntoView {
    let app = app();
    let Row { message, head, day } = row;
    let separator = day.map(|day| view! { <div class="day"><span>{day}</span></div> });
    if message.service {
        return view! {
            {separator}
            <p class="service">
                <strong>{message.author.name}</strong> " " {message.text} <time>{time(message.date)}</time>
            </p>
        }
        .into_any();
    }

    let (chat_id, id) = (message.chat_id, message.id);
    let react = move |emoji: String, mine: bool| {
        let emoji = (!mine).then_some(emoji);
        app.act("react", json!({ "chatId": chat_id, "id": id, "emoji": emoji }));
    };
    let picker = RwSignal::new(false);
    let (to_reply, to_edit) = (message.clone(), message.clone());
    let big = is_big_emoji(&message.text);
    view! {
        {separator}
        <article class="message" class:head=head tabindex="0">
            {head.then(|| view! { <UserAvatar user=message.author.clone() /> })}
            <div class="message-body">
                {head.then(|| view! {
                    <header>
                        <strong>{message.author.name.clone()}</strong>
                        {message.author.bot.then(|| view! { <small class="tag">"бот"</small> })}
                        <time>{time(message.date)}</time>
                    </header>
                })}
                {message.reply_to.clone().map(|reply| view! {
                    <blockquote class="reply">
                        <strong>{if reply.author.is_empty() { "Ответ".into() } else { reply.author }}</strong>
                        " " {reply.text}
                    </blockquote>
                })}
                {(!message.text.is_empty()).then(|| view! {
                    <div class="text" class:big=big>
                        {split_spans(&message.text, &message.entities).into_iter().map(text_span).collect_view()}
                        {message.edited.then(|| view! { <small class="edited">" (изменено)"</small> })}
                    </div>
                })}
                {message.attachment.clone().map(|attachment| view! { <AttachmentView attachment /> })}
                {(!message.reactions.is_empty()).then(|| view! {
                    <div class="reactions">
                        {message.reactions.iter().cloned().map(|r| view! {
                            <button class:mine=r.mine on:click=move |_| react(r.emoji.clone(), r.mine)>
                                {r.emoji.clone()} " " {r.count}
                            </button>
                        }).collect_view()}
                    </div>
                })}
            </div>
            <div class="message-tools menu-anchor">
                <IconButton icon=Icon::Smile label="Реакция" on_press=move || picker.set(true) />
                <Popover open=picker class="reaction-picker">
                    {QUICK_REACTIONS.map(|emoji| view! {
                        <button on:click=move |_| {
                            picker.set(false);
                            react(emoji.into(), false);
                        }>{emoji}</button>
                    }).collect_view()}
                </Popover>
                <IconButton icon=Icon::Reply label="Ответить" on_press=move || {
                    draft.editing.set(None);
                    draft.reply.set(Some(to_reply.clone()));
                    focus(draft);
                } />
                {(message.outgoing && !message.text.is_empty()).then(|| view! {
                    <IconButton icon=Icon::Edit label="Изменить" on_press=move || start_editing(draft, &to_edit) />
                })}
                {message.outgoing.then(|| view! {
                    <IconButton icon=Icon::Trash label="Удалить" class="danger" on_press=move || {
                        app.fetch("delete_message", json!({ "chatId": chat_id, "id": id }), move |_: Value| {
                            app.messages.update(|m| m.retain(|m| m.id != id));
                        });
                    } />
                })}
            </div>
        </article>
    }
    .into_any()
}

/// Одно-три эмодзи без текста показываются крупно.
fn is_big_emoji(text: &str) -> bool {
    let text = text.trim();
    !text.is_empty()
        && text.chars().count() <= 6
        && text.chars().all(|c| u32::from(c) > 0x2190 && !c.is_alphanumeric())
}

fn text_span(span: Span) -> AnyView {
    let text = span.text.clone();
    span.kinds.into_iter().fold(text.clone().into_any(), |inner, kind| match kind {
        EntityKind::Bold => view! { <b>{inner}</b> }.into_any(),
        EntityKind::Italic => view! { <i>{inner}</i> }.into_any(),
        EntityKind::Underline => view! { <u>{inner}</u> }.into_any(),
        EntityKind::Strike => view! { <s>{inner}</s> }.into_any(),
        EntityKind::Code => view! { <code>{inner}</code> }.into_any(),
        EntityKind::Pre => view! { <pre>{inner}</pre> }.into_any(),
        EntityKind::Quote => view! { <q>{inner}</q> }.into_any(),
        EntityKind::Mention => view! { <span class="mention">{inner}</span> }.into_any(),
        EntityKind::Spoiler => {
            let open = RwSignal::new(false);
            view! { <span class="spoiler" class:open=open on:click=move |_| open.set(true)>{inner}</span> }.into_any()
        }
        EntityKind::Link(url) => {
            let url = if url.is_empty() { text.clone() } else { url };
            let url = if url.contains("://") { url } else { format!("https://{url}") };
            let title = url.clone();
            view! {
                <a href="#" title=title on:click=move |event: MouseEvent| {
                    event.prevent_default();
                    api::open_url(&url);
                }>{inner}</a>
            }
            .into_any()
        }
    })
}

pub fn file_size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} Б"),
        1024..1_048_576 => format!("{:.0} КБ", bytes as f64 / 1024.0),
        1_048_576..1_073_741_824 => format!("{:.1} МБ", bytes as f64 / 1_048_576.0),
        _ => format!("{:.1} ГБ", bytes as f64 / 1_073_741_824.0),
    }
}

#[component]
fn AttachmentView(attachment: Attachment) -> impl IntoView {
    let app = app();
    let Attachment { kind, name, mime, size, width, height, key } = attachment;
    let ratio = match (width, height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => {
            format!("aspect-ratio:{w}/{h};width:min({w}px, 100%)")
        }
        _ => String::new(),
    };
    match kind {
        AttachmentKind::Sticker if mime != "image/webp" => {
            // Анимированные стикеры браузер не покажет — остаётся их эмодзи.
            view! { <div class="text big">{name}</div> }.into_any()
        }
        AttachmentKind::Photo | AttachmentKind::Sticker => {
            let url = RwSignal::new(None::<String>);
            let failed = RwSignal::new(false);
            let (load_key, load_mime) = (key.clone(), mime.clone());
            spawn_local(async move {
                match api::media_url(&load_key, &load_mime).await {
                    Ok(loaded) => {
                        url.try_set(Some(loaded));
                    }
                    Err(_) => {
                        failed.try_set(true);
                    }
                }
            });
            let sticker = kind == AttachmentKind::Sticker;
            view! {
                <button class="picture" class:sticker=sticker style=ratio disabled=sticker on:click=move |_| {
                    app.dialog.set(Some(Dialog::Picture { key: key.clone(), mime: mime.clone() }));
                }>
                    {move || match (url.get(), failed.get()) {
                        (Some(url), _) => view! { <img src=url alt=name.clone() /> }.into_any(),
                        (None, true) => "Не удалось загрузить".into_any(),
                        (None, false) => ().into_any(),
                    }}
                </button>
            }
            .into_any()
        }
        AttachmentKind::Video | AttachmentKind::Audio => {
            let url = RwSignal::new(None::<String>);
            let loading = RwSignal::new(false);
            let load_key = key.clone();
            let title = name.clone();
            let load = move |_| {
                loading.set(true);
                let (key, mime) = (load_key.clone(), mime.clone());
                spawn_local(async move {
                    match api::media_url(&key, &mime).await {
                        Ok(loaded) => {
                            url.try_set(Some(loaded));
                        }
                        Err(error) => app.toast(true, error),
                    }
                    loading.try_set(false);
                });
            };
            view! {
                {move || match url.get() {
                    Some(url) if kind == AttachmentKind::Video => {
                        view! { <video src=url controls autoplay style=ratio.clone()></video> }.into_any()
                    }
                    Some(url) => view! { <audio src=url controls autoplay></audio> }.into_any(),
                    None => view! {
                        <button class="file" disabled=move || loading.get() on:click=load.clone()>
                            <span class="play">"▶"</span>
                            <span>{title.clone()} <small>{move || {
                                if loading.get() { "Загружаем…".into() } else { file_size(size) }
                            }}</small></span>
                        </button>
                    }.into_any(),
                }}
            }
            .into_any()
        }
        AttachmentKind::File => {
            let loading = RwSignal::new(false);
            let title = name.clone();
            view! {
                <button class="file" title="Скачать" disabled=move || loading.get() on:click=move |_| {
                    loading.set(true);
                    let args = json!({ "key": key, "name": name });
                    spawn_local(async move {
                        match api::call::<String>("save_media", args).await {
                            Ok(path) => app.toast(false, format!("Сохранено: {path}")),
                            Err(error) => app.toast(true, error),
                        }
                        loading.try_set(false);
                    });
                }>
                    <Glyph icon=Icon::Download />
                    <span>{title} <small>{move || {
                        if loading.get() { "Скачиваем…".into() } else { file_size(size) }
                    }}</small></span>
                </button>
            }
            .into_any()
        }
    }
}

fn focus(draft: Draft) {
    request_animation_frame(move || {
        if let Some(input) = draft.input.try_get_untracked().flatten() {
            let _ = input.focus();
        }
    });
}

fn start_editing(draft: Draft, message: &Message) {
    draft.reply.set(None);
    draft.text.set(message.text.clone());
    draft.editing.set(Some(message.clone()));
    focus(draft);
}

fn send_file(app: App, chat: OpenChat, draft: Draft, file: PickedFile) {
    if file.data.length() > MAX_FILE {
        return app.toast(true, "Файлы больше 200 МБ отправляйте через сам Telegram");
    }
    let caption = draft.text.get_untracked();
    draft.text.set(String::new());
    let mut headers = json!({
        "x-chat": chat.chat_id.to_string(),
        "x-name": file.name,
        "x-caption": caption,
    });
    for (name, value) in
        [("x-topic", chat.topic_id), ("x-reply", draft.reply.get_untracked().map(|m| m.id))]
    {
        if let Some(value) = value {
            headers[name] = value.to_string().into();
        }
    }
    draft.reply.set(None);
    app.toast(false, format!("Отправляем {}", file.name));
    spawn_local(async move {
        match api::call_bytes::<Message>("send_file", file.data, headers).await {
            Ok(message) => app.accept(message),
            Err(error) => {
                app.toast(true, error);
                // Подпись жалко терять вместе с неудачной отправкой.
                draft.text.try_update(|text| {
                    if text.is_empty() {
                        *text = caption;
                    }
                });
            }
        }
    });
}

#[component]
fn Composer(chat: OpenChat, draft: Draft) -> impl IntoView {
    let app = app();
    if chat.closed {
        return view! { <p class="closed">"Канал закрыт для сообщений."</p> }.into_any();
    }
    let chat = StoredValue::new(chat);
    let typing_sent = StoredValue::new(false);
    let send = move || {
        let text = draft.text.get_untracked().trim().to_owned();
        if text.is_empty() {
            return;
        }
        draft.text.set(String::new());
        let chat = chat.get_value();
        let editing = draft.editing.get_untracked();
        let reply = draft.reply.get_untracked().map(|m| m.id);
        draft.editing.set(None);
        draft.reply.set(None);
        spawn_local(async move {
            if let Err(error) = deliver(app, &chat, editing, reply, &text).await {
                app.toast(true, error);
                draft.text.try_update(|draft| {
                    if draft.is_empty() {
                        *draft = text;
                    }
                });
            }
        });
    };
    let cancel = move || {
        if draft.editing.get_untracked().is_some() {
            draft.text.set(String::new());
        }
        draft.editing.set(None);
        draft.reply.set(None);
    };
    let on_key = move |event: KeyboardEvent| match event.key().as_str() {
        // Во время набора иероглифов Enter подтверждает слово, а не сообщение.
        "Enter" if !event.shift_key() && !event.is_composing() => {
            // На телефоне Enter — это новая строка, для отправки есть кнопка.
            if !app.platform.with_untracked(|p| p.mobile) {
                event.prevent_default();
                send();
            }
        }
        "Escape" => cancel(),
        "ArrowUp" if draft.text.with_untracked(String::is_empty) => {
            let last = app.messages.with_untracked(|messages| {
                messages.iter().rev().find(|m| m.outgoing && !m.text.is_empty()).cloned()
            });
            if let Some(message) = last {
                event.prevent_default();
                start_editing(draft, &message);
            }
        }
        _ => {}
    };
    let on_input = move |event| {
        draft.text.set(event_target_value(&event));
        if !typing_sent.get_value() {
            typing_sent.set_value(true);
            set_timeout(
                move || {
                    typing_sent.try_set_value(false);
                },
                Duration::from_secs(5),
            );
            let (chat_id, topic_id) = chat.with_value(|c| (c.chat_id, c.topic_id));
            spawn_local(async move {
                let args = json!({ "chatId": chat_id, "topicId": topic_id });
                let _ = api::call::<Value>("typing", args).await;
            });
        }
    };
    // Поле растёт вместе с текстом, в том числе когда текст подставили программно.
    Effect::new(move |_| {
        draft.text.track();
        if let Some(input) = draft.input.get() {
            let style = web_sys::HtmlElement::style(&input);
            let _ = style.set_property("height", "auto");
            let _ = style.set_property("height", &format!("{}px", input.scroll_height()));
        }
    });
    let suggestions = Memo::new(move |_| {
        draft.text.with(|text| match text.strip_prefix('/') {
            Some(typed) if !typed.contains(char::is_whitespace) => app
                .commands
                .get()
                .into_iter()
                .filter(|c| c.name.starts_with(typed))
                .take(8)
                .collect(),
            _ => Vec::new(),
        })
    });
    let placeholder = chat.with_value(|c| match c.direct {
        true => format!("Написать {}", c.title),
        false => format!("Написать в #{}", c.title),
    });
    view! {
        <div class="composer">
            <Show when=move || !suggestions.with(Vec::is_empty)>
                <div class="suggestions">
                    <For each=move || suggestions.get() key=|c| c.name.clone() let:command>
                        {
                            let name = command.name.clone();
                            view! {
                                <button on:click=move |_| {
                                    draft.text.set(format!("/{name} "));
                                    focus(draft);
                                }>
                                    <strong>"/" {command.name}</strong> <small>{command.description}</small>
                                </button>
                            }
                        }
                    </For>
                </div>
            </Show>
            {move || {
                let editing = draft.editing.get();
                let title = if editing.is_some() { "Изменяем сообщение" } else { "Отвечаем" };
                editing.or_else(|| draft.reply.get()).map(|message| view! {
                    <div class="context">
                        <span><strong>{title}</strong> " " {message.author.name} ": " {message.text}</span>
                        <IconButton icon=Icon::Close label="Отменить" on_press=cancel />
                    </div>
                })
            }}
            <div class="composer-row">
                <IconButton icon=Icon::Attach label="Прикрепить файл" on_press=move || {
                    spawn_local(async move {
                        match api::pick_file("").await {
                            Ok(Some(file)) => send_file(app, chat.get_value(), draft, file),
                            Ok(None) => {}
                            Err(error) => app.toast(true, error),
                        }
                    });
                } />
                <textarea
                    node_ref=draft.input
                    rows="1"
                    maxlength="4096"
                    placeholder=placeholder
                    prop:value=move || draft.text.get()
                    on:input=on_input
                    on:keydown=on_key
                    on:paste=move |event| {
                        let event: &web_sys::ClipboardEvent = event.unchecked_ref();
                        let Some(transfer) = event.clipboard_data() else { return };
                        if transfer.files().is_some_and(|files| files.length() > 0) {
                            event.prevent_default();
                            spawn_local(async move {
                                if let Some(file) = api::transferred_file(transfer.into()).await {
                                    send_file(app, chat.get_value(), draft, file);
                                }
                            });
                        }
                    }
                ></textarea>
                <IconButton icon=Icon::Send label="Отправить" on_press=send />
            </div>
            <p class="typing">{move || match app.typing_here().as_slice() {
                [] => String::new(),
                [one] => format!("{one} печатает…"),
                [one, two] => format!("{one} и {two} печатают…"),
                [one, rest @ ..] => format!("{one} и ещё {} печатают…", rest.len()),
            }}</p>
        </div>
    }
    .into_any()
}

/// Отправляет, правит или выполняет команду плагина — смотря что набрано.
async fn deliver(
    app: App,
    chat: &OpenChat,
    editing: Option<Message>,
    reply: Option<i32>,
    text: &str,
) -> Result<(), String> {
    if let Some(message) = editing {
        let args = json!({ "chatId": message.chat_id, "id": message.id, "content": text });
        return api::call::<Value>("edit_message", args).await.map(drop);
    }
    let mut text = text.to_owned();
    let command = text.strip_prefix('/').and_then(|line| {
        let (name, args) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let command = app.commands.get_untracked().into_iter().find(|c| c.name == name)?;
        Some((command, args.trim().to_owned()))
    });
    if let Some((command, args)) = command {
        let place = json!({ "chat": chat.chat_id, "topic": chat.topic_id });
        match api::run_command(&command.plugin, &command.name, &args, &place).await? {
            Some(answer) if !answer.trim().is_empty() => text = answer,
            _ => return Ok(()),
        }
    }
    let args = json!({
        "chatId": chat.chat_id,
        "topicId": chat.topic_id,
        "replyTo": reply,
        "content": text,
    });
    app.accept(api::call("send_text", args).await?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_readable() {
        assert_eq!(file_size(0), "0 Б");
        assert_eq!(file_size(2048), "2 КБ");
        assert_eq!(file_size(5 * 1024 * 1024 + 512 * 1024), "5.5 МБ");
    }

    #[test]
    fn only_lonely_emoji_are_big() {
        assert!(is_big_emoji("🔥"));
        assert!(is_big_emoji("❤️"));
        assert!(!is_big_emoji("да"));
        assert!(!is_big_emoji("!!!"));
        assert!(!is_big_emoji("🔥 огонь"));
    }
}
