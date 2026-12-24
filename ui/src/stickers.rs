//! Панель стикеров: недавние, избранные и добавленные наборы.

use leptos::prelude::*;
use serde_json::json;
use tgd_shared::{Message, Sticker, StickerSet};

use crate::api;
use crate::state::{OpenChat, app};

#[component]
pub fn StickerPanel(
    chat: StoredValue<OpenChat>,
    reply: RwSignal<Option<Message>>,
    open: RwSignal<bool>,
) -> impl IntoView {
    let app = app();
    let sets = RwSignal::new(None::<Vec<StickerSet>>);
    let chosen = RwSignal::new(None::<String>);
    let stickers = RwSignal::new(None::<Vec<Sticker>>);
    let pick = move |id: String| {
        chosen.set(Some(id.clone()));
        stickers.set(None);
        app.fetch("sticker_set", json!({ "id": id }), move |list: Vec<Sticker>| {
            if chosen.try_get_untracked().flatten() != Some(id) {
                return;
            }
            // Недавних у нового человека нет — сразу показываем первый набор.
            if list.is_empty()
                && let Some(next) = sets.with_untracked(|s| next_set(s.as_deref(), chosen))
            {
                chosen.set(Some(next));
                return;
            }
            stickers.try_set(Some(list));
        });
    };
    // Выбор мог смениться и сам, если набор оказался пустым.
    Effect::new(move |previous: Option<Option<String>>| {
        let now = chosen.get();
        if let Some(id) = &now
            && previous.is_some_and(|p| p.is_some() && p != now)
            && stickers.with_untracked(Option::is_none)
        {
            pick(id.clone());
        }
        now
    });
    app.fetch("sticker_sets", json!({}), move |list: Vec<StickerSet>| {
        let first = list.first().map(|set| set.id.clone());
        sets.try_set(Some(list));
        if let Some(first) = first {
            pick(first);
        }
    });
    let send = move |id: String| {
        open.set(false);
        let (chat_id, topic_id) = chat.with_value(|c| (c.chat_id, c.topic_id));
        let reply_to = reply.get_untracked().map(|m| m.id);
        reply.set(None);
        let args = json!({ "chatId": chat_id, "topicId": topic_id, "replyTo": reply_to, "id": id });
        app.fetch("send_sticker", args, move |message: Message| app.accept(message));
    };
    view! {
        <div class="sticker-tabs" role="tablist">
            <For each=move || sets.get().unwrap_or_default() key=|set| set.id.clone() let:set>
                {
                    let (id, current) = (set.id.clone(), set.id.clone());
                    view! {
                        <button
                            role="tab"
                            class:selected=move || chosen.with(|c| c.as_ref() == Some(&current))
                            on:click=move |_| pick(id.clone())
                        >{set.title}</button>
                    }
                }
            </For>
        </div>
        <div class="sticker-grid">
            {move || match stickers.get() {
                None => view! { <div class="spinner"></div> }.into_any(),
                Some(list) if list.is_empty() => view! {
                    <p class="hint">"Здесь пусто. Наборы добавляются в Telegram и сразу появляются тут."</p>
                }.into_any(),
                Some(list) => list.into_iter().map(|sticker| {
                    let (id, title) = (sticker.id.clone(), sticker.emoji.clone());
                    view! {
                        <button title=title on:click=move |_| send(id.clone())>
                            <Preview sticker />
                        </button>
                    }
                }).collect_view().into_any(),
            }}
        </div>
    }
}

fn next_set(sets: Option<&[StickerSet]>, chosen: RwSignal<Option<String>>) -> Option<String> {
    let now = chosen.get_untracked()?;
    let mut rest = sets?.iter().skip_while(|set| set.id != now).skip(1);
    // Сами переходим только с «Недавних» и «Избранных»: выбранный человеком набор не меняем.
    let special = now.parse::<i64>().is_err();
    rest.next().filter(|_| special).map(|set| set.id.clone())
}

/// Картинка грузится, когда до неё долистали.
#[component]
fn Preview(sticker: Sticker) -> impl IntoView {
    let host = NodeRef::<leptos::html::Span>::new();
    let shown = RwSignal::new(false);
    let url = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        if let Some(host) = host.get() {
            api::when_visible(&host, move || {
                shown.try_set(true);
            });
        }
    });
    let key = sticker.preview;
    Effect::new(move |_| {
        if shown.get() {
            let key = key.clone();
            leptos::task::spawn_local(async move {
                if let Ok(loaded) = api::media_url(&key, "image/webp").await {
                    url.try_set(Some(loaded));
                }
            });
        }
    });
    let emoji = sticker.emoji;
    view! {
        <span class="sticker-preview" node_ref=host>
            {move || match url.get() {
                Some(url) => view! { <img src=url alt=emoji.clone() /> }.into_any(),
                None => emoji.clone().into_any(),
            }}
        </span>
    }
}
