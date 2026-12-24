use std::time::Duration;

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{Value, json};
use tgd_shared::AuthState;

use crate::api;
use crate::state::{App, Dialog, app};

#[component]
pub fn Login() -> impl IntoView {
    let app = app();
    view! {
        <div class="login">
            <section class="login-card">
                {move || match app.auth.get() {
                    AuthState::Connecting => view! { <Connecting /> }.into_any(),
                    AuthState::NeedApi => view! { <ApiForm /> }.into_any(),
                    AuthState::NeedPhone => view! { <PhoneForm /> }.into_any(),
                    AuthState::NeedCode { phone } => view! { <CodeForm phone /> }.into_any(),
                    AuthState::NeedPassword { hint } => view! { <PasswordForm hint /> }.into_any(),
                    AuthState::Ready { .. } => ().into_any(),
                }}
            </section>
            <button class="link" on:click=move |_| app.dialog.set(Some(Dialog::Proxy))>
                {move || match app.settings.with(|s| s.proxy.enabled) {
                    true => "Прокси включён",
                    false => "Подключиться через прокси",
                }}
            </button>
            <button class="link" on:click=move |_| app.dialog.set(Some(Dialog::Report))>
                "Не получается войти? Сообщить о проблеме"
            </button>
        </div>
    }
}

/// Отправляет форму, не давая нажать кнопку дважды.
fn submit(app: App, busy: RwSignal<bool>, command: &'static str, args: Value) {
    if busy.get_untracked() {
        return;
    }
    busy.set(true);
    spawn_local(async move {
        if let Err(error) = api::call::<Value>(command, args).await {
            app.toast(true, error);
        }
        busy.try_set(false);
    });
}

#[component]
fn Connecting() -> impl IntoView {
    let app = app();
    let slow = RwSignal::new(false);
    set_timeout(
        move || {
            slow.try_set(true);
        },
        Duration::from_secs(12),
    );
    view! {
        <h1>"Подключаемся к Telegram"</h1>
        <div class="spinner"></div>
        <Show when=move || slow.get()>
            <p>"Долго нет ответа. Если Telegram у вас работает только через VPN, включите его."</p>
            <button class="secondary" on:click=move |_| app.act("retry_connect", json!({}))>
                "Попробовать ещё раз"
            </button>
        </Show>
    }
}

#[component]
fn ApiForm() -> impl IntoView {
    let app = app();
    let (id, hash, busy) =
        (RwSignal::new(String::new()), RwSignal::new(String::new()), RwSignal::new(false));
    view! {
        <h1>"Ключи Telegram API"</h1>
        <p>
            "Telegram выдаёт их каждому бесплатно. Они нужны один раз и хранятся только на этом устройстве."
        </p>
        <ol class="steps">
            <li>
                "Откройте "
                <a href="#" on:click=move |event| {
                    event.prevent_default();
                    api::open_url("https://my.telegram.org/apps");
                }>"my.telegram.org/apps"</a>
                " и войдите по номеру телефона."
            </li>
            <li>"Создайте приложение: название и платформа могут быть любыми."</li>
            <li>"Скопируйте сюда App api_id и App api_hash."</li>
        </ol>
        <form on:submit=move |event| {
            event.prevent_default();
            submit(app, busy, "save_api", json!({ "id": id.get_untracked(), "hash": hash.get_untracked() }));
        }>
            <label>"App api_id" <input inputmode="numeric" autocomplete="off" bind:value=id /></label>
            <label>
                "App api_hash"
                <input autocomplete="off" spellcheck="false" maxlength="40" bind:value=hash />
            </label>
            <button disabled=move || busy.get()>"Сохранить и продолжить"</button>
        </form>
    }
}

#[component]
fn PhoneForm() -> impl IntoView {
    let app = app();
    let (phone, busy, qr) =
        (RwSignal::new(String::new()), RwSignal::new(false), RwSignal::new(false));
    view! {
        <h1>"Вход в Telegram"</h1>
        <Show
            when=move || qr.get()
            fallback=move || view! {
                <p>"Код придёт в приложение Telegram или по SMS."</p>
                <form on:submit=move |event| {
                    event.prevent_default();
                    submit(app, busy, "request_code", json!({ "phone": phone.get_untracked() }));
                }>
                    <label>
                        "Номер телефона"
                        <input type="tel" autocomplete="tel" placeholder="+7 900 000-00-00" bind:value=phone />
                    </label>
                    <button disabled=move || busy.get()>"Получить код"</button>
                </form>
            }
        >
            <QrCode />
        </Show>
        <div class="login-links">
            <button class="link" on:click=move |_| qr.update(|qr| *qr = !*qr)>
                {move || if qr.get() { "Войти по номеру" } else { "Войти по QR-коду" }}
            </button>
            <button class="link" on:click=move |_| app.act("reset_api", json!({}))>
                "Сменить ключи API"
            </button>
        </div>
    }
}

#[component]
fn QrCode() -> impl IntoView {
    let app = app();
    let code = RwSignal::new(None::<String>);
    let ask = move || {
        spawn_local(async move {
            match api::call::<Option<String>>("qr_login", json!({})).await {
                Ok(svg) => {
                    code.try_set(svg);
                }
                Err(error) => app.toast(true, error),
            }
        });
    };
    ask();
    // Код живёт полминуты, а подтверждение приходит именно ответом на этот запрос.
    if let Ok(timer) = set_interval_with_handle(ask, Duration::from_secs(3)) {
        on_cleanup(move || timer.clear());
    }
    view! {
        <p>"На телефоне откройте Telegram → Настройки → Устройства → Подключить устройство."</p>
        {move || match code.get() {
            Some(svg) => view! { <div class="qr" inner_html=svg></div> }.into_any(),
            None => view! { <div class="spinner"></div> }.into_any(),
        }}
    }
}

#[component]
fn CodeForm(phone: String) -> impl IntoView {
    let app = app();
    let (code, busy) = (RwSignal::new(String::new()), RwSignal::new(false));
    view! {
        <h1>"Введите код"</h1>
        <p>"Telegram отправил его на " {phone} "."</p>
        <form on:submit=move |event| {
            event.prevent_default();
            submit(app, busy, "submit_code", json!({ "code": code.get_untracked() }));
        }>
            <label>
                "Код"
                <input inputmode="numeric" autocomplete="one-time-code" maxlength="8" autofocus bind:value=code />
            </label>
            <button disabled=move || busy.get()>"Войти"</button>
        </form>
        <div class="login-links">
            <button class="link" on:click=move |_| app.act("restart_login", json!({}))>"Другой номер"</button>
        </div>
    }
}

#[component]
fn PasswordForm(hint: Option<String>) -> impl IntoView {
    let app = app();
    let (password, busy) = (RwSignal::new(String::new()), RwSignal::new(false));
    view! {
        <h1>"Облачный пароль"</h1>
        <p>"На аккаунте включена двухэтапная аутентификация."</p>
        <form on:submit=move |event| {
            event.prevent_default();
            submit(app, busy, "submit_password", json!({ "password": password.get_untracked() }));
        }>
            <label>
                "Пароль"
                <input type="password" autocomplete="current-password" autofocus bind:value=password />
            </label>
            {hint.filter(|hint| !hint.is_empty()).map(|hint| view! { <small>"Подсказка: " {hint}</small> })}
            <button disabled=move || busy.get()>"Войти"</button>
        </form>
        <div class="login-links">
            <button class="link" on:click=move |_| app.act("restart_login", json!({}))>"Другой номер"</button>
        </div>
    }
}
