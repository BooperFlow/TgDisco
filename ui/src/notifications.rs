//! Уведомления: на этом устройстве и общие для всего аккаунта, как в Telegram.

use leptos::prelude::*;
use serde_json::{Value, json};
use tgd_shared::{
    AccountNotifications, NotificationSettings, NotifyException, NotifyScope, ScopeRules,
};

use crate::state::{Action, App, Dialog, app};
use crate::widgets::Toggle;

/// Правила аккаунта; их меняют и на других устройствах, поэтому каждый раз читаем заново.
type Account = RwSignal<Option<AccountNotifications>>;

fn load(app: App, account: Account) {
    app.fetch("account_notifications", json!({}), move |loaded: AccountNotifications| {
        account.try_set(Some(loaded));
    });
}

#[component]
pub fn NotificationsTab() -> impl IntoView {
    let app = app();
    let mobile = app.platform.with_untracked(|p| p.mobile);
    let read = move |read: fn(&NotificationSettings) -> bool| {
        Signal::derive(move || app.settings.with(|s| read(&s.notifications)))
    };
    let change = move |edit: &dyn Fn(&mut NotificationSettings)| {
        app.change(|s| edit(&mut s.notifications));
    };
    let (enabled, names) = (read(|n| n.enabled), read(|n| n.names));
    let account: Account = RwSignal::new(None);
    load(app, account);
    view! {
        <h3>"На этом устройстве"</h3>
        <div class="group">
            <Toggle
                label="Уведомлять о сообщениях"
                value=enabled
                on_change=move |on| change(&|n| n.enabled = on)
            />
            <Show when=move || enabled.get()>
                <Toggle
                    label="Показывать, от кого"
                    hint="Без имени не показывается и текст."
                    value=names
                    on_change=move |on| change(&|n| n.names = on)
                />
                <Show when=move || names.get()>
                    <Toggle
                        label="Показывать текст"
                        value=read(|n| n.preview)
                        on_change=move |on| change(&|n| n.preview = on)
                    />
                </Show>
                <Toggle
                    label="Со звуком"
                    value=read(|n| n.sound)
                    on_change=move |on| change(&|n| n.sound = on)
                />
                <Toggle
                    label="Закреплённые сообщения"
                    hint="Уведомлять, когда в группе что-то закрепили."
                    value=read(|n| n.pinned)
                    on_change=move |on| change(&|n| n.pinned = on)
                />
                {mobile.then(|| view! { <Phone /> })}
            </Show>
            <Toggle
                label="Принимать звонки"
                hint="Когда вас вызывают лично, звонит и это устройство."
                value=read(|n| n.calls)
                on_change=move |on| change(&|n| n.calls = on)
            />
        </div>
        <h3>"Счётчик непрочитанных"</h3>
        <div class="group">
            <Toggle
                label="Числа у чатов"
                hint="Без них непрочитанный чат просто выделен. Число останется, только если обратились лично к вам."
                value=read(|n| n.counters)
                on_change=move |on| change(&|n| n.counters = on)
            />
            {(!mobile).then(|| view! {
                <Toggle
                    label="Число на значке программы"
                    hint="Ещё в заголовке окна и у часов."
                    value=read(|n| n.badge)
                    on_change=move |on| change(&|n| n.badge = on)
                />
                <Show when=move || read(|n| n.badge).get()>
                    <Toggle
                        label="Считать и чаты без звука"
                        value=read(|n| n.count_muted)
                        on_change=move |on| change(&|n| n.count_muted = on)
                    />
                </Show>
            })}
        </div>
        <h3>"Уведомления из чатов"</h3>
        <p class="hint">"Это настройки аккаунта: они действуют и в самом Telegram на всех устройствах. Если к вам обратятся лично, уведомление придёт и из чата без звука."</p>
        {move || match account.get() {
            None => view! { <div class="spinner"></div> }.into_any(),
            Some(AccountNotifications { scopes, contact_joined }) => view! {
                {scopes.into_iter().map(|rules| view! { <Scope rules account /> }).collect_view()}
                <h3>"События"</h3>
                <div class="group">
                    <Toggle
                        label="Контакт появился в Telegram"
                        value=Signal::stored(contact_joined)
                        on_change=move |notify| app.act("set_contact_joined", json!({ "notify": notify }))
                    />
                </div>
            }.into_any(),
        }}
        <div class="group">
            <button class="link danger" on:click=move |_| {
                app.dialog.set(Some(Dialog::Confirm(Action::ResetNotifications)));
            }>"Сбросить настройки уведомлений"</button>
        </div>
    }
}

/// То, что есть только у телефона: работа в фоне и каналы уведомлений системы.
#[component]
fn Phone() -> impl IntoView {
    let app = app();
    let background = Signal::derive(move || app.settings.with(|s| s.notifications.background));
    let allowed = RwSignal::new(true);
    app.fetch("background_allowed", json!({}), move |now: bool| {
        allowed.try_set(now);
    });
    view! {
        <Toggle
            label="Получать, когда приложение закрыто"
            hint="TgDisco остаётся на связи, и телефон показывает об этом тихое уведомление. Без этого сообщения приходят, только пока приложение открыто."
            value=background
            on_change=move |on| app.change(|s| s.notifications.background = on)
        />
        <Show when=move || background.get() && !allowed.get()>
            <div class="row">
                <span class="row-text">
                    "Работа в фоне"
                    <small class="warn">"Телефон может усыплять TgDisco ради батареи, и уведомления будут опаздывать."</small>
                </span>
                <button class="secondary" on:click=move |_| {
                    app.fetch("allow_background", json!({}), move |now: bool| {
                        allowed.try_set(now);
                    });
                }>"Разрешить"</button>
            </div>
        </Show>
        <button class="link" on:click=move |_| app.act("notification_settings", json!({}))>
            "Мелодия и вибрация — в настройках телефона"
        </button>
    }
}

#[component]
fn Scope(rules: ScopeRules, account: Account) -> impl IntoView {
    let app = app();
    let scope = rules.scope;
    let exceptions = rules.exceptions.clone();
    let hint = match (scope, exceptions.len()) {
        (NotifyScope::Channels, _) => {
            "Сами каналы TgDisco пока не показывает, но в Telegram настройка подействует.".into()
        }
        (_, 0) => String::new(),
        (_, count) => format!("Исключений: {count}"),
    };
    let (enabled, preview, sound) =
        (RwSignal::new(rules.enabled), RwSignal::new(rules.preview), RwSignal::new(rules.sound));
    let save = move || {
        let new = ScopeRules {
            enabled: enabled.get_untracked(),
            preview: preview.get_untracked(),
            sound: sound.get_untracked(),
            exceptions: Vec::new(),
            scope,
        };
        leptos::task::spawn_local(async move {
            let args = json!({ "rules": new });
            if let Err(error) = crate::api::call::<Value>("set_notify_scope", args).await {
                app.toast(true, error);
                load(app, account);
            }
        });
    };
    let set = move |signal: RwSignal<bool>, on: bool| {
        signal.set(on);
        save();
    };
    let listed: Vec<i64> = exceptions.iter().map(|e| e.chat_id).collect();
    view! {
        <div class="group">
            <Toggle label=scope.label() hint=hint value=enabled on_change=move |on| set(enabled, on) />
            <details>
                <summary>"Настроить"</summary>
                <div class="inside">
                    <Toggle label="Показывать текст" value=preview on_change=move |on| set(preview, on) />
                    <Toggle label="Со звуком" value=sound on_change=move |on| set(sound, on) />
                    {(!exceptions.is_empty()).then(|| view! { <h3>"Исключения"</h3> })}
                    {exceptions.into_iter().map(|exception| view! { <Exception exception account /> }).collect_view()}
                    {(scope != NotifyScope::Channels).then(|| view! { <AddException scope enabled listed account /> })}
                </div>
            </details>
        </div>
    }
}

#[component]
fn Exception(exception: NotifyException, account: Account) -> impl IntoView {
    let app = app();
    let NotifyException { chat_id, name, muted } = exception;
    view! {
        <div class="row">
            <span class="row-text">
                {name}
                <small>{if muted { "Без звука" } else { "Со звуком" }}</small>
            </span>
            <button class="link" on:click=move |_| {
                app.fetch("forget_notify_exception", json!({ "chatId": chat_id }), move |_: Value| {
                    load(app, account);
                });
            }>"Убрать"</button>
        </div>
    }
}

/// Исключение всегда противоположно разделу: из включённого заглушает, из выключенного включает.
#[component]
fn AddException(
    scope: NotifyScope,
    enabled: RwSignal<bool>,
    listed: Vec<i64>,
    account: Account,
) -> impl IntoView {
    let app = app();
    let chats = app.overview.with_untracked(|o| match scope {
        NotifyScope::People => {
            o.directs.iter().map(|d| (d.id, d.user.name.clone())).collect::<Vec<_>>()
        }
        _ => o.servers.iter().map(|s| (s.id, s.title.clone())).collect(),
    });
    let chats: Vec<_> = chats.into_iter().filter(|(id, _)| !listed.contains(id)).collect();
    view! {
        <label class="row">
            <span class="row-text">{move || match enabled.get() {
                true => "Заглушить отдельный чат",
                false => "Включить отдельный чат",
            }}</span>
            <select on:change=move |event| {
                let Ok(chat) = event_target_value(&event).parse::<i64>() else { return };
                let seconds = (!enabled.get_untracked()).then_some(0);
                let args = json!({ "chatId": chat, "topicId": null, "seconds": seconds });
                app.fetch("mute_chat", args, move |_: Value| load(app, account));
            }>
                <option value="">"Выбрать…"</option>
                {chats.into_iter().map(|(id, name)| view! {
                    <option value=id.to_string()>{name}</option>
                }).collect_view()}
            </select>
        </label>
    }
}
