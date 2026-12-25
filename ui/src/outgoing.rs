//! Предпросмотр файла перед отправкой: что уйдёт и с какой подписью.

use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;
use tgd_shared::Message;
use wasm_bindgen::JsCast;

use crate::api::{self, PickedFile};
use crate::chat::{enter_sends, file_size};
use crate::state::{App, Dialog, OpenChat, app};
use crate::widgets::{Glyph, Icon, Toggle};

const MAX_FILE: u32 = 200 * 1024 * 1024;
/// Больше Telegram принимает только файлом.
const MAX_PHOTO: u32 = 10 * 1024 * 1024;

/// Файл, который ждёт подписи.
#[derive(Clone)]
pub struct Outgoing {
    id: u64,
    chat: OpenChat,
    file: PickedFile,
    /// Подпись — это текст, набранный в чате: передумали отправлять, и он остаётся на месте.
    text: RwSignal<String>,
    reply: RwSignal<Option<Message>>,
}

impl Outgoing {
    fn is_photo(&self) -> bool {
        matches!(self.file.mime.as_str(), "image/jpeg" | "image/png" | "image/webp")
            && self.file.data.length() < MAX_PHOTO
    }
}

pub fn offer(
    app: App,
    chat: OpenChat,
    file: PickedFile,
    text: RwSignal<String>,
    reply: RwSignal<Option<Message>>,
) {
    if chat.closed {
        return app.toast(true, "Канал закрыт для сообщений");
    }
    if file.data.length() == 0 {
        return app.toast(true, "Файл пустой");
    }
    if file.data.length() > MAX_FILE {
        return app.toast(true, "Файлы больше 200 МБ отправляйте через сам Telegram");
    }
    app.outgoing.set_value(Some(Outgoing { id: app.next_id(), chat, file, text, reply }));
    app.dialog.set(Some(Dialog::SendFile));
}

pub fn title(app: App) -> &'static str {
    let mime = app.outgoing.with_value(|o| o.as_ref().map(|o| o.file.mime.clone()));
    match mime.unwrap_or_default().split('/').next() {
        Some("image") => "Отправить фото",
        Some("video") => "Отправить видео",
        _ => "Отправить файл",
    }
}

fn send(app: App, outgoing: &Outgoing, plain: bool) {
    let Outgoing { chat, file, text, reply, .. } = outgoing.clone();
    let caption = text.try_get_untracked().unwrap_or_default();
    text.try_set(String::new());
    let mut headers = json!({
        "x-chat": chat.chat_id.to_string(),
        "x-name": file.name,
        "x-caption": caption,
        "x-plain": plain.to_string(),
    });
    let reply_to = reply.try_get_untracked().flatten().map(|m| m.id);
    for (name, value) in [("x-topic", chat.topic_id), ("x-reply", reply_to)] {
        if let Some(value) = value {
            headers[name] = value.to_string().into();
        }
    }
    reply.try_set(None);
    app.toast(false, format!("Отправляем {}", file.name));
    spawn_local(async move {
        match api::call_bytes::<Message>("send_file", file.data, headers).await {
            Ok(message) => app.accept(message),
            Err(error) => {
                app.toast(true, error);
                // Подпись жалко терять вместе с неудачной отправкой.
                text.try_update(|text| {
                    if text.is_empty() {
                        *text = caption;
                    }
                });
            }
        }
    });
}

#[component]
pub fn SendFile() -> impl IntoView {
    let app = app();
    let Some(outgoing) = app.outgoing.with_value(Clone::clone) else { return ().into_any() };
    let (id, text, reply) = (outgoing.id, outgoing.text, outgoing.reply);
    let (name, size) = (outgoing.file.name.clone(), u64::from(outgoing.file.data.length()));
    let mime = outgoing.file.mime.clone();
    let photo = outgoing.is_photo();
    let url = api::object_url(&outgoing.file.data, &mime);
    let forget = url.clone();
    on_cleanup(move || {
        api::revoke_url(&forget);
        // Вместо этого файла могли уже вставить другой.
        app.outgoing.update_value(|now| {
            if now.as_ref().is_some_and(|now| now.id == id) {
                *now = None;
            }
        });
    });
    let plain = RwSignal::new(false);
    let unknown = RwSignal::new(false);
    let (chat, waiting) = (outgoing.chat.clone(), StoredValue::new_local(outgoing));
    let send = move || {
        waiting.with_value(|outgoing| send(app, outgoing, plain.get_untracked()));
        app.dialog.set(None);
    };
    let input = NodeRef::<html::Textarea>::new();
    // На телефоне клавиатура сразу закрыла бы саму картинку.
    if !app.platform.with_untracked(|p| p.mobile) {
        request_animation_frame(move || {
            if let Some(input) = input.try_get_untracked().flatten() {
                let _ = input.focus();
            }
        });
    }
    let kind = mime.split('/').next().unwrap_or_default().to_owned();
    view! {
        <div class="outgoing">
            {move || match kind.as_str() {
                "image" if !unknown.get() => view! {
                    <img src=url.clone() alt="Предпросмотр" on:error=move |_| unknown.set(true) />
                }.into_any(),
                "video" if !unknown.get() => view! {
                    <video src=url.clone() controls muted on:error=move |_| unknown.set(true)></video>
                }.into_any(),
                _ => view! { <Glyph icon=Icon::Attach /> }.into_any(),
            }}
            <small>{name} " · " {file_size(size)}</small>
        </div>
        {photo.then(|| view! {
            <Toggle
                label="Без сжатия"
                hint="Уйдёт файлом, в исходном качестве."
                value=plain
                on_change=move |on| plain.set(on)
            />
        })}
        {move || reply.get().map(|message| view! {
            <small class="outgoing-reply">"В ответ: " {message.author.name}</small>
        })}
        <textarea
            node_ref=input
            rows="2"
            maxlength="1024"
            placeholder="Подпись, если нужна"
            aria-label="Подпись"
            prop:value=move || text.get()
            on:input=move |event| text.set(event_target_value(&event))
            on:keydown=move |event| {
                if enter_sends(app, &event) {
                    event.prevent_default();
                    send();
                }
            }
            on:paste=move |event| {
                let event: &web_sys::ClipboardEvent = event.unchecked_ref();
                let Some(transfer) = event.clipboard_data() else { return };
                if transfer.files().is_some_and(|files| files.length() > 0) {
                    event.prevent_default();
                    let chat = chat.clone();
                    spawn_local(async move {
                        if let Some(file) = api::transferred_file(transfer.into()).await {
                            offer(app, chat, file, text, reply);
                        }
                    });
                }
            }
        ></textarea>
        <div class="buttons">
            <button class="secondary" on:click=move |_| app.dialog.set(None)>"Отмена"</button>
            <button on:click=move |_| send()>"Отправить"</button>
        </div>
    }
    .into_any()
}
