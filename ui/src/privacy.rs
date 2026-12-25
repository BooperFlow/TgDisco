//! Конфиденциальность и устройства. Всё это настройки аккаунта, общие с Telegram.

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{Value, json};
use tgd_shared::{
    Audience, Device, Devices, PrivacyPeople, PrivacyRule, PrivacyTopic, Security, SecurityChange,
    User,
};

use crate::api;
use crate::state::{Action, App, Dialog, app};
use crate::widgets::{Choice, Icon, IconButton, Toggle, UserAvatar, days, terms};

const DAY: i32 = 24 * 60 * 60;

fn secure(app: App, change: SecurityChange) {
    app.act("change_security", json!({ "change": change }));
}

#[component]
pub fn PrivacyTab() -> impl IntoView {
    let app = app();
    let security = RwSignal::new(None::<Security>);
    let rules = RwSignal::new(None::<Vec<PrivacyRule>>);
    let blocked = RwSignal::new(None::<Vec<User>>);
    app.fetch("security", json!({}), move |loaded: Security| {
        security.try_set(Some(loaded));
    });
    app.fetch("privacy", json!({}), move |loaded: Vec<PrivacyRule>| {
        rules.try_set(Some(loaded));
    });
    app.fetch("blocked_people", json!({}), move |loaded: Vec<User>| {
        blocked.try_set(Some(loaded));
    });
    view! {
        <p class="hint">"Это настройки аккаунта: они действуют и в самом Telegram."</p>
        {move || match security.get() {
            None => view! { <div class="spinner"></div> }.into_any(),
            Some(security) => view! { <Protection security /> }.into_any(),
        }}
        <h3>"Кто что видит и может"</h3>
        {move || match rules.get() {
            None => view! { <div class="spinner"></div> }.into_any(),
            Some(list) => view! {
                <div class="group">
                    {list.into_iter().map(|rule| view! { <Rule rule /> }).collect_view()}
                </div>
            }.into_any(),
        }}
        <h3>"Заблокированные"</h3>
        {move || match blocked.get() {
            None => view! { <div class="spinner"></div> }.into_any(),
            Some(list) if list.is_empty() => {
                view! { <div class="group"><small>"Никого."</small></div> }.into_any()
            }
            Some(list) => view! { <div class="group">{list.into_iter().map(|user| {
                let id = user.id;
                view! {
                    <div class="row member">
                        <UserAvatar user=user.clone() />
                        <span class="row-text">{user.name}</span>
                        <button class="link" on:click=move |_| {
                            app.fetch("set_blocked", json!({ "userId": id, "blocked": false }), move |_: Value| {
                                blocked.try_update(|list| {
                                    if let Some(list) = list {
                                        list.retain(|user| user.id != id);
                                    }
                                });
                            });
                        }>"Разблокировать"</button>
                    </div>
                }
            }).collect_view()}</div> }.into_any(),
        }}
    }
}

#[component]
fn Protection(security: Security) -> impl IntoView {
    let app = app();
    let password = match (security.password, security.recovery) {
        (true, true) => "Включён. Почта для восстановления указана.",
        (true, false) => "Включён, но без почты: забытый пароль восстановить не получится.",
        (false, _) => "Выключен. С ним в аккаунт не войти по одному лишь коду из SMS.",
    };
    let history = RwSignal::new(security.history_ttl);
    let life = RwSignal::new(security.account_ttl);
    let sites = security.sites;
    view! {
        <h3>"Безопасность"</h3>
        <div class="group">
            <div class="row">
                <span class="row-text">"Облачный пароль" <small>{password}</small></span>
                <button class="link" on:click=move |_| api::open_url("tg://settings")>
                    "Изменить"
                </button>
            </div>
            <Choice
                label="Автоудаление сообщений"
                hint="Для новых чатов: сообщения исчезнут у всех через этот срок."
                options=terms(&[DAY, 7 * DAY, 30 * DAY, 0], history.get_untracked(), |s| days(s / DAY))
                value=history
                on_change=move |period| {
                    history.set(period);
                    secure(app, SecurityChange::HistoryTtl(period));
                }
            />
            <Choice
                label="Удалить мой аккаунт, если не захожу"
                hint="Вместе с аккаунтом Telegram удалит все сообщения и контакты."
                options=terms(&[30, 90, 180, 365, 548, 730], life.get_untracked(), days)
                value=life
                on_change=move |days| {
                    life.set(days);
                    secure(app, SecurityChange::AccountTtl(days));
                }
            />
        </div>
        <h3>"Новые чаты и архив"</h3>
        <div class="group">
            <Toggle
                label="Незнакомых — сразу в архив"
                hint="Новые чаты от тех, кого нет в контактах, приходят в архив и без звука."
                value=Signal::stored(security.archive_strangers)
                on_change=move |on| secure(app, SecurityChange::ArchiveStrangers(on))
            />
            <Toggle
                label="Не возвращать чаты из архива"
                hint="Чаты со звуком остаются в архиве, даже когда в них пишут."
                value=Signal::stored(security.keep_archived)
                on_change=move |on| secure(app, SecurityChange::KeepArchived(on))
            />
            {security.sensitive_can_change.then(|| view! {
                <Toggle
                    label="Показывать материалы 18+"
                    value=Signal::stored(security.sensitive)
                    on_change=move |on| secure(app, SecurityChange::Sensitive(on))
                />
            })}
        </div>
        {(!sites.is_empty()).then(|| view! {
            <h3>"Сайты, где вы вошли через Telegram"</h3>
            <div class="group">
                {sites.into_iter().map(|site| {
                    let gone = RwSignal::new(false);
                    let id = site.id;
                    view! {
                        <div class="row" hidden=move || gone.get()>
                            <span class="row-text">
                                {site.domain}
                                <small>{site.browser} " · " {site.place} " · " {crate::chat::moment(site.active)}</small>
                            </span>
                            <button class="link danger" on:click=move |_| {
                                app.fetch("disconnect_site", json!({ "id": id }), move |_: Value| {
                                    gone.try_set(true);
                                });
                            }>"Отключить"</button>
                        </div>
                    }
                }).collect_view()}
                <button class="link danger" on:click=move |_| {
                    app.dialog.set(Some(Dialog::Confirm(Action::DisconnectSites)));
                }>"Отключить все"</button>
            </div>
        })}
    }
}

#[component]
fn Rule(rule: PrivacyRule) -> impl IntoView {
    let app = app();
    let PrivacyRule { topic, audience, exceptions } = rule;
    let audience = RwSignal::new(audience);
    let count = RwSignal::new(exceptions);
    let open = RwSignal::new(false);
    let choices: Vec<_> =
        topic.audiences().iter().map(|choice| (*choice, choice.label().to_owned())).collect();
    view! {
        <div>
            <Choice
                label=topic.label()
                hint=topic.hint()
                options=choices
                value=audience
                on_change=move |new: Audience| {
                    let old = audience.get_untracked();
                    audience.set(new);
                    spawn_local(async move {
                        let args = json!({ "topic": topic, "audience": new });
                        if let Err(error) = api::call::<Value>("set_privacy", args).await {
                            app.toast(true, error);
                            audience.try_set(old);
                        }
                    });
                }
            />
            {topic.has_exceptions().then(|| view! {
                <button
                    class="link"
                    aria-expanded=move || open.get().to_string()
                    on:click=move |_| open.update(|open| *open = !*open)
                >{move || match count.get() {
                    0 => "Добавить исключения".to_owned(),
                    count => format!("Исключения: {count}"),
                }}</button>
                <Show when=move || open.get()>
                    <Exceptions topic audience count />
                </Show>
            })}
        </div>
    }
}

#[component]
fn Exceptions(
    topic: PrivacyTopic,
    audience: RwSignal<Audience>,
    count: RwSignal<usize>,
) -> impl IntoView {
    let app = app();
    let people = RwSignal::new(None::<PrivacyPeople>);
    app.fetch("privacy_people", json!({ "topic": topic }), move |loaded: PrivacyPeople| {
        people.try_set(Some(loaded));
    });
    let save = move |edit: Box<dyn FnOnce(&mut PrivacyPeople)>| {
        let Some(old) = people.get_untracked() else { return };
        let mut new = old.clone();
        edit(&mut new);
        people.set(Some(new.clone()));
        let ids = |list: &[User]| list.iter().map(|user| user.id).collect::<Vec<_>>();
        let args = json!({ "topic": topic, "allow": ids(&new.allow), "deny": ids(&new.deny) });
        // Исключениями бывают и целые группы: их задают в Telegram, а здесь они просто остаются.
        let others = count.get_untracked().saturating_sub(old.allow.len() + old.deny.len());
        spawn_local(async move {
            match api::call::<Value>("set_privacy_people", args).await {
                Ok(_) => {
                    count.try_set(others + new.allow.len() + new.deny.len());
                }
                Err(error) => {
                    app.toast(true, error);
                    people.try_set(Some(old));
                }
            }
        });
    };
    let list = move |title: &'static str, allow: bool| {
        let shown = move || {
            people
                .with(|p| p.as_ref().map(|p| if allow { p.allow.clone() } else { p.deny.clone() }))
        };
        // Разрешать тем, кому и так можно, незачем.
        let needed = move || {
            let useless = if allow { Audience::Everyone } else { Audience::Nobody };
            audience.get() != useless || shown().is_some_and(|list| !list.is_empty())
        };
        let known = move || {
            let taken = people.get().unwrap_or_default();
            let taken = |id| taken.allow.iter().chain(&taken.deny).any(|user| user.id == id);
            app.overview.with(|o| {
                let free = o.directs.iter().filter(|d| !d.user.bot && !taken(d.user.id));
                free.map(|d| d.user.clone()).collect::<Vec<_>>()
            })
        };
        view! {
            <Show when=needed>
                <small>{title}</small>
                <div class="people">
                    <For each=move || shown().unwrap_or_default() key=|user| user.id let:user>
                        {
                            let id = user.id;
                            view! {
                                <span class="person">
                                    <UserAvatar user=user.clone() />
                                    {user.name}
                                    <IconButton icon=Icon::Close label="Убрать" on_press=move || {
                                        save(Box::new(move |people| {
                                            people.allow.retain(|user| user.id != id);
                                            people.deny.retain(|user| user.id != id);
                                        }));
                                    } />
                                </span>
                            }
                        }
                    </For>
                    {move || {
                        let known = known();
                        let options = known.iter().map(|user| view! {
                            <option value=user.id.to_string()>{user.name.clone()}</option>
                        }).collect_view();
                        view! {
                            <select aria-label=format!("{title} добавить") on:change=move |event| {
                                let id = event_target_value(&event).parse::<i64>().ok();
                                let Some(user) = known.iter().find(|user| Some(user.id) == id).cloned() else { return };
                                save(Box::new(move |people| {
                                    if allow { &mut people.allow } else { &mut people.deny }.push(user);
                                }));
                            }>
                                <option value="">"Добавить…"</option>
                                {options}
                            </select>
                        }
                    }}
                </div>
            </Show>
        }
    };
    view! {
        <div class="inside">
            <Show when=move || people.with(Option::is_some) fallback=|| view! { <div class="spinner"></div> }>
                {list("Всегда можно:", true)}
                {list("Никогда нельзя:", false)}
            </Show>
        </div>
    }
}

#[component]
pub fn DevicesTab() -> impl IntoView {
    let app = app();
    let devices = RwSignal::new(None::<Vec<Device>>);
    let ttl = RwSignal::new(None::<i32>);
    app.fetch("account_devices", json!({}), move |loaded: Devices| {
        devices.try_set(Some(loaded.list));
        ttl.try_set(Some(loaded.ttl_days));
    });
    let others = move || devices.with(|d| d.iter().flatten().any(|d| !d.current));
    view! {
        <p class="hint">"Где открыт ваш аккаунт Telegram. Незнакомое устройство лучше завершить и сменить пароль."</p>
        {move || match devices.get() {
            None => view! { <div class="spinner"></div> }.into_any(),
            Some(list) => view! { <div class="group">{list.into_iter().map(|device| {
                let ending = device.clone();
                view! {
                    <div class="row">
                        <span class="row-text">
                            <strong>{device.app}</strong>
                            <small>{device.device}</small>
                            <small>{device.place} " · " {if device.current {
                                "это устройство".into()
                            } else {
                                crate::chat::moment(device.active)
                            }}</small>
                        </span>
                        {(!device.current).then(|| view! {
                            <button class="link danger" on:click=move |_| {
                                app.dialog.set(Some(Dialog::Confirm(Action::EndSession(Some(ending.clone())))));
                            }>"Завершить"</button>
                        })}
                    </div>
                }
            }).collect_view()}</div> }.into_any(),
        }}
        {move || ttl.get().map(|now| view! {
            <div class="group">
                <Choice
                    label="Завершать сеанс, если устройство не использовали"
                    options=terms(&[7, 30, 90, 180, 365], now, days)
                    value=Signal::stored(now)
                    on_change=move |days| secure(app, SecurityChange::SessionTtl(days))
                />
            </div>
        })}
        <Show when=others>
            <div class="group">
                <button class="link danger" on:click=move |_| {
                    app.dialog.set(Some(Dialog::Confirm(Action::EndSession(None))));
                }>"Завершить все другие сеансы"</button>
            </div>
        </Show>
    }
}
