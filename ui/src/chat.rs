use std::time::Duration;

use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{Value, json};
use tgd_shared::{
    Attachment, AttachmentKind, AuthState, DoubleClick, EntityKind, Message, PluginInfo, Reaction,
    Seen, Span, User, split_spans,
};
use wasm_bindgen::JsCast;
use web_sys::{KeyboardEvent, MouseEvent};

use crate::api;
use crate::calls::{CallButtons, SERVICE};
use crate::emoji::{self, CustomEmoji, EmojiPanel};
use crate::media::{RoundVideo, Sound, StickerView, clock};
use crate::menus::MuteItems;
use crate::outgoing;
use crate::people::seen;
use crate::player::{self, PlayerBar};
use crate::state::{Action, App, Dialog, History, OpenChat, Place, Screen, Target, app};
use crate::stickers::StickerPanel;
use crate::widgets::{Glyph, Icon, IconButton, Popover, UserAvatar};

pub const QUICK_REACTIONS: [&str; 8] = ["👍", "❤", "🔥", "😁", "😢", "🎉", "🤔", "👎"];

/// Правая часть окна: чат, сцена голосового канала или приглашение что-нибудь выбрать.
#[component]
pub fn Main() -> impl IntoView {
    let app = app();
    let screen = Memo::new(move |_| app.screen.get());
    view! {
        <section class="main">
            <PlayerBar />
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
        Place::Archive => "Выберите чат из архива.",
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

/// Когда это было: «сегодня в 12:30», «вчера в 09:05», «5 декабря 2026 в 18:00».
pub fn moment(seconds: i64) -> String {
    let now = js_sys::Date::now() as i64 / 1000;
    let day = match day(seconds) {
        date if date == self::day(now) => "сегодня".into(),
        date if date == self::day(now - 24 * 3600) => "вчера".into(),
        date => date,
    };
    format!("{day} в {}", time(seconds))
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
    let unfinished = (chat.chat_id, chat.topic_id);
    let text = app.drafts.with_value(|drafts| drafts.get(&unfinished).cloned());
    let draft = Draft {
        text: RwSignal::new(text.unwrap_or_default()),
        reply: RwSignal::new(None),
        editing: RwSignal::new(None),
        input: NodeRef::new(),
    };
    on_cleanup(move || {
        // Окно с файлом пишет подпись сюда же, без чата ему нельзя.
        if app.dialog.try_with_untracked(|d| *d == Some(Dialog::SendFile)) == Some(true) {
            app.dialog.try_set(None);
        }
        // Вышли из аккаунта: следующему чужие черновики ни к чему.
        if !matches!(app.auth.get_untracked(), AuthState::Ready { .. }) {
            return;
        }
        let text = draft.text.try_get_untracked().unwrap_or_default();
        let editing = draft.editing.try_with_untracked(Option::is_some).unwrap_or_default();
        app.drafts.update_value(|drafts| {
            // Правка чужому черновику не ровня: её начнут заново с самого сообщения.
            if editing || text.trim().is_empty() {
                drafts.remove(&unfinished);
            } else {
                drafts.insert(unfinished, text);
            }
        });
    });
    let show_members = RwSignal::new(true);
    let (id, topic, direct) = (chat.chat_id, chat.topic_id, chat.direct);
    let (dropped, bell_of) = (chat.clone(), chat.clone());
    let bell = RwSignal::new(false);
    let muted = Memo::new(move |_| app.is_muted(&bell_of));
    let known = move |o: &tgd_shared::Overview| {
        o.directs.iter().find(|d| d.id == id).map(|d| d.user.clone())
    };
    let person = app.overview.with_untracked(known);
    let bot = person.as_ref().is_some_and(|user| user.bot);
    let myself = app.me().is_some_and(|me| me.id == id);
    let alive = direct && !bot && !myself && id != SERVICE;
    if alive {
        app.ask_seen(id);
    }
    let last_seen = Memo::new(move |_| {
        let fresh = app.seen.with(|seen| seen.get(&id).copied());
        fresh.or_else(|| app.overview.with(|o| known(o).map(|user| user.seen)))
    });
    let online = Memo::new(move |_| last_seen.get() == Some(Seen::Online));
    let status = move || {
        app.clock.track();
        match alive {
            true => last_seen.get().map(seen),
            false if bot => Some("бот".into()),
            false => None,
        }
    };
    view! {
        <header class="main-title">
            <BackButton />
            <button class="chat-title" title=if direct { "Профиль" } else { "Настройки группы" } on:click=move |_| {
                app.dialog.set(Some(if direct { Dialog::Profile(id) } else { Dialog::Group(id) }));
            }>
                {direct.then(|| person.clone().map(|user| view! { <UserAvatar user /> }))}
                {(!direct).then(|| view! { <span class="hash">"#"</span> })}
                <span class="chat-name">
                    <strong>{chat.title.clone()}</strong>
                    {move || status().map(|status| view! { <small class:accent=move || online.get()>{status}</small> })}
                </span>
            </button>
            <span class="spacer"></span>
            {alive.then(|| view! { <CallButtons user=id /> })}
            <PluginPanels />
            <span class="menu-anchor">
                <IconButton
                    icon=Signal::derive(move || if muted.get() { Icon::BellOff } else { Icon::Bell })
                    label="Уведомления"
                    on_press=move || bell.set(true)
                />
                <Popover open=bell class="menu to-left">
                    {move || view! {
                        <div on:click=move |_| bell.set(false)>
                            <MuteItems chat=id topic muted=muted.get() />
                        </div>
                    }}
                </Popover>
            </span>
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
                            offer(app, chat, draft, file);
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
        app.members.get().into_iter().filter(|u| u.online() == online).collect::<Vec<_>>()
    };
    let list = move |title: &'static str, online: bool| {
        view! {
            <Show when=move || !group(online).is_empty()>
                <h2>{title} " — " {move || group(online).len()}</h2>
                <For each=move || group(online) key=|user: &User| user.id let:user>
                    {
                        let (id, menu) = (user.id, user.clone());
                        view! {
                            <button
                                class="member"
                                class:offline=!online
                                title=user.username.clone().map(|n| format!("@{n}"))
                                on:click=move |_| app.dialog.set(Some(Dialog::Profile(id)))
                                on:contextmenu=move |event| {
                                    let group = app.current_chat().map(|chat| chat.chat_id);
                                    app.show_menu(&event, Target::Person { user: menu.clone(), group });
                                }
                            >
                                <span class="with-status" class:online=online><UserAvatar user=user.clone() /></span>
                                <span>{user.name}</span>
                                {user.bot.then(|| view! { <small class="tag">"бот"</small> })}
                            </button>
                        }
                    }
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
    // От низа ленту уводит только человек: пачка новых сообщений растёт быстрее, чем браузер
    // успевает сообщить о прокрутке.
    let (follow, top) = (StoredValue::new(true), StoredValue::new(0));
    let edges = Memo::new(move |_| {
        app.messages.with(|m| (m.first().map(|m| m.id), m.last().map(|m| m.id)))
    });
    Effect::new(move |previous: Option<(Option<i32>, Option<i32>)>| {
        let now = edges.get();
        request_animation_frame(move || {
            // Чат могли закрыть до следующего кадра.
            let Some(list) = list.try_get_untracked().flatten() else { return };
            let opened = previous.is_none_or(|(_, last)| last.is_none());
            let older = previous.is_some_and(|(first, last)| first != now.0 && last == now.1);
            if opened || (follow.get_value() && !older) {
                list.set_scroll_top(list.scroll_height());
            } else if older {
                list.set_scroll_top(list.scroll_height() - below.get_value());
            }
        });
        now
    });
    Effect::new(move |_| {
        if let Some(list) = list.get() {
            api::follow_resize(&list);
        }
    });
    // На телефоне клавиатура уступает место ленте, пока её листают, и возвращается внизу.
    let mobile = move || app.platform.with_untracked(|p| p.mobile);
    let scrolls = StoredValue::new(0_u32);
    let touched = StoredValue::new(false);
    let settle = move || {
        let turn = scrolls.with_value(|turn| turn.wrapping_add(1));
        scrolls.set_value(turn);
        set_timeout(
            move || {
                let still = scrolls.try_get_value() == Some(turn);
                if !still || touched.get_value() || app.busy() {
                    return;
                }
                let Some(list) = list.try_get_untracked().flatten() else { return };
                if list.scroll_height() - list.scroll_top() <= list.client_height() + 60 {
                    focus(draft);
                }
            },
            Duration::from_millis(400),
        );
    };
    let release = move |_| {
        touched.set_value(false);
        if mobile() {
            settle();
        }
    };
    view! {
        <div
            class="messages"
            node_ref=list
            on:touchmove=move |_| {
                if !touched.get_value() && mobile() {
                    touched.set_value(true);
                    if let Some(input) = draft.input.get_untracked() {
                        let _ = input.blur();
                    }
                }
            }
            on:touchend=release
            on:touchcancel=release
            on:scroll=move |_| {
                let Some(list) = list.get_untracked() else { return };
                let left = list.scroll_height() - list.scroll_top();
                if left <= list.client_height() + 60 {
                    follow.set_value(true);
                } else if list.scroll_top() < top.get_value() {
                    follow.set_value(false);
                }
                top.set_value(list.scroll_top());
                below.set_value(left);
                if list.scroll_top() < 200 {
                    app.load_older();
                }
                if touched.get_value() || scrolls.get_value() > 0 {
                    settle();
                }
            }
        >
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
                <strong>{message.author.name}</strong> " " {message.text} " " <time>{time(message.date)}</time>
            </p>
        }
        .into_any();
    }

    let (chat_id, id) = (message.chat_id, message.id);
    let react = move |emoji: String, mine: bool| {
        let emoji = (!mine).then_some(emoji);
        app.act("react", json!({ "chatId": chat_id, "id": id, "emoji": emoji }));
    };
    let (picker, all_reactions) = (RwSignal::new(false), RwSignal::new(false));
    let (to_reply, to_edit) = (message.clone(), message.clone());
    let double_reply = message.clone();
    let mine: Vec<String> =
        message.reactions.iter().filter(|r| r.mine).map(|r| r.emoji.clone()).collect();
    let reply_to = move |message: &Message| {
        draft.editing.set(None);
        draft.reply.set(Some(message.clone()));
        focus(draft);
    };
    let big = is_big_emoji(&message.text) && message.attachment.is_none();
    let kind = message.attachment.as_ref().map(|a| a.kind);
    // Стикерам, кружкам и крупным эмодзи рамка только мешает.
    let bare = (big || matches!(kind, Some(AttachmentKind::Sticker | AttachmentKind::Round)))
        && message.reply_to.is_none();
    let author = message.author.clone();
    let author_id = author.id;
    let profile = move |_: MouseEvent| {
        // У групп и каналов, которые пишут от своего имени, профиля нет.
        if author_id > 0 {
            app.dialog.set(Some(Dialog::Profile(author_id)));
        }
    };
    let menu = author.clone();
    let person_menu = move |event: MouseEvent| {
        if author_id > 0 {
            let group = Some(chat_id).filter(|id| *id < 0);
            app.show_menu(&event, Target::Person { user: menu.clone(), group });
        }
    };
    let hue = author_id.unsigned_abs() % 12 * 30;
    let outgoing = message.outgoing;
    view! {
        {separator}
        <article
            class="message"
            class:head=head
            class:own=outgoing
            class:mentioned=message.mentioned
            tabindex="0"
            on:dblclick=move |event| {
                // У кнопок, ссылок и проигрывателей двойное нажатие своё.
                if !api::on_plain(&event) {
                    return;
                }
                let look = app.settings.with_untracked(|s| s.appearance.clone());
                match look.double_click {
                    DoubleClick::React => {
                        api::clear_selection();
                        let mine = mine.contains(&look.reaction);
                        react(look.reaction, mine);
                    }
                    DoubleClick::Reply => {
                        api::clear_selection();
                        reply_to(&double_reply);
                    }
                    DoubleClick::Nothing => {}
                }
            }
        >
            {head.then(|| view! {
                <button class="author-avatar" aria-label="Профиль" on:click=profile on:contextmenu=person_menu>
                    <UserAvatar user=author.clone() />
                </button>
            })}
            <div class="bubble" class:bare=bare class:media={kind.is_some_and(framed) && message.reply_to.is_none()}>
                {head.then(|| view! {
                    <header>
                        <button class="author" style=format!("--hue:{hue}") on:click=profile>{author.name.clone()}</button>
                        {author.bot.then(|| view! { <small class="tag">"бот"</small> })}
                    </header>
                })}
                {message.reply_to.clone().map(|reply| view! {
                    <blockquote class="reply">
                        <strong>{if reply.author.is_empty() { "Ответ".into() } else { reply.author }}</strong>
                        <span>{reply.text}</span>
                    </blockquote>
                })}
                {message.attachment.clone().map(|attachment| {
                    view! { <AttachmentView attachment chat=chat_id message=id outgoing /> }
                })}
                {(!message.text.is_empty()).then(|| view! {
                    <div class="text" class:big=big>
                        {split_spans(&message.text, &message.entities).into_iter().map(text_span).collect_view()}
                    </div>
                })}
                <small class="stamp">
                    {message.edited.then_some("изменено ")}
                    <time>{time(message.date)}</time>
                </small>
                {(!message.reactions.is_empty()).then(|| view! {
                    <div class="reactions">
                        {message.reactions.iter().cloned().map(|r| view! {
                            <button class:mine=r.mine on:click=move |_| react(r.emoji.clone(), r.mine)>
                                {match Reaction::custom_id(&r.emoji) {
                                    Some(id) => view! { <CustomEmoji id=id.to_owned() text="🏷" /> }.into_any(),
                                    None => r.emoji.clone().into_any(),
                                }} " " {r.count}
                            </button>
                        }).collect_view()}
                    </div>
                })}
            </div>
            <div class="message-tools menu-anchor">
                <IconButton icon=Icon::Smile label="Реакция" on_press=move || {
                    all_reactions.set(false);
                    picker.set(true);
                } />
                <Popover open=picker class="reaction-picker">
                    {move || {
                        let button = |emoji: &'static str| view! {
                            <button on:click=move |_| {
                                picker.set(false);
                                react(emoji.into(), false);
                            }>{emoji}</button>
                        };
                        if all_reactions.get() {
                            let list = emoji::REACTIONS.split(' ').map(button).collect_view();
                            return view! { <div class="all-reactions">{list}</div> }.into_any();
                        }
                        view! {
                            {QUICK_REACTIONS.map(button).collect_view()}
                            <button title="Все реакции" on:click=move |_| all_reactions.set(true)>
                                <Glyph icon=Icon::Plus />
                            </button>
                        }.into_any()
                    }}
                </Popover>
                <IconButton icon=Icon::Reply label="Ответить" on_press=move || reply_to(&to_reply) />
                {(message.outgoing && !message.text.is_empty()).then(|| view! {
                    <IconButton icon=Icon::Edit label="Изменить" on_press=move || start_editing(draft, &to_edit) />
                })}
                {message.outgoing.then(|| view! {
                    <IconButton icon=Icon::Trash label="Удалить" class="danger" on_press=move || {
                        app.dialog.set(Some(Dialog::Confirm(Action::DeleteMessage { chat: chat_id, id })));
                    } />
                })}
            </div>
        </article>
    }
    .into_any()
}

/// Картинка во всю ширину пузыря, без полей.
fn framed(kind: AttachmentKind) -> bool {
    matches!(kind, AttachmentKind::Photo | AttachmentKind::Video)
}

/// Одно-три эмодзи без текста показываются крупно.
fn is_big_emoji(text: &str) -> bool {
    // Считаем половинками: флаг собран из двух букв, а семья склеена из нескольких людей.
    let (mut halves, mut joined) = (0, false);
    for c in text.trim().chars() {
        match c {
            '\u{200d}' => {
                joined = true;
                continue;
            }
            // Уточнения к предыдущему знаку: цветной вид, цвет кожи, части флагов вроде Шотландии.
            '\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}' | '\u{e0020}'..='\u{e007f}' => {}
            '\u{1f1e6}'..='\u{1f1ff}' => halves += 1,
            c if u32::from(c) > 0x2190 && !c.is_alphanumeric() => {
                halves += if joined { 0 } else { 2 }
            }
            _ => return false,
        }
        joined = false;
    }
    (1..=6).contains(&halves)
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
        EntityKind::Emoji(id) => view! { <CustomEmoji id text=text.clone() /> }.into_any(),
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
fn AttachmentView(
    attachment: Attachment,
    chat: i64,
    message: i32,
    outgoing: bool,
) -> impl IntoView {
    let app = app();
    match attachment.kind {
        AttachmentKind::Sticker => view! { <StickerView attachment /> }.into_any(),
        AttachmentKind::Voice | AttachmentKind::Audio => {
            view! { <Sound attachment chat message outgoing /> }.into_any()
        }
        AttachmentKind::Round => {
            view! { <RoundVideo attachment chat message outgoing /> }.into_any()
        }
        AttachmentKind::Photo | AttachmentKind::Video => {
            view! { <Picture attachment message /> }.into_any()
        }
        AttachmentKind::File => {
            let Attachment { name, size, key, .. } = attachment;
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

/// Фото или кадр видео; нажатие открывает просмотр во всё окно.
#[component]
fn Picture(attachment: Attachment, message: i32) -> impl IntoView {
    let app = app();
    let video = attachment.kind == AttachmentKind::Video;
    let ratio = match (attachment.width, attachment.height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => {
            // Узкая высокая картинка должна влезть по высоте, не растягиваясь.
            let wide = w.min(420).min(340 * w / h).max(if video { 160 } else { 60 });
            format!("aspect-ratio:{w}/{h};width:{wide}px")
        }
        _ if video => "aspect-ratio:16/9;width:320px".into(),
        _ => String::new(),
    };
    let url = RwSignal::new(None::<String>);
    let failed = RwSignal::new(false);
    let (key, mime) = match video {
        true => (attachment.preview.clone(), "image/jpeg".to_owned()),
        false => (Some(attachment.key.clone()), attachment.mime.clone()),
    };
    // Без автозагрузки первое нажатие загружает фото, а второе открывает.
    let waiting = RwSignal::new(!app.loads_photos() && !video);
    let load = move || {
        let Some(key) = key.clone() else { return };
        let mime = mime.clone();
        spawn_local(async move {
            match api::media_url(&key, &mime).await {
                Ok(loaded) => {
                    url.try_set(Some(loaded));
                }
                Err(_) => {
                    failed.try_set(true);
                }
            }
        });
    };
    if app.loads_photos() {
        load();
    }
    let size = file_size(attachment.size);
    let facts = video.then(|| match attachment.duration {
        Some(length) => clock(length.into()),
        None => file_size(attachment.size),
    });
    let name = attachment.name.clone();
    let alt = if video { String::new() } else { name.clone() };
    view! {
        <button class="picture" title=name style=ratio on:click=move |_| {
            if waiting.get_untracked() {
                waiting.set(false);
                return load();
            }
            if video && player::native(app) {
                return player::watch(app, message, &attachment);
            }
            app.dialog.set(Some(Dialog::Viewer { id: message, attachment: attachment.clone() }));
        }>
            {move || match (url.get(), failed.get() && !video) {
                (Some(url), _) => view! { <img src=url alt=alt.clone() /> }.into_any(),
                (None, true) => "Не удалось загрузить".into_any(),
                (None, false) if waiting.get() => view! {
                    <span class="later"><Glyph icon=Icon::Download /> "Загрузить" <small>{size.clone()}</small></span>
                }.into_any(),
                (None, false) => ().into_any(),
            }}
            {facts.map(|facts| view! {
                <span class="play"><Glyph icon=Icon::Play /></span>
                <small class="length">{facts}</small>
            })}
        </button>
    }
}

fn focus(draft: Draft) {
    request_animation_frame(move || {
        if let Some(input) = draft.input.try_get_untracked().flatten() {
            let _ = input.focus();
        }
    });
}

/// Правит текст там, где стоит курсор: `edit` получает текст и границы выделения в байтах,
/// а возвращает новый текст и место курсора.
fn edit_at_cursor(
    draft: Draft,
    focused: bool,
    edit: impl FnOnce(&str, usize, usize) -> (String, usize),
) {
    let Some(input) = draft.input.get_untracked() else { return };
    let text = draft.text.get_untracked();
    let place =
        |units: Option<u32>| units.map_or(text.len(), |units| emoji::bytes(&text, units as usize));
    let from = place(input.selection_start().ok().flatten());
    let to = place(input.selection_end().ok().flatten());
    let (new, cursor) = edit(&text, from, to);
    let cursor = emoji::units(&new, cursor) as u32;
    // Сразу в поле, чтобы следующая вставка попала после этой, а не в конец.
    input.set_value(&new);
    let _ = input.set_selection_range(cursor, cursor);
    draft.text.set(new);
    if focused {
        let _ = input.focus();
    }
}

fn start_editing(draft: Draft, message: &Message) {
    draft.reply.set(None);
    draft.text.set(message.text.clone());
    draft.editing.set(Some(message.clone()));
    focus(draft);
}

/// Показывает файл перед отправкой. Набранный текст становится его подписью.
fn offer(app: App, chat: OpenChat, draft: Draft, file: api::PickedFile) {
    // Файлом чужое сообщение не исправить: правку откладываем.
    if draft.editing.get_untracked().is_some() {
        draft.editing.set(None);
        draft.text.set(String::new());
    }
    outgoing::offer(app, chat, file, draft.text, draft.reply);
}

/// Отправляет ли это нажатие сообщение. На телефоне Enter — новая строка, там есть кнопка, а во
/// время набора иероглифов он подтверждает слово.
pub fn enter_sends(app: App, event: &KeyboardEvent) -> bool {
    event.key() == "Enter"
        && !event.shift_key()
        && !event.is_composing()
        && !app.platform.with_untracked(|p| p.mobile)
        && (event.ctrl_key() || app.settings.with_untracked(|s| s.appearance.enter_sends))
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
    // Подсказки после двоеточия: `:огонь` или `:fire`.
    let hints = RwSignal::new(Vec::<emoji::Hint>::new());
    let hint = RwSignal::new(0_usize);
    let accept_hint = move |text: &str| {
        emoji::remember(text);
        hints.set(Vec::new());
        edit_at_cursor(draft, true, |now, _, cursor| emoji::complete(now, cursor, text));
    };
    let on_key = move |event: KeyboardEvent| match event.key().as_str() {
        "Escape" if !hints.with_untracked(Vec::is_empty) => {
            event.prevent_default();
            hints.set(Vec::new());
        }
        key @ ("ArrowUp" | "ArrowDown") if !hints.with_untracked(Vec::is_empty) => {
            event.prevent_default();
            let count = hints.with_untracked(Vec::len);
            let step = if key == "ArrowUp" { count - 1 } else { 1 };
            hint.update(|now| *now = (*now + step) % count);
        }
        "Enter" | "Tab" if !hints.with_untracked(Vec::is_empty) && !event.is_composing() => {
            event.prevent_default();
            let chosen = hints.with_untracked(|h| h.get(hint.get_untracked()).map(|h| h.text));
            if let Some(text) = chosen {
                accept_hint(text);
            }
        }
        "Enter" if enter_sends(app, &event) => {
            event.prevent_default();
            send();
        }
        // Сначала отменяем ответ или правку; следующее нажатие свернёт чат.
        "Escape"
            if draft.editing.with_untracked(Option::is_some)
                || draft.reply.with_untracked(Option::is_some) =>
        {
            event.prevent_default();
            cancel();
        }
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
        let text = event_target_value(&event);
        let cursor = draft.input.get_untracked().and_then(|i| i.selection_start().ok()?);
        let cursor = cursor.map_or(text.len(), |units| emoji::bytes(&text, units as usize));
        hint.set(0);
        hints.set(emoji::hints(&text[..cursor]));
        draft.text.set(text);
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
    // Поле активно, пока чат перед глазами: и сразу после открытия, и когда закрыли окно поверх.
    Effect::new(move |_| {
        let covered = match app.platform.with(|p| p.mobile) {
            true => app.busy(),
            false => app.menu.get().is_some() || app.dialog.with(Option::is_some),
        };
        if !covered && (!api::narrow() || app.detail_open.get()) {
            focus(draft);
        }
    });
    // Щёлкнули по ленте или кнопке и стали печатать: буквы идут в поле, а не в никуда.
    let typing = window_event_listener(leptos::ev::keydown, move |event| {
        if !app.busy()
            && !event.default_prevented()
            && api::starts_typing(&event)
            && let Some(input) = draft.input.get_untracked()
        {
            let _ = input.focus();
        }
    });
    on_cleanup(move || typing.remove());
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
    let stickers = RwSignal::new(false);
    let emoji_tab = RwSignal::new(true);
    let recording = RwSignal::new(false);
    let can_record = Memo::new(move |_| {
        draft.text.with(|text| text.trim().is_empty()) && draft.editing.with(Option::is_none)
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
            <Show when=move || !hints.with(Vec::is_empty)>
                <div class="suggestions emoji-hints" role="listbox">
                    {move || hints.get().into_iter().enumerate().map(|(index, found)| view! {
                        <button
                            role="option"
                            class:selected=move || hint.get() == index
                            on:mousedown=|event| event.prevent_default()
                            on:click=move |_| accept_hint(found.text)
                        >
                            <span>{found.text}</span> {found.name}
                            {found.code.map(|code| view! { <small>":" {code} ":"</small> })}
                        </button>
                    }).collect_view()}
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
            <Show when=move || recording.get()>
                <Recorder chat reply=draft.reply open=recording />
            </Show>
            <div class="composer-row" class:hidden=move || recording.get()>
                <IconButton icon=Icon::Attach label="Прикрепить файл" on_press=move || {
                    spawn_local(async move {
                        match api::pick_file("").await {
                            Ok(Some(file)) => offer(app, chat.get_value(), draft, file),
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
                                    offer(app, chat.get_value(), draft, file);
                                }
                            });
                        }
                    }
                ></textarea>
                <span class="menu-anchor">
                    <IconButton icon=Icon::Smile label="Эмодзи и стикеры" active=stickers on_press=move || {
                        hints.set(Vec::new());
                        stickers.set(true);
                    } />
                    <Popover open=stickers class="sticker-panel">
                        <div class="panel-tabs" role="tablist">
                            <button
                                role="tab"
                                class:selected=move || emoji_tab.get()
                                on:click=move |_| emoji_tab.set(true)
                            >"Эмодзи"</button>
                            <button
                                role="tab"
                                class:selected=move || !emoji_tab.get()
                                on:click=move |_| emoji_tab.set(false)
                            >"Стикеры"</button>
                        </div>
                        {move || if emoji_tab.get() {
                            view! {
                                // Панель остаётся открытой: эмодзи часто ставят по нескольку.
                                <EmojiPanel on_pick=move |text| edit_at_cursor(draft, false, |now, from, to| {
                                    emoji::insert(now, from, to, text)
                                }) />
                            }.into_any()
                        } else {
                            view! { <StickerPanel chat reply=draft.reply open=stickers /> }.into_any()
                        }}
                    </Popover>
                </span>
                {move || if can_record.get() {
                    view! {
                        <IconButton icon=Icon::Mic label="Записать голосовое" on_press=move || recording.set(true) />
                    }.into_any()
                } else {
                    view! { <IconButton icon=Icon::Send label="Отправить" class="accent" on_press=send /> }.into_any()
                }}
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

/// Запись голосового сообщения: идёт, пока эта строка на экране.
#[component]
fn Recorder(
    chat: StoredValue<OpenChat>,
    reply: RwSignal<Option<Message>>,
    open: RwSignal<bool>,
) -> impl IntoView {
    let app = app();
    // Начало записи: до него человек ещё отвечает на вопрос о доступе к микрофону.
    let started = RwSignal::new(None::<f64>);
    let now = RwSignal::new(0.0);
    let sending = RwSignal::new(false);
    let sent = StoredValue::new(false);
    app.playing.set(None);
    if app.player.with_untracked(|player| player.as_ref().is_some_and(|p| p.playing)) {
        player::control(app, "pause", 0.0);
    }
    spawn_local(async move {
        match api::call::<Value>("start_voice_note", json!({})).await {
            Ok(_) if open.try_get_untracked() == Some(true) => {
                now.try_set(js_sys::Date::now());
                started.try_set(Some(js_sys::Date::now()));
            }
            // Передумали, пока система спрашивала разрешение.
            Ok(_) => {
                let _ = api::call::<Value>("cancel_voice_note", json!({})).await;
            }
            Err(error) => {
                app.toast(true, error);
                open.try_set(false);
            }
        }
    });
    let ticking = set_interval_with_handle(
        move || {
            if !sending.get_untracked() {
                now.set(js_sys::Date::now());
            }
        },
        Duration::from_millis(200),
    );
    // Esc и «Назад» отменяют запись, а не сворачивают чат.
    app.menu.set(Some(open));
    on_cleanup(move || {
        if let Ok(ticking) = ticking {
            ticking.clear();
        }
        if app.menu.try_get_untracked().flatten() == Some(open) {
            app.menu.try_set(None);
        }
        // Закрыли чат или нажали «отменить» — запись никуда не уходит.
        if !sent.get_value() {
            spawn_local(async {
                let _ = api::call::<Value>("cancel_voice_note", json!({})).await;
            });
        }
    });
    let send = move || {
        if started.get_untracked().is_none() || sending.get_untracked() {
            return;
        }
        sending.set(true);
        sent.set_value(true);
        let (chat_id, topic_id) = chat.with_value(|c| (c.chat_id, c.topic_id));
        let reply_to = reply.get_untracked().map(|m| m.id);
        reply.set(None);
        spawn_local(async move {
            let args = json!({ "chatId": chat_id, "topicId": topic_id, "replyTo": reply_to });
            match api::call::<Message>("send_voice_note", args).await {
                Ok(message) => app.accept(message),
                Err(error) => app.toast(true, error),
            }
            open.try_set(false);
        });
    };
    view! {
        <div class="composer-row recorder" role="status">
            <IconButton icon=Icon::Trash label="Отменить запись" class="danger" on_press=move || open.set(false) />
            <span class="record-dot"></span>
            <span class="record-time">{move || match started.get() {
                Some(start) => clock((now.get() - start) / 1000.0),
                None => "Включаем микрофон…".into(),
            }}</span>
            <span class="meter"><i style=move || {
                format!("width:{}%", (app.level.with(|l| l.output) * 100.0).min(100.0))
            }></i></span>
            {move || if sending.get() {
                view! { <span class="spinner"></span> }.into_any()
            } else {
                view! { <IconButton icon=Icon::Send label="Отправить голосовое" class="accent" on_press=send /> }.into_any()
            }}
        </div>
    }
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
        assert!(is_big_emoji("👨‍👩‍👧‍👦👍🏽🇩🇪"));
        assert!(!is_big_emoji("🔥🔥🔥🔥"));
        assert!(!is_big_emoji("да"));
        assert!(!is_big_emoji("!!!"));
        assert!(!is_big_emoji("🔥 огонь"));
    }
}
