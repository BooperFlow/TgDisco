//! Свой профиль и сведения о программе.

use leptos::prelude::*;
use serde_json::{Value, json};
use tgd_shared::{Birthday, OwnProfile, UpdateState};

use crate::api;
use crate::state::{Action, App, Dialog, app};
use crate::widgets::{Toggle, UserAvatar};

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
                <div class="buttons">
                    <button class="link" on:click=move |_| pick_photo(app)>"Сменить фото"</button>
                    {me.avatar.is_some().then(|| view! {
                        <button class="link danger" on:click=move |_| {
                            app.dialog.set(Some(Dialog::Confirm(Action::RemovePhoto)));
                        }>"Убрать фото"</button>
                    })}
                </div>
            </div>
        })}
        {move || match profile.get() {
            None => view! { <div class="spinner"></div> }.into_any(),
            Some(profile) => view! { <div class="group"><ProfileForm profile /></div> }.into_any(),
        }}
        <div class="group">
            <button class="link danger" on:click=move |_| {
                app.dialog.set(Some(Dialog::Confirm(Action::LogOut)));
            }>"Выйти из аккаунта"</button>
        </div>
    }
}

fn pick_photo(app: App) {
    leptos::task::spawn_local(async move {
        let file = match api::pick_file("image/jpeg,image/png").await {
            Ok(Some(file)) => file,
            Ok(None) => return,
            Err(error) => return app.toast(true, error),
        };
        app.toast(false, "Загружаем фото");
        let headers = json!({ "x-name": file.name });
        match api::call_bytes::<Value>("set_own_photo", file.data, headers).await {
            Ok(_) => app.toast(false, "Фото обновлено"),
            Err(error) => app.toast(true, error),
        }
    });
}

/// День рождения из полей формы: пустой, если день или месяц не выбраны.
fn birthday(day: &str, month: &str, year: &str) -> Option<Birthday> {
    let year = year.trim().parse().ok();
    Some(Birthday { day: day.parse().ok()?, month: month.parse().ok()?, year })
}

#[component]
fn ProfileForm(profile: OwnProfile) -> impl IntoView {
    let app = app();
    let first = RwSignal::new(profile.first_name);
    let last = RwSignal::new(profile.last_name);
    let about = RwSignal::new(profile.about);
    let username = RwSignal::new(profile.username);
    let born = profile.birthday;
    let part = |part: Option<i32>| RwSignal::new(part.map(|n| n.to_string()).unwrap_or_default());
    let day = part(born.map(|b| b.day));
    let month = part(born.map(|b| b.month));
    let year = part(born.and_then(|b| b.year));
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
                birthday: birthday(&day.get_untracked(), &month.get_untracked(), &year.get_untracked()),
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
            <label>
                "День рождения"
                <span class="birthday">
                    <select aria-label="День" on:change=move |event| day.set(event_target_value(&event))>
                        <option value="">"День"</option>
                        {(1..=31).map(|n| view! {
                            <option value=n.to_string() selected=born.is_some_and(|b| b.day == n)>{n}</option>
                        }).collect_view()}
                    </select>
                    <select aria-label="Месяц" on:change=move |event| month.set(event_target_value(&event))>
                        <option value="">"Месяц"</option>
                        {(1..).zip(MONTHS).map(|(n, name)| view! {
                            <option value=n.to_string() selected=born.is_some_and(|b| b.month == n)>{name}</option>
                        }).collect_view()}
                    </select>
                    <input aria-label="Год" inputmode="numeric" maxlength="4" placeholder="Год" bind:value=year />
                </span>
            </label>
            <div class="buttons"><button disabled=move || busy.get()>"Сохранить"</button></div>
        </form>
    }
}

#[component]
pub fn AboutTab() -> impl IntoView {
    let app = app();
    view! {
        <div class="group">
            <div class="row">
                <span class="row-text">
                    "TgDisco"
                    <small>"Неофициальный клиент Telegram с открытым кодом. Сессия и ключи API хранятся только на этом устройстве."</small>
                </span>
                <span>{move || app.platform.get().version}</span>
            </div>
            <button class="link" on:click=move |_| api::open_url("https://github.com/BooperFlow/TgDisco")>
                "Исходники на GitHub"
            </button>
        </div>
        <h3>"Обновления"</h3>
        <div class="group">
            <Toggle
                label="Скачивать автоматически"
                value=Signal::derive(move || app.settings.with(|s| s.auto_update))
                on_change=move |on| app.change(|s| s.auto_update = on)
            />
            <button class="link" on:click=move |_| {
                app.fetch("check_update", json!({}), move |state: UpdateState| {
                    if state == UpdateState::None {
                        app.toast(false, "У вас последняя версия");
                    }
                });
            }>"Проверить сейчас"</button>
        </div>
        // Список каналов с такой же полосой сейчас закрыт настройками.
        <crate::channels::UpdateBar />
        <h3>"Если что-то не так"</h3>
        <div class="group">
            <button class="link" on:click=move |_| app.dialog.set(Some(Dialog::Report))>
                "Сообщить о проблеме"
            </button>
            <button class="link danger" on:click=move |_| {
                app.dialog.set(Some(Dialog::Confirm(Action::ResetSettings)));
            }>"Вернуть настройки к исходным"</button>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn birthday_needs_day_and_month_only() {
        assert_eq!(birthday("", "5", "1990"), None);
        assert_eq!(birthday("3", "", ""), None);
        assert_eq!(birthday("3", "5", ""), Some(Birthday { day: 3, month: 5, year: None }));
        let full = birthday("3", "5", " 1990 ");
        assert_eq!(full, Some(Birthday { day: 3, month: 5, year: Some(1990) }));
    }
}
