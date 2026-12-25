//! Профиль человека и настройки группы — устроены как в Telegram.

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{Value, json};
use tgd_shared::{GroupInfo, GroupMember, GroupPermissions, Profile, Role, Seen};

use crate::api;
use crate::menus::MuteItems;
use crate::sound::PersonVolume;
use crate::state::{Action, Dialog, OpenChat, Target, app};
use crate::widgets::{Avatar, Glyph, Icon, Popover, Toggle, UserAvatar};

pub fn seen(seen: Seen) -> String {
    match seen {
        Seen::Online => "в сети".into(),
        Seen::At(date) => {
            let now = js_sys::Date::now() as i64 / 1000;
            let when = minutes_ago(now - date).unwrap_or_else(|| crate::chat::moment(date));
            format!("был(а) {when}")
        }
        Seen::Recently => "был(а) недавно".into(),
        Seen::Week => "был(а) на этой неделе".into(),
        Seen::Month => "был(а) в этом месяце".into(),
        Seen::Hidden => "был(а) давно".into(),
    }
}

/// Последний час считаем в минутах, дальше понятнее время на часах.
fn minutes_ago(seconds: i64) -> Option<String> {
    let minutes = seconds / 60;
    let word = match (minutes % 10, minutes % 100) {
        (1, n) if n != 11 => "минуту",
        (2..=4, n) if !(12..=14).contains(&n) => "минуты",
        _ => "минут",
    };
    match minutes {
        ..1 => Some("только что".into()),
        1..60 => Some(format!("{minutes} {word} назад")),
        _ => None,
    }
}

/// Круглая кнопка с подписью под именем, как в Telegram.
#[component]
fn Deed(icon: Icon, #[prop(into)] label: String, on_press: impl Fn() + 'static) -> impl IntoView {
    view! {
        <button class="deed" on:click=move |_| on_press()>
            <Glyph icon />
            <span>{label}</span>
        </button>
    }
}

/// Строка сведений: значение, а под ним — что это. Нажатие копирует.
#[component]
fn Fact(icon: Icon, #[prop(into)] value: String, label: &'static str) -> impl IntoView {
    let app = app();
    let copied = value.clone();
    view! {
        <button class="fact" title="Скопировать" on:click=move |_| app.copy(copied.clone())>
            <Glyph icon />
            <span><span class="fact-value">{value}</span><small>{label}</small></span>
        </button>
    }
}

#[component]
pub fn ProfileView(id: i64) -> impl IntoView {
    let app = app();
    let profile = RwSignal::new(None::<Profile>);
    app.fetch("profile", json!({ "userId": id }), move |loaded: Profile| {
        profile.try_set(Some(loaded));
    });
    let me = app.me().is_some_and(|me| me.id == id);
    let talking =
        move || app.voice.with(|v| v.participants.iter().any(|p| p.user.id == id && !p.me));
    move || {
        let Some(Profile {
            user,
            about,
            phone,
            seen: when,
            common_groups,
            contact,
            blocked,
            muted,
        }) = profile.get()
        else {
            return view! { <div class="spinner"></div> }.into_any();
        };
        let mute = RwSignal::new(false);
        let can_call = !user.bot && id != crate::calls::SERVICE;
        let (title, blocking) = (user.name.clone(), user.clone());
        view! {
            <div class="profile-head">
                <UserAvatar user=user.clone() />
                <h2>{user.name.clone()} {user.bot.then(|| view! { <small class="tag">"бот"</small> })}</h2>
                <small class:accent={when == Seen::Online}>{if user.bot { "бот".into() } else { seen(when) }}</small>
            </div>
            {(!me).then(|| view! {
                <div class="deeds">
                    <Deed icon=Icon::Chat label="Написать" on_press=move || app.write_to(OpenChat::person(id, title.clone())) />
                    {can_call.then(|| view! {
                        <Deed icon=Icon::Call label="Позвонить" on_press=move || {
                            app.dialog.set(None);
                            crate::calls::call(app, id, false);
                        } />
                    })}
                    <span class="menu-anchor">
                        <Deed
                            icon=if muted { Icon::BellOff } else { Icon::Bell }
                            label=if muted { "Без звука" } else { "Звук" }
                            on_press=move || mute.set(true)
                        />
                        <Popover open=mute class="menu">
                            <div on:click=move |_| mute.set(false)><MuteItems chat=id topic=None muted /></div>
                        </Popover>
                    </span>
                </div>
            })}
            <Show when=talking>
                <PersonVolume id label="Громкость голоса" />
            </Show>
            <div class="facts">
                {phone.map(|phone| view! { <Fact icon=Icon::Phone value=phone label="Телефон" /> })}
                {(!about.is_empty()).then(|| view! { <Fact icon=Icon::Info value=about label="О себе" /> })}
                {user.username.clone().map(|name| view! {
                    <Fact icon=Icon::Link value=format!("@{name}") label="Имя пользователя" />
                })}
                {(common_groups > 0).then(|| view! {
                    <div class="fact"><Glyph icon=Icon::Users /><span>"Общих групп: " {common_groups}</span></div>
                })}
                {contact.then(|| view! {
                    <div class="fact"><Glyph icon=Icon::User /><span>"В ваших контактах"</span></div>
                })}
            </div>
            {(!me).then(|| view! {
                <button class="fact danger" on:click=move |_| {
                    if blocked {
                        app.fetch("set_blocked", json!({ "userId": id, "blocked": false }), move |_: Value| {
                            profile.update(|p| if let Some(p) = p { p.blocked = false });
                        });
                    } else {
                        app.dialog.set(Some(Dialog::Confirm(Action::Block(blocking.clone()))));
                    }
                }>
                    <Glyph icon=Icon::Ban />
                    <span>{if blocked { "Разблокировать" } else { "Заблокировать" }}</span>
                </button>
            })}
        }
        .into_any()
    }
}

#[component]
pub fn GroupView(id: i64) -> impl IntoView {
    let app = app();
    let info = RwSignal::new(None::<GroupInfo>);
    let members = RwSignal::new(None::<Vec<GroupMember>>);
    app.fetch("group", json!({ "id": id }), move |loaded: GroupInfo| {
        info.try_set(Some(loaded));
    });
    app.fetch("group_members", json!({ "id": id }), move |loaded: Vec<GroupMember>| {
        members.try_set(Some(loaded));
    });
    // Поля правим локально, иначе каждая буква перерисовывала бы всё окно.
    let ready = Memo::new(move |_| info.with(Option::is_some));
    move || {
        if !ready.get() {
            return view! { <div class="spinner"></div> }.into_any();
        }
        let Some(group) = info.get_untracked() else { return ().into_any() };
        let (title, about) =
            (RwSignal::new(group.title.clone()), RwSignal::new(group.about.clone()));
        let (old_title, old_about) = (group.title.clone(), group.about.clone());
        let mute = RwSignal::new(false);
        let muted = Memo::new(move |_| {
            app.overview.with(|o| o.servers.iter().any(|s| s.id == id && s.muted))
        });
        let archived = Memo::new(move |_| {
            app.overview.with(|o| o.servers.iter().any(|s| s.id == id && s.archived))
        });
        let leaving = group.title.clone();
        let avatar = RwSignal::new(group.avatar.clone());
        let save = move |event: leptos::ev::SubmitEvent| {
            event.prevent_default();
            let (new_title, new_about) = (title.get_untracked(), about.get_untracked());
            let renamed = new_title.trim() != old_title;
            let described = new_about.trim() != old_about;
            spawn_local(async move {
                let mut answer = Ok(Value::Null);
                if renamed {
                    answer =
                        api::call("rename_group", json!({ "id": id, "title": new_title })).await;
                }
                if described && answer.is_ok() {
                    answer =
                        api::call("describe_group", json!({ "id": id, "about": new_about })).await;
                }
                match answer {
                    Ok(_) => {
                        app.toast(false, "Сохранено");
                        app.reload();
                    }
                    Err(error) => app.toast(true, error),
                }
            });
        };
        view! {
            <div class="profile-head">
                {move || view! { <Avatar id name=title.get_untracked() key=avatar.get() /> }}
                <h2>{group.title.clone()}</h2>
                <small>{people(group.members)}</small>
            </div>
            <div class="deeds">
                <span class="menu-anchor">
                    {move || view! {
                        <Deed
                            icon=if muted.get() { Icon::BellOff } else { Icon::Bell }
                            label=if muted.get() { "Без звука" } else { "Звук" }
                            on_press=move || mute.set(true)
                        />
                    }}
                    <Popover open=mute class="menu">
                        {move || view! {
                            <div on:click=move |_| mute.set(false)>
                                <MuteItems chat=id topic=None muted=muted.get() />
                            </div>
                        }}
                    </Popover>
                </span>
                {group.can_invite.then(|| view! {
                    <Deed icon=Icon::Link label="Пригласить" on_press=move || {
                        app.fetch("invite_link", json!({ "chatId": id }), move |link: String| app.copy(link));
                    } />
                })}
                {move || view! {
                    <Deed
                        icon=Icon::Archive
                        label=if archived.get() { "Из архива" } else { "В архив" }
                        on_press=move || app.archive(id, !archived.get_untracked())
                    />
                }}
                {group.can_edit.then(|| view! {
                    <Deed icon=Icon::Camera label="Фото" on_press=move || {
                        spawn_local(async move {
                            let Ok(Some(file)) = api::pick_file("image/jpeg,image/png").await else { return };
                            let headers = json!({ "x-chat": id.to_string(), "x-name": file.name });
                            match api::call_bytes::<Value>("set_group_photo", file.data, headers).await {
                                Ok(_) => {
                                    app.reload();
                                    if let Ok(new) = api::call::<GroupInfo>("group", json!({ "id": id })).await {
                                        avatar.try_set(new.avatar);
                                    }
                                }
                                Err(error) => app.toast(true, error),
                            }
                        });
                    } />
                })}
            </div>
            {if group.can_edit {
                view! {
                    <form on:submit=save>
                        <label>"Название" <input maxlength="128" bind:value=title /></label>
                        <label>"Описание" <textarea rows="2" maxlength="255" bind:value=about></textarea></label>
                        <div class="buttons"><button>"Сохранить"</button></div>
                    </form>
                }.into_any()
            } else {
                view! {
                    <div class="facts">
                        {(!group.about.is_empty()).then(|| view! {
                            <Fact icon=Icon::Info value=group.about.clone() label="Описание" />
                        })}
                    </div>
                }.into_any()
            }}
            {group.username.clone().map(|name| view! {
                <div class="facts"><Fact icon=Icon::Link value=format!("https://t.me/{name}") label="Ссылка" /></div>
            })}
            {(group.supergroup && group.owner).then(|| view! {
                <Toggle
                    label="Темы"
                    hint="С ними в группе может быть сколько угодно каналов. Без них — один текстовый и один голосовой."
                    value=Signal::derive(move || info.with(|g| g.as_ref().is_some_and(|g| g.forum)))
                    on_change=move |on| {
                        app.fetch("set_forum", json!({ "id": id, "enabled": on }), move |_: Value| {
                            info.update(|g| if let Some(g) = g { g.forum = on });
                            app.reload();
                            app.load_channels(id, false);
                        });
                    }
                />
            })}
            {group.can_restrict.then(|| view! {
                <Permissions id info supergroup=group.supergroup />
            })}
            <h3>"Участники"</h3>
            <Members id members can_restrict=group.can_restrict can_promote=group.can_promote />
            <button class="fact danger" on:click=move |_| {
                app.dialog.set(Some(Dialog::Confirm(Action::Leave { id, title: leaving.clone() })));
            }>
                <Glyph icon=Icon::Leave />
                <span>"Выйти из группы"</span>
            </button>
        }
        .into_any()
    }
}

pub fn people(count: i32) -> String {
    let word = match (count % 10, count % 100) {
        (_, 11..=14) => "участников",
        (1, _) => "участник",
        (2..=4, _) => "участника",
        _ => "участников",
    };
    format!("{count} {word}")
}

type Permission = (&'static str, fn(&mut GroupPermissions) -> &mut bool);

#[component]
fn Permissions(id: i64, info: RwSignal<Option<GroupInfo>>, supergroup: bool) -> impl IntoView {
    const LIST: [Permission; 9] = [
        ("Писать сообщения", |p| &mut p.text),
        ("Отправлять файлы, фото и голосовые", |p| &mut p.media),
        ("Отправлять стикеры и GIF", |p| &mut p.stickers),
        ("Показывать превью ссылок", |p| &mut p.links),
        ("Создавать опросы", |p| &mut p.polls),
        ("Приглашать людей", |p| &mut p.invite),
        ("Закреплять сообщения", |p| &mut p.pin),
        ("Менять название и описание", |p| &mut p.info),
        ("Создавать каналы (темы)", |p| &mut p.topics),
    ];
    const SLOW: [(i32, &str); 7] = [
        (0, "Выключен"),
        (10, "10 секунд"),
        (30, "30 секунд"),
        (60, "1 минута"),
        (300, "5 минут"),
        (900, "15 минут"),
        (3600, "1 час"),
    ];
    let app = app();
    let current = move || info.with(|g| g.as_ref().map(|g| g.permissions).unwrap_or_default());
    view! {
        <details>
            <summary>"Что могут участники"</summary>
            {LIST.map(|(label, field)| view! {
                <Toggle
                    label
                    value=Signal::derive(move || *field(&mut current()))
                    on_change=move |on| {
                        let before = untrack(current);
                        let mut permissions = before;
                        *field(&mut permissions) = on;
                        info.update(|g| if let Some(g) = g { g.permissions = permissions });
                        spawn_local(async move {
                            let args = json!({ "id": id, "permissions": permissions });
                            if let Err(error) = api::call::<Value>("set_group_permissions", args).await {
                                app.toast(true, error);
                                info.try_update(|g| if let Some(g) = g { g.permissions = before });
                            }
                        });
                    }
                />
            }).collect_view()}
            {supergroup.then(|| view! {
                <label class="row">
                    <span class="row-text">"Медленный режим" <small>"Как часто один человек может писать"</small></span>
                    <select on:change=move |event| {
                        let seconds: i32 = event_target_value(&event).parse().unwrap_or(0);
                        app.act("set_slow_mode", json!({ "id": id, "seconds": seconds }));
                    }>
                        {SLOW.map(|(seconds, label)| view! {
                            <option
                                value=seconds.to_string()
                                selected=info.with_untracked(|g| g.as_ref().is_some_and(|g| g.slow_mode == seconds))
                            >{label}</option>
                        }).collect_view()}
                    </select>
                </label>
            })}
        </details>
    }
}

#[component]
fn Members(
    id: i64,
    members: RwSignal<Option<Vec<GroupMember>>>,
    can_restrict: bool,
    can_promote: bool,
) -> impl IntoView {
    let app = app();
    let search = RwSignal::new(String::new());
    let found = move || {
        let wanted = search.get().to_lowercase();
        let mut list = members.get().unwrap_or_default();
        list.retain(|m| {
            let name = m.user.username.as_deref().unwrap_or_default().to_lowercase();
            m.user.name.to_lowercase().contains(&wanted) || name.contains(&wanted)
        });
        list
    };
    let promote = move |user: i64, admin: bool| {
        let args = json!({ "id": id, "userId": user, "admin": admin });
        app.fetch("set_admin", args, move |_: Value| {
            members.try_update(|list| {
                let list = list.iter_mut().flatten();
                list.filter(|m| m.user.id == user)
                    .for_each(|m| m.role = if admin { Role::Admin } else { Role::Member });
            });
        });
    };
    view! {
        <Show when=move || members.with(|m| m.as_ref().is_some_and(|m| m.len() > 12))>
            <input placeholder="Найти участника" bind:value=search />
        </Show>
        <Show when=move || members.with(Option::is_none)><div class="spinner"></div></Show>
        <div class="group-members">
            <For each=found key=|m| (m.user.id, m.role as u8, m.user.online()) let:member>
                {
                    let GroupMember { user, role, title } = member;
                    let me = app.me().is_some_and(|me| me.id == user.id);
                    let (opened, menu, removed) = (user.id, user.clone(), user.clone());
                    let badge = title.unwrap_or_else(|| match role {
                        Role::Owner => "владелец".into(),
                        Role::Admin => "админ".into(),
                        Role::Member => String::new(),
                    });
                    view! {
                        <div class="member" on:contextmenu=move |event| {
                            app.show_menu(&event, Target::Person { user: menu.clone(), group: Some(id) });
                        }>
                            <button class="member-open" on:click=move |_| app.dialog.set(Some(Dialog::Profile(opened)))>
                                <span class="with-status" class:online=user.online()><UserAvatar user=user.clone() /></span>
                                <span>{user.name.clone()}</span>
                            </button>
                            {(!badge.is_empty()).then(|| view! { <small class="tag">{badge}</small> })}
                            {(can_promote && !me && role != Role::Owner).then(|| view! {
                                <button class="link" on:click=move |_| promote(opened, role != Role::Admin)>
                                    {if role == Role::Admin { "Снять админа" } else { "Сделать админом" }}
                                </button>
                            })}
                            {(can_restrict && !me && role == Role::Member).then(|| view! {
                                <button class="link danger" on:click=move |_| {
                                    let user = removed.clone();
                                    app.dialog.set(Some(Dialog::Confirm(Action::Remove { group: id, user, ban: false })));
                                }>"Удалить"</button>
                            })}
                        </div>
                    }
                }
            </For>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::{minutes_ago, people};

    #[test]
    fn the_last_hour_is_told_in_minutes() {
        let ago = |seconds| minutes_ago(seconds);
        assert_eq!(ago(-70).as_deref(), Some("только что"), "часы компьютера отстали");
        assert_eq!(ago(59).as_deref(), Some("только что"));
        assert_eq!(ago(60).as_deref(), Some("1 минуту назад"));
        assert_eq!(ago(3 * 60 + 5).as_deref(), Some("3 минуты назад"));
        assert_eq!(ago(11 * 60).as_deref(), Some("11 минут назад"));
        assert_eq!(ago(59 * 60 + 59).as_deref(), Some("59 минут назад"));
        assert_eq!(ago(3600), None);
    }

    #[test]
    fn counts_are_declined() {
        assert_eq!(people(1), "1 участник");
        assert_eq!(people(3), "3 участника");
        assert_eq!(people(11), "11 участников");
        assert_eq!(people(112), "112 участников");
        assert_eq!(people(121), "121 участник");
    }
}
