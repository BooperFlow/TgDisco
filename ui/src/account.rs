//! Разделы настроек, которые повторяют Telegram: аккаунт, уведомления, приватность, устройства.

use leptos::prelude::*;
use serde_json::{Value, json};
use tgd_shared::{Audience, Device, OwnProfile, PrivacyRule, UpdateState, User};

use crate::api;
use crate::state::{Action, Dialog, app};
use crate::widgets::{Slider, Toggle, UserAvatar, percent};

#[component]
pub fn AccountTab() -> impl IntoView {
    let app = app();
    let profile = RwSignal::new(None::<OwnProfile>);
    app.fetch("own_profile", json!({}), move |loaded: OwnProfile| {
        profile.try_set(Some(loaded));
    });
    view! {
        {move || app.me().map(|me| view! {
            <div class="profile-head">
                <UserAvatar user=me.clone() />
                <h2>{me.name}</h2>
                <small>{move || profile.get().map(|p| p.phone)}</small>
            </div>
        })}
        {move || match profile.get() {
            None => view! { <div class="spinner"></div> }.into_any(),
            Some(profile) => view! { <ProfileForm profile /> }.into_any(),
        }}
        <button class="danger-button" on:click=move |_| {
            app.dialog.set(Some(Dialog::Confirm(Action::LogOut)));
        }>"Выйти из аккаунта"</button>
    }
}

#[component]
fn ProfileForm(profile: OwnProfile) -> impl IntoView {
    let app = app();
    let first = RwSignal::new(profile.first_name);
    let last = RwSignal::new(profile.last_name);
    let about = RwSignal::new(profile.about);
    let username = RwSignal::new(profile.username);
    let busy = RwSignal::new(false);
    view! {
        <form on:submit=move |event| {
            event.prevent_default();
            busy.set(true);
            let profile = OwnProfile {
                first_name: first.get_untracked(),
                last_name: last.get_untracked(),
                about: about.get_untracked(),
                username: username.get_untracked(),
                phone: String::new(),
            };
            leptos::task::spawn_local(async move {
                match api::call::<Value>("update_own_profile", json!({ "profile": profile })).await {
                    Ok(_) => app.toast(false, "Профиль сохранён"),
                    Err(error) => app.toast(true, error),
                }
                busy.try_set(false);
            });
        }>
            <label>"Имя" <input required maxlength="64" bind:value=first /></label>
            <label>"Фамилия" <input maxlength="64" bind:value=last /></label>
            <label>"О себе" <textarea rows="2" maxlength="140" bind:value=about></textarea></label>
            <label>"Имя пользователя" <input maxlength="32" placeholder="например, tgdisco_fan" bind:value=username /></label>
            <div class="buttons"><button disabled=move || busy.get()>"Сохранить"</button></div>
        </form>
    }
}

#[component]
pub fn NotificationsTab() -> impl IntoView {
    let app = app();
    let mobile = app.platform.with_untracked(|p| p.mobile);
    let enabled = Signal::derive(move || app.settings.with(|s| s.notifications.enabled));
    let allowed = RwSignal::new(true);
    if mobile {
        app.fetch("background_allowed", json!({}), move |now: bool| {
            allowed.try_set(now);
        });
    }
    let quiet = move || {
        app.overview.with(|o| {
            let servers = o.servers.iter().filter(|s| s.muted).map(|s| (s.id, s.title.clone()));
            let directs = o.directs.iter().filter(|d| d.muted).map(|d| (d.id, d.user.name.clone()));
            servers.chain(directs).collect::<Vec<_>>()
        })
    };
    view! {
        <Toggle
            label="Уведомлять о сообщениях"
            value=enabled
            on_change=move |on| app.change(|s| s.notifications.enabled = on)
        />
        <Show when=move || enabled.get()>
            <Toggle
                label="Показывать текст"
                hint="Без этого видно только, от кого сообщение."
                value=Signal::derive(move || app.settings.with(|s| s.notifications.preview))
                on_change=move |on| app.change(|s| s.notifications.preview = on)
            />
            <Toggle
                label="Со звуком"
                value=Signal::derive(move || app.settings.with(|s| s.notifications.sound))
                on_change=move |on| app.change(|s| s.notifications.sound = on)
            />
            {mobile.then(|| view! {
                <Toggle
                    label="Получать, когда приложение закрыто"
                    hint="TgDisco остаётся на связи, и телефон показывает об этом тихое уведомление. Без этого сообщения приходят, только пока приложение открыто."
                    value=Signal::derive(move || app.settings.with(|s| s.notifications.background))
                    on_change=move |on| app.change(|s| s.notifications.background = on)
                />
                <Show when=move || !allowed.get() && app.settings.with(|s| s.notifications.background)>
                    <p class="hint warn">"Телефон может усыплять TgDisco ради батареи, и уведомления будут опаздывать."</p>
                    <button class="secondary" on:click=move |_| {
                        app.fetch("allow_background", json!({}), move |now: bool| {
                            allowed.try_set(now);
                        });
                    }>"Разрешить работу в фоне"</button>
                </Show>
            })}
        </Show>
        <h3>"Чаты без звука"</h3>
        <p class="hint">"Заглушённые чаты общие с Telegram на всех ваших устройствах. Если к вам обратятся лично, уведомление придёт."</p>
        <Show when=move || quiet().is_empty()><p class="hint">"Таких нет."</p></Show>
        <For each=quiet key=Clone::clone let:chat>
            {
                let (id, name) = chat;
                view! {
                    <div class="row">
                        <span class="row-text">{name}</span>
                        <button class="link" on:click=move |_| app.mute(id, None, Some(0))>"Включить звук"</button>
                    </div>
                }
            }
        </For>
    }
}

#[component]
pub fn PrivacyTab() -> impl IntoView {
    let app = app();
    let rules = RwSignal::new(None::<Vec<PrivacyRule>>);
    let blocked = RwSignal::new(None::<Vec<User>>);
    app.fetch("privacy", json!({}), move |loaded: Vec<PrivacyRule>| {
        rules.try_set(Some(loaded));
    });
    app.fetch("blocked_people", json!({}), move |loaded: Vec<User>| {
        blocked.try_set(Some(loaded));
    });
    view! {
        <p class="hint">"Кто видит эти сведения о вас. Это настройки аккаунта: они действуют и в самом Telegram."</p>
        {move || match rules.get() {
            None => view! { <div class="spinner"></div> }.into_any(),
            Some(list) => list.into_iter().map(|PrivacyRule { topic, audience, exceptions }| view! {
                <label class="row">
                    <span class="row-text">
                        {topic.label()}
                        {(exceptions > 0).then(|| view! { <small>"Исключений: " {exceptions}</small> })}
                    </span>
                    <select on:change=move |event| {
                        let value = event_target_value(&event);
                        let Some(new) = Audience::ALL.into_iter().find(|a| a.label() == value) else { return };
                        app.act("set_privacy", json!({ "topic": topic, "audience": new }));
                    }>
                        {Audience::ALL.map(|choice| view! {
                            <option selected=choice == audience>{choice.label()}</option>
                        }).collect_view()}
                    </select>
                </label>
            }).collect_view().into_any(),
        }}
        <h3>"Заблокированные"</h3>
        {move || match blocked.get() {
            None => view! { <div class="spinner"></div> }.into_any(),
            Some(list) if list.is_empty() => view! { <p class="hint">"Никого."</p> }.into_any(),
            Some(list) => list.into_iter().map(|user| {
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
            }).collect_view().into_any(),
        }}
    }
}

#[component]
pub fn DevicesTab() -> impl IntoView {
    let app = app();
    let devices = RwSignal::new(None::<Vec<Device>>);
    app.fetch("account_devices", json!({}), move |loaded: Vec<Device>| {
        devices.try_set(Some(loaded));
    });
    let others = move || devices.with(|d| d.iter().flatten().any(|d| !d.current));
    view! {
        <p class="hint">"Где открыт ваш аккаунт Telegram. Незнакомое устройство лучше завершить и сменить пароль."</p>
        {move || match devices.get() {
            None => view! { <div class="spinner"></div> }.into_any(),
            Some(list) => list.into_iter().map(|device| {
                let ending = device.clone();
                view! {
                    <div class="row device">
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
            }).collect_view().into_any(),
        }}
        <Show when=others>
            <button class="danger-button" on:click=move |_| {
                app.dialog.set(Some(Dialog::Confirm(Action::EndSession(None))));
            }>"Завершить все другие сеансы"</button>
        </Show>
    }
}

#[component]
pub fn ChatsTab() -> impl IntoView {
    let app = app();
    let mobile = app.platform.with_untracked(|p| p.mobile);
    view! {
        <Slider
            label="Размер текста"
            value=Signal::derive(move || app.settings.with(|s| s.appearance.text_scale))
            min=0.8 max=1.6 step=0.05 format=percent
            on_change=move |v| app.change(|s| s.appearance.text_scale = v)
        />
        <Toggle
            label="Сообщения в пузырях"
            hint="Каждое сообщение отдельно, как в Telegram. Выключите, если привычнее сплошная лента Discord."
            value=Signal::derive(move || app.settings.with(|s| s.appearance.bubbles))
            on_change=move |on| app.change(|s| s.appearance.bubbles = on)
        />
        {(!mobile).then(|| view! {
            <Toggle
                label="Отправлять по Enter"
                hint="Новая строка — Shift+Enter. Если выключить, отправляет Ctrl+Enter."
                value=Signal::derive(move || app.settings.with(|s| s.appearance.enter_sends))
                on_change=move |on| app.change(|s| s.appearance.enter_sends = on)
            />
        })}
        <p class="hint">"Цвета меняют темы: их ставят во вкладке «Плагины»."</p>
    }
}

#[component]
pub fn AboutTab() -> impl IntoView {
    let app = app();
    view! {
        <p>"TgDisco " {move || app.platform.get().version}</p>
        <p class="hint">
            "Неофициальный клиент Telegram с открытым кодом. Сессия и ключи API хранятся только на этом устройстве. "
            <a href="#" on:click=move |event| {
                event.prevent_default();
                api::open_url("https://github.com/BooperFlow/TgDisco");
            }>"Исходники на GitHub"</a>
        </p>
        <h3>"Обновления"</h3>
        <Toggle
            label="Скачивать обновления автоматически"
            value=Signal::derive(move || app.settings.with(|s| s.auto_update))
            on_change=move |on| app.change(|s| s.auto_update = on)
        />
        <div class="buttons start">
            <button class="secondary" on:click=move |_| {
                app.fetch("check_update", json!({}), move |state: UpdateState| {
                    if state == UpdateState::None {
                        app.toast(false, "У вас последняя версия");
                    }
                });
            }>"Проверить сейчас"</button>
        </div>
        <h3>"Что-то не работает?"</h3>
        <div class="buttons start">
            <button class="secondary" on:click=move |_| app.dialog.set(Some(Dialog::Report))>
                "Сообщить о проблеме"
            </button>
        </div>
    }
}
