use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{Value, json};
use tgd_shared::{PluginManifest, StreamQuality, VideoSource, VideoSources};

use crate::api;
use crate::media::Viewer;
use crate::outgoing::{self, SendFile};
use crate::people::{GroupView, ProfileView};
use crate::report::Report;
use crate::settings::Settings;
use crate::state::{Action, App, Channel, Dialog, Place, Tab, app};
use crate::system::ProxyForm;
use crate::widgets::{Icon, IconButton, Toggle};

#[component]
pub fn Dialogs() -> impl IntoView {
    let app = app();
    let _ = window_event_listener(ev::keydown, move |event| {
        if event.key() == "Escape" && !event.default_prevented() {
            app.close_top();
        }
    });
    move || {
        app.dialog.get().map(|dialog| {
            let (title, class, body) = match dialog {
                Dialog::AddServer => ("Добавить сервер", "", view! { <AddServer /> }.into_any()),
                Dialog::AddChannel { server_id } => {
                    ("Новый канал", "", view! { <AddChannel server_id /> }.into_any())
                }
                Dialog::RenameChannel(channel) => {
                    ("Название канала", "", view! { <RenameChannel channel /> }.into_any())
                }
                Dialog::SendFile => (outgoing::title(app), "", view! { <SendFile /> }.into_any()),
                Dialog::Stream => ("Начать стрим", "", view! { <Stream /> }.into_any()),
                Dialog::Cameras(cameras) => {
                    ("Выберите камеру", "", view! { <Cameras cameras /> }.into_any())
                }
                Dialog::Settings(tab) => ("Настройки", "wide", view! { <Settings tab /> }.into_any()),
                Dialog::Proxy => ("Прокси", "", view! { <ProxyForm /> }.into_any()),
                Dialog::ApprovePlugin(manifest) => {
                    ("Включить плагин?", "", view! { <ApprovePlugin manifest /> }.into_any())
                }
                Dialog::Report => {
                    ("Сообщить о проблеме", "", view! { <Report /> }.into_any())
                }
                // Просмотр занимает всё окно и рамка ему не нужна.
                Dialog::Viewer { id, attachment } => {
                    return view! { <Viewer id attachment /> }.into_any();
                }
                Dialog::Profile(id) => ("Профиль", "card", view! { <ProfileView id /> }.into_any()),
                Dialog::Group(id) => {
                    ("Настройки группы", "card", view! { <GroupView id /> }.into_any())
                }
                Dialog::Folder(id) => ("Папка", "", view! { <FolderForm id /> }.into_any()),
                Dialog::Confirm(action) => {
                    (question(&action), "", view! { <Confirm action /> }.into_any())
                }
            };
            view! {
                <div class="dialog-back" on:click=move |_| app.dialog.set(None)>
                    <section
                        class=format!("dialog {class}")
                        role="dialog"
                        aria-modal="true"
                        aria-label=title
                        on:click=|event| event.stop_propagation()
                    >
                        <header>
                            <h1>{title}</h1>
                            <IconButton icon=Icon::Close label="Закрыть" on_press=move || app.dialog.set(None) />
                        </header>
                        {body}
                    </section>
                </div>
            }
            .into_any()
        })
    }
}

/// Выполняет команду и закрывает окно, если она удалась.
fn finish<T: serde::de::DeserializeOwned + 'static>(
    app: App,
    busy: RwSignal<bool>,
    command: &'static str,
    args: Value,
    then: impl FnOnce(T) + 'static,
) {
    if busy.get_untracked() {
        return;
    }
    busy.set(true);
    spawn_local(async move {
        match api::call(command, args).await {
            Ok(value) => {
                app.dialog.set(None);
                then(value);
            }
            Err(error) => {
                app.toast(true, error);
                busy.try_set(false);
            }
        }
    });
}

#[component]
fn AddServer() -> impl IntoView {
    let app = app();
    let (title, link, busy) =
        (RwSignal::new(String::new()), RwSignal::new(String::new()), RwSignal::new(false));
    let open = move |server_id: i64| {
        app.reload();
        app.go(Place::Server(server_id));
    };
    view! {
        <form on:submit=move |event| {
            event.prevent_default();
            finish(app, busy, "create_server", json!({ "title": title.get_untracked() }), open);
        }>
            <label>"Название нового сервера" <input maxlength="128" autofocus bind:value=title /></label>
            <small>"В Telegram появится группа с темами: каждая тема — текстовый канал."</small>
            <button disabled=move || busy.get() || title.with(|t| t.trim().is_empty())>"Создать"</button>
        </form>
        <div class="or">"или"</div>
        <form on:submit=move |event| {
            event.prevent_default();
            finish(app, busy, "join_server", json!({ "link": link.get_untracked() }), open);
        }>
            <label>"Ссылка на группу" <input placeholder="https://t.me/+…" bind:value=link /></label>
            <button class="secondary" disabled=move || busy.get() || link.with(|t| t.trim().is_empty())>
                "Вступить"
            </button>
        </form>
    }
}

#[component]
fn AddChannel(server_id: i64) -> impl IntoView {
    let app = app();
    let (name, voice, busy) =
        (RwSignal::new(String::new()), RwSignal::new(false), RwSignal::new(false));
    view! {
        <form on:submit=move |event| {
            event.prevent_default();
            let args = json!({
                "serverId": server_id,
                "name": name.get_untracked(),
                "voice": voice.get_untracked(),
            });
            finish(app, busy, "create_channel", args, move |id: i32| app.expect_channel(server_id, id));
        }>
            <div class="segments">
                <button type="button" class:selected=move || !voice.get() on:click=move |_| voice.set(false)>
                    "Текстовый"
                </button>
                <button type="button" class:selected=move || voice.get() on:click=move |_| voice.set(true)>
                    "Голосовой"
                </button>
            </div>
            <label>"Название" <input maxlength="60" autofocus bind:value=name /></label>
            <Show when=move || voice.get()>
                <small>
                    "В группе Telegram может идти только один звонок, поэтому для канала появится отдельная группа. TgDisco прячет её внутрь сервера, а в Telegram убирает в архив без звука."
                </small>
            </Show>
            <button disabled=move || busy.get() || name.with(|n| n.trim().is_empty())>
                {move || if busy.get() { "Создаём…" } else { "Создать" }}
            </button>
        </form>
    }
}

#[component]
fn RenameChannel(channel: Channel) -> impl IntoView {
    let app = app();
    let Channel { server_id, topic_id, voice, name: old, .. } = channel;
    let (name, busy) = (RwSignal::new(old.clone()), RwSignal::new(false));
    let same = move || name.with(|n| n.trim().is_empty() || n.trim() == old);
    let note = match (topic_id, voice) {
        (None, false) => {
            "Пока в этой группе один канал без имени. Чтобы его назвать, TgDisco включит в группе темы: их увидят все участники, и в самом Telegram тоже. Выключить темы можно в настройках группы."
        }
        (None, true) => {
            "Это главный видеочат группы, имя хранится в нём самом. Если видеочат полностью завершить в Telegram, канал снова станет называться «Общий»."
        }
        _ => "Новое название увидят все участники, и в самом Telegram тоже.",
    };
    view! {
        <form on:submit=move |event| {
            event.prevent_default();
            let args = json!({
                "serverId": server_id,
                "topicId": topic_id,
                "voice": voice,
                "name": name.get_untracked(),
            });
            finish(app, busy, "rename_channel", args, move |_: Value| app.load_channels(server_id, false));
        }>
            <label>"Название" <input maxlength="60" autofocus bind:value=name /></label>
            <small>{note}</small>
            <button disabled=move || busy.get() || same()>
                {move || if busy.get() { "Сохраняем…" } else { "Сохранить" }}
            </button>
        </form>
    }
}

#[component]
fn Stream() -> impl IntoView {
    let app = app();
    app.load_devices();
    let sources = RwSignal::new(None::<Vec<VideoSource>>);
    let (chosen, busy) = (RwSignal::new(String::new()), RwSignal::new(false));
    let picked = RwSignal::new(None::<String>);
    spawn_local(async move {
        match api::call::<VideoSources>("video_sources", json!({})).await {
            Ok(found) => {
                if let Some(first) = found.screens.first() {
                    chosen.try_set(first.id.clone());
                }
                sources.try_set(Some(found.screens));
            }
            Err(error) => {
                app.toast(true, error);
                sources.try_set(Some(Vec::new()));
            }
        }
    });
    let loopbacks = move || app.devices.get().loopbacks;
    // Пока не выбрали сами, звук берём оттуда, где он сейчас играет.
    let from = Memo::new(move |_| {
        let list = loopbacks();
        let known = picked.get().filter(|id| list.iter().any(|d| d.id == *id));
        let usual = || list.iter().find(|d| d.is_default).or(list.first()).map(|d| d.id.clone());
        known.or_else(usual)
    });
    let sound = Signal::derive(move || app.settings.with(|s| s.stream_sound));
    let echo = app.platform.with_untracked(|p| p.os == "linux");
    view! {
        <form on:submit=move |event| {
            event.prevent_default();
            let args = json!({
                "device": chosen.get_untracked(),
                "quality": app.settings.with_untracked(|s| s.stream),
                "systemAudio": from.get_untracked().filter(|_| sound.get_untracked()),
            });
            finish(app, busy, "start_screen", args, |_: Value| {});
        }>
            <h3>"Что показать"</h3>
            {move || match sources.get() {
                None => view! { <div class="spinner"></div> }.into_any(),
                Some(list) if list.is_empty() => {
                    view! { <p class="hint">"Система не дала ни экранов, ни окон для показа."</p> }.into_any()
                }
                Some(list) => view! {
                    <div class="devices">
                        {list.into_iter().map(|source| {
                            let (id, shown) = (source.id.clone(), source.id);
                            view! {
                                <button
                                    type="button"
                                    class:selected=move || chosen.with(|c| *c == shown)
                                    on:click=move |_| chosen.set(id.clone())
                                >{source.name}</button>
                            }
                        }).collect_view()}
                    </div>
                }.into_any(),
            }}
            <h3>"Качество"</h3>
            <QualityChoice />
            <Show when=move || !loopbacks().is_empty()>
                <h3>"Звук"</h3>
                <div class="group">
                    <Toggle
                        label="Стрим со звуком"
                        hint=if echo {
                            "Зрители услышат весь звук компьютера, а вместе с ним и самих себя: отделить разговор Linux не даёт."
                        } else {
                            "Зрители услышат игру, музыку и видео. Сам разговор в стрим не попадёт."
                        }
                        value=sound
                        on_change=move |on| app.change(|s| s.stream_sound = on)
                    />
                    <Show when=move || { sound.get() && loopbacks().len() > 1 }>
                        <label class="row">
                            <span class="row-text">"Откуда звук"</span>
                            <select on:change=move |event| picked.set(Some(event_target_value(&event)))>
                                {move || loopbacks().into_iter().map(|d| {
                                    let selected = from.get().as_ref() == Some(&d.id);
                                    view! { <option value=d.id selected=selected>{d.name}</option> }
                                }).collect_view()}
                            </select>
                        </label>
                    </Show>
                </div>
            </Show>
            <button disabled=move || busy.get() || chosen.with(String::is_empty)>
                {move || if busy.get() { "Запускаем…" } else { "В эфир" }}
            </button>
        </form>
    }
}

#[component]
pub fn QualityChoice() -> impl IntoView {
    let app = app();
    view! {
        <div class="chips">
            {StreamQuality::ALL.map(|quality| view! {
                <button
                    type="button"
                    class:selected=move || app.settings.with(|s| s.stream == quality)
                    on:click=move |_| app.change(|s| s.stream = quality)
                >{quality.label()}</button>
            }).collect_view()}
        </div>
    }
}

#[component]
fn Cameras(cameras: Vec<VideoSource>) -> impl IntoView {
    let app = app();
    let busy = RwSignal::new(false);
    view! {
        <div class="devices">
            {cameras.into_iter().map(|camera| {
                let id = camera.id;
                view! {
                    <button on:click=move |_| {
                        finish(app, busy, "set_camera", json!({ "device": id }), |_: Value| {});
                    }>{camera.name}</button>
                }
            }).collect_view()}
        </div>
    }
}

#[component]
fn ApprovePlugin(manifest: PluginManifest) -> impl IntoView {
    let app = app();
    let busy = RwSignal::new(false);
    let id = manifest.id.clone();
    let harmless = manifest.permissions.is_empty() && manifest.hosts.is_empty();
    view! {
        <p>
            <strong>{manifest.name.clone()}</strong> " " {manifest.version.clone()}
            {(!manifest.author.is_empty()).then(|| format!(", автор — {}", manifest.author))}
        </p>
        <p>{manifest.description.clone()}</p>
        {if harmless {
            view! { <p>"Особых прав плагин не просит."</p> }.into_any()
        } else {
            view! {
                <p>"Плагин сможет:"</p>
                <ul class="permissions">
                    {manifest.permissions.iter().map(|p| view! { <li>{p.description()}</li> }).collect_view()}
                    {(!manifest.hosts.is_empty()).then(|| view! {
                        <li>"Обмениваться данными с: " {manifest.hosts.join(", ")}</li>
                    })}
                </ul>
                <p class="hint">"Включайте только те плагины, автору которых доверяете."</p>
            }.into_any()
        }}
        <div class="buttons">
            <button class="secondary" on:click=move |_| app.dialog.set(Some(plugins_tab()))>"Не сейчас"</button>
            <button disabled=move || busy.get() on:click=move |_| {
                let args = json!({ "id": id, "enabled": true });
                finish(app, busy, "set_plugin_enabled", args, move |_: Value| {
                    app.dialog.set(Some(plugins_tab()));
                });
            }>"Включить"</button>
        </div>
    }
}

fn plugins_tab() -> Dialog {
    Dialog::Settings(Some(Tab::Plugins))
}

fn question(action: &Action) -> &'static str {
    match action {
        Action::Leave { .. } => "Выйти из группы?",
        Action::Remove { ban: false, .. } => "Удалить из группы?",
        Action::Remove { ban: true, .. } => "Заблокировать в группе?",
        Action::Block(_) => "Заблокировать?",
        Action::DeleteMessage { .. } => "Удалить сообщение?",
        Action::EndSession(Some(_)) => "Завершить сеанс?",
        Action::EndSession(None) => "Завершить остальные сеансы?",
        Action::DisconnectSites => "Отключить все сайты?",
        Action::RemovePhoto => "Убрать фото?",
        Action::ResetNotifications => "Сбросить уведомления?",
        Action::ResetSettings => "Вернуть настройки к исходным?",
        Action::LogOut => "Выйти из аккаунта?",
    }
}

#[component]
fn Confirm(action: Action) -> impl IntoView {
    let app = app();
    let busy = RwSignal::new(false);
    let (text, label) = match &action {
        Action::Leave { title, .. } => {
            (format!("Вы выйдете из «{title}». Вернуться можно будет по приглашению."), "Выйти")
        }
        Action::Remove { user, ban: false, .. } => (
            format!("{} больше не будет в группе, но сможет вернуться по ссылке.", user.name),
            "Удалить",
        ),
        Action::Remove { user, ban: true, .. } => (
            format!("{} не сможет вернуться, пока запрет не снимут в Telegram.", user.name),
            "Заблокировать",
        ),
        Action::Block(user) => {
            (format!("{} не сможет писать вам и звонить.", user.name), "Заблокировать")
        }
        Action::DeleteMessage { .. } => ("Оно исчезнет у всех.".into(), "Удалить"),
        Action::EndSession(Some(device)) => (
            format!("{} на «{}» выйдет из вашего аккаунта.", device.app, device.device),
            "Завершить",
        ),
        Action::EndSession(None) => (
            "Все устройства, кроме этого, выйдут из вашего аккаунта, в том числе сам Telegram."
                .into(),
            "Завершить",
        ),
        Action::DisconnectSites => (
            "На сайтах, куда вы входили через Telegram, придётся войти заново.".into(),
            "Отключить",
        ),
        Action::RemovePhoto => (
            "Нынешнее фото удалится из профиля. Если раньше стояло другое, покажется оно.".into(),
            "Убрать",
        ),
        Action::ResetNotifications => (
            "Все чаты, группы и каналы снова будут со звуком, исключения пропадут. Это подействует и в самом Telegram."
                .into(),
            "Сбросить",
        ),
        Action::ResetSettings => (
            "Вид, звук, клавиши, уведомления этого устройства и остальное станут такими, как после установки. Аккаунт, папки, плагины и прокси останутся."
                .into(),
            "Вернуть",
        ),
        Action::LogOut => {
            ("С этого устройства сотрутся сессия и загруженные файлы.".into(), "Выйти")
        }
    };
    let run = move |_| match action.clone() {
        Action::Leave { id, .. } => {
            finish(app, busy, "leave_server", json!({ "serverId": id }), move |_: Value| {
                app.go(Place::Home);
                app.reload();
            });
        }
        Action::Remove { group, user, ban } => {
            let args = json!({ "id": group, "userId": user.id, "ban": ban });
            finish(app, busy, "remove_member", args, move |_: Value| {
                app.members.update(|members| members.retain(|m| m.id != user.id));
            });
        }
        Action::Block(user) => {
            let args = json!({ "userId": user.id, "blocked": true });
            finish(app, busy, "set_blocked", args, |_: Value| {});
        }
        Action::DeleteMessage { chat, id } => {
            let args = json!({ "chatId": chat, "id": id });
            finish(app, busy, "delete_message", args, move |_: Value| {
                app.messages.update(|messages| messages.retain(|m| m.id != id));
            });
        }
        Action::EndSession(device) => {
            let args = json!({ "id": device.map(|d| d.id) });
            finish(app, busy, "end_session", args, move |_: Value| {
                app.dialog.set(Some(Dialog::Settings(Some(Tab::Devices))));
            });
        }
        Action::DisconnectSites => {
            finish(app, busy, "disconnect_site", json!({ "id": null }), move |_: Value| {
                app.dialog.set(Some(Dialog::Settings(Some(Tab::Privacy))));
            });
        }
        Action::RemovePhoto => {
            finish(app, busy, "remove_own_photo", json!({}), move |_: Value| {
                app.dialog.set(Some(Dialog::Settings(Some(Tab::Account))));
            });
        }
        Action::ResetNotifications => {
            finish(app, busy, "reset_notifications", json!({}), move |_: Value| {
                app.dialog.set(Some(Dialog::Settings(Some(Tab::Notifications))));
            });
        }
        Action::ResetSettings => {
            finish(app, busy, "reset_settings", json!({}), move |settings| {
                app.settings.set(settings);
                app.toast(false, "Настройки возвращены к исходным");
            });
        }
        Action::LogOut => finish(app, busy, "log_out", json!({}), |_: Value| {}),
    };
    view! {
        <p>{text}</p>
        <div class="buttons">
            <button class="secondary" on:click=move |_| app.dialog.set(None)>"Отмена"</button>
            <button class="danger-button" disabled=move || busy.get() on:click=run>{label}</button>
        </div>
    }
}

#[component]
fn FolderForm(id: u32) -> impl IntoView {
    const HUES: [u16; 8] = [170, 210, 250, 290, 330, 10, 40, 90];
    let app = app();
    let folder = app.settings.with_untracked(|s| s.folders.iter().find(|f| f.id == id).cloned());
    let name = RwSignal::new(folder.as_ref().map(|f| f.name.clone()).unwrap_or_default());
    let hue = RwSignal::new(folder.map_or(HUES[0], |f| f.hue));
    view! {
        <form on:submit=move |event| {
            event.prevent_default();
            app.change(|s| {
                if let Some(folder) = s.folders.iter_mut().find(|f| f.id == id) {
                    folder.name = name.get_untracked().trim().into();
                    folder.hue = hue.get_untracked();
                }
            });
            app.dialog.set(None);
        }>
            <label>"Название" <input autofocus maxlength="32" placeholder="Например, Игры" bind:value=name /></label>
            <div class="hues">
                {HUES.map(|choice| view! {
                    <button
                        type="button"
                        aria-label=format!("Цвет {choice}")
                        style=format!("--hue:{choice}")
                        class:selected=move || hue.get() == choice
                        on:click=move |_| hue.set(choice)
                    ></button>
                }).collect_view()}
            </div>
            <p class="hint">"Папки есть только на этом устройстве и с папками Telegram не связаны. Серверы можно перетаскивать друг на друга или добавлять через меню."</p>
            <button>"Готово"</button>
        </form>
    }
}
