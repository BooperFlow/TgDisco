//! Меню по правому клику или долгому нажатию: сервер, папка, диалог, человек.

use leptos::prelude::*;
use serde_json::json;
use tgd_shared::User;

use crate::calls::SERVICE;
use crate::rail;
use crate::sound::PersonVolume;
use crate::state::{Action, App, Channel, Dialog, Menu, OpenChat, Target, app};
use crate::widgets::{Glyph, Icon};

pub const MUTE_CHOICES: [(&str, Option<i32>); 3] =
    [("На час", Some(3600)), ("На 8 часов", Some(8 * 3600)), ("Насовсем", None)];

#[component]
pub fn ContextMenu() -> impl IntoView {
    let app = app();
    let close = move || app.context.set(None);
    move || {
        app.context.get().map(|Menu { x, y, target }| {
            let items = match target {
                Target::Server(id) => view! { <ServerItems id /> }.into_any(),
                Target::Folder(id) => view! { <FolderItems id /> }.into_any(),
                Target::Direct(id) => view! { <DirectItems id /> }.into_any(),
                Target::Channel(channel) => view! { <ChannelItems channel /> }.into_any(),
                Target::Person { user, group } => view! { <PersonItems user group /> }.into_any(),
            };
            // Меню у нижнего края раскрывается вверх, у правого — влево.
            let style = format!(
                "left:clamp(8px, {x}px, calc(100vw - 268px));top:min({y}px, calc(100vh - min(70vh, 380px)))"
            );
            view! {
                <div
                    class="popover-back over"
                    on:click=move |_| close()
                    on:contextmenu=move |event| {
                        event.prevent_default();
                        close();
                    }
                ></div>
                // Любой пункт закрывает меню: сначала срабатывает он сам, потом это.
                <div class="popover menu context-menu" role="menu" style=style on:click=move |_| close()>
                    {items}
                </div>
            }
        })
    }
}

#[component]
fn MenuItem(
    icon: Icon,
    #[prop(into)] label: String,
    #[prop(optional)] danger: bool,
    on_press: impl Fn() + 'static,
) -> impl IntoView {
    view! {
        <button role="menuitem" class:danger=danger on:click=move |_| on_press()>
            <Glyph icon /> {label}
        </button>
    }
}

/// Пункты «заглушить» — общие для серверов, диалогов и каналов.
#[component]
pub fn MuteItems(chat: i64, topic: Option<i32>, muted: bool) -> impl IntoView {
    let app = app();
    if muted {
        return view! {
            <MenuItem icon=Icon::Bell label="Включить уведомления" on_press=move || app.mute(chat, topic, Some(0)) />
        }
        .into_any();
    }
    view! {
        <div class="menu-group">
            <span><Glyph icon=Icon::BellOff /> "Без звука"</span>
            <div class="menu-choices">
                {MUTE_CHOICES.map(|(label, seconds)| view! {
                    <button role="menuitem" on:click=move |_| app.mute(chat, topic, seconds)>{label}</button>
                }).collect_view()}
            </div>
        </div>
    }
    .into_any()
}

#[component]
fn ArchiveItem(chat: i64, archived: bool) -> impl IntoView {
    let app = app();
    let label = if archived { "Вернуть из архива" } else { "В архив" };
    view! {
        <MenuItem icon=Icon::Archive label on_press=move || app.archive(chat, !archived) />
    }
}

pub fn new_folder(app: App, server: i64) {
    let mut id = 0;
    app.change(|s| id = rail::create(&mut s.folders, &[server]));
    app.dialog.set(Some(Dialog::Folder(id)));
}

#[component]
fn ServerItems(id: i64) -> impl IntoView {
    let app = app();
    let server = app.overview.with_untracked(|o| o.servers.iter().find(|s| s.id == id).cloned());
    let folders = app.settings.with_untracked(|s| s.folders.clone());
    let current = folders.iter().find(|f| f.servers.contains(&id)).map(|f| f.id);
    let named = |f: &tgd_shared::ServerFolder| match f.name.is_empty() {
        true => format!("Папка {}", f.id),
        false => f.name.clone(),
    };
    server.map(|server| view! {
        <MenuItem icon=Icon::Settings label="Настройки группы" on_press=move || app.dialog.set(Some(Dialog::Group(id))) />
        <MuteItems chat=id topic=None muted=server.muted />
        {(!server.archived).then(|| view! {
            <div class="menu-group">
                <span><Glyph icon=Icon::Folder /> "Папка"</span>
                <div class="menu-choices">
                    {folders.iter().filter(|f| Some(f.id) != current).map(|f| {
                        let folder = f.id;
                        view! {
                            <button role="menuitem" on:click=move |_| {
                                app.change(|s| rail::put_in(&mut s.folders, id, folder));
                            }>{named(f)}</button>
                        }
                    }).collect_view()}
                    <button role="menuitem" on:click=move |_| new_folder(app, id)>"Новая"</button>
                    {current.map(|_| view! {
                        <button role="menuitem" on:click=move |_| {
                            app.change(|s| rail::take_out(&mut s.folders, id));
                        }>"Вынуть"</button>
                    })}
                </div>
            </div>
        })}
        <ArchiveItem chat=id archived=server.archived />
        <MenuItem icon=Icon::Link label="Скопировать приглашение" on_press=move || {
            app.fetch("invite_link", json!({ "chatId": id }), move |link: String| app.copy(link));
        } />
        <MenuItem icon=Icon::Leave label="Выйти с сервера" danger=true on_press=move || {
            app.dialog.set(Some(Dialog::Confirm(Action::Leave { id, title: server.title.clone() })));
        } />
    })
}

#[component]
fn FolderItems(id: u32) -> impl IntoView {
    let app = app();
    view! {
        <MenuItem icon=Icon::Edit label="Название и цвет" on_press=move || app.dialog.set(Some(Dialog::Folder(id))) />
        <MenuItem icon=Icon::Trash label="Распустить папку" on_press=move || {
            app.change(|s| s.folders.retain(|f| f.id != id));
        } />
    }
}

#[component]
fn DirectItems(id: i64) -> impl IntoView {
    let app = app();
    let direct = app.overview.with_untracked(|o| o.directs.iter().find(|d| d.id == id).cloned());
    direct.map(|direct| view! {
        <MenuItem icon=Icon::User label="Профиль" on_press=move || app.dialog.set(Some(Dialog::Profile(id))) />
        {can_call(app, &direct.user).then(|| view! { <CallItems user=id /> })}
        <MuteItems chat=id topic=None muted=direct.muted />
        <ArchiveItem chat=id archived=direct.archived />
    })
}

#[component]
fn ChannelItems(channel: Channel) -> impl IntoView {
    let app = app();
    let Channel { server_id, topic_id, voice, muted, .. } = channel;
    let owned = app
        .overview
        .with_untracked(|o| o.servers.iter().any(|s| s.id == server_id && s.can_manage));
    let entered = move || {
        let found = app.channels.with_untracked(|c| {
            c.iter().flat_map(|c| &c.voice).find(|c| c.topic_id == topic_id).cloned()
        });
        if let Some(channel) = found {
            app.join(&channel);
        }
    };
    view! {
        {voice.then(|| view! { <MenuItem icon=Icon::Speaker label="Зайти" on_press=entered /> })}
        {(!voice).then(|| view! { <MuteItems chat=server_id topic=topic_id muted /> })}
        {owned.then(|| view! {
            <MenuItem icon=Icon::Edit label="Переименовать" on_press=move || {
                app.dialog.set(Some(Dialog::RenameChannel(channel.clone())));
            } />
        })}
    }
}

#[component]
fn CallItems(user: i64) -> impl IntoView {
    let app = app();
    view! {
        <MenuItem icon=Icon::Call label="Позвонить" on_press=move || crate::calls::call(app, user, false) />
        <MenuItem icon=Icon::Camera label="Позвонить с видео" on_press=move || crate::calls::call(app, user, true) />
    }
}

fn can_call(app: App, user: &User) -> bool {
    !user.bot && user.id != SERVICE && app.me().is_none_or(|me| me.id != user.id)
}

#[component]
fn PersonItems(user: User, group: Option<i64>) -> impl IntoView {
    let app = app();
    let id = user.id;
    let me = app.me().is_some_and(|me| me.id == id);
    let title = user.name.clone();
    let owned = group.filter(|group| {
        app.overview.with_untracked(|o| o.servers.iter().any(|s| s.id == *group && s.can_manage))
    });
    let callable = can_call(app, &user);
    // Громкость нужна чаще всего остального, поэтому она первая.
    let heard = app.voice.with_untracked(|v| {
        let person = v.participants.iter().find(|p| p.user.id == id && !p.me);
        person.map(|p| p.screen.is_some())
    });
    view! {
        {heard.map(|live| view! {
            <div class="menu-volume">
                <PersonVolume id label=user.name.clone() />
                {live.then(|| view! { <PersonVolume id label="Звук стрима" stream=true /> })}
            </div>
        })}
        <MenuItem icon=Icon::User label="Профиль" on_press=move || app.dialog.set(Some(Dialog::Profile(id))) />
        {(!me).then(|| view! {
            <MenuItem icon=Icon::Chat label="Написать" on_press=move || app.write_to(OpenChat::person(id, title.clone())) />
        })}
        {callable.then(|| view! { <CallItems user=id /> })}
        {owned.filter(|_| !me).map(|group| {
            let (kicked, banned) = (user.clone(), user.clone());
            view! {
                <MenuItem icon=Icon::Leave label="Удалить из группы" danger=true on_press=move || {
                    app.dialog.set(Some(Dialog::Confirm(Action::Remove { group, user: kicked.clone(), ban: false })));
                } />
                <MenuItem icon=Icon::Ban label="Заблокировать в группе" danger=true on_press=move || {
                    app.dialog.set(Some(Dialog::Confirm(Action::Remove { group, user: banned.clone(), ban: true })));
                } />
            }
        })}
    }
}
