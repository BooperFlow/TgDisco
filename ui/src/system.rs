//! Память, прокси и запуск программы.

use leptos::prelude::*;
use serde_json::{Value, json};
use tgd_shared::{AutoLoad, CacheUsage, PlatformInfo, ProxySettings, SystemSettings};

use crate::chat::file_size;
use crate::state::app;
use crate::widgets::{Choice, Toggle, days, terms};

#[component]
pub fn StorageTab() -> impl IntoView {
    let app = app();
    let mobile = app.platform.with_untracked(|p| p.mobile);
    let usage = RwSignal::new(None::<CacheUsage>);
    let load = move || {
        app.fetch("cache_usage", json!({}), move |loaded: CacheUsage| {
            usage.try_set(Some(loaded));
        });
    };
    load();
    let busy = RwSignal::new(false);
    let clear = move |_| {
        busy.set(true);
        leptos::task::spawn_local(async move {
            match crate::api::call::<Value>("clear_cache", json!({})).await {
                Ok(_) => app.toast(false, "Память очищена"),
                Err(error) => app.toast(true, error),
            }
            busy.try_set(false);
            load();
        });
    };
    let storage = move || app.settings.with(|s| s.storage.clone());
    let (keep, limit) =
        app.settings.with_untracked(|s| (s.storage.keep_days as i32, s.storage.limit_mb as i32));
    // Компьютеру не узнать, платный ли интернет.
    let loads: Vec<_> = AutoLoad::ALL
        .into_iter()
        .filter(|load| mobile || *load != AutoLoad::Free)
        .map(|load| (load, load.label().to_owned()))
        .collect();
    view! {
        <h3>"Память на устройстве"</h3>
        {move || match usage.get() {
            None => view! { <div class="spinner"></div> }.into_any(),
            Some(usage) => {
                let total = usage.total().max(1) as f64;
                let part = move |size: u64| format!("width:{:.1}%", size as f64 / total * 100.0);
                view! {
                    <div class="group">
                        <div class="field">
                            <div class="usage" aria-hidden="true">
                                <i style=part(usage.media)></i>
                                <i style=part(usage.avatars)></i>
                                <i style=part(usage.stickers)></i>
                            </div>
                            <div class="legend">
                                <span>"Фото, видео и файлы: " {file_size(usage.media)}</span>
                                <span>"Аватары: " {file_size(usage.avatars)}</span>
                                <span>"Стикеры: " {file_size(usage.stickers)}</span>
                            </div>
                        </div>
                        <div class="row">
                            <span class="row-text">
                                "Всего " {file_size(usage.total())}
                                <small>"Это остаётся в облаке Telegram и загрузится снова, когда понадобится."</small>
                            </span>
                            <button class="secondary" disabled=move || busy.get() || usage.total() == 0 on:click=clear>
                                "Очистить"
                            </button>
                        </div>
                    </div>
                }.into_any()
            }
        }}
        <div class="group">
            <Choice
                label="Хранить загруженное"
                options=terms(&[3, 7, 30, 0], keep, |term| if term == 0 { "Всегда".into() } else { days(term) })
                value=Signal::derive(move || storage().keep_days as i32)
                on_change=move |days| app.change(|s| s.storage.keep_days = days as u32)
            />
            <Choice
                label="Занимать не больше"
                hint="Когда места не хватает, первым удаляется самое старое."
                options=terms(&[512, 1024, 2048, 5120, 0], limit, |size| match size {
                    0 => "Без предела".into(),
                    size => file_size(size as u64 * 1024 * 1024),
                })
                value=Signal::derive(move || storage().limit_mb as i32)
                on_change=move |size| app.change(|s| s.storage.limit_mb = size as u32)
            />
        </div>
        <h3>"Загрузка"</h3>
        <div class="group">
            <Choice
                label="Загружать фото сразу"
                hint="Иначе фото откроется по нажатию."
                options=loads
                value=Signal::derive(move || storage().photos)
                on_change=move |photos| app.change(|s| s.storage.photos = photos)
            />
            {(!mobile).then(|| view! {
                <div class="row">
                    <span class="row-text">
                        "Папка для файлов"
                        <small>{move || storage().downloads.unwrap_or_else(|| "Загрузки".into())}</small>
                    </span>
                    <Show when=move || storage().downloads.is_some()>
                        <button class="link" on:click=move |_| app.change(|s| s.storage.downloads = None)>
                            "Вернуть"
                        </button>
                    </Show>
                    <button class="link" on:click=move |_| {
                        app.fetch("pick_downloads", json!({}), move |folder: Option<String>| {
                            if folder.is_some() {
                                app.change(|s| s.storage.downloads = folder);
                            }
                        });
                    }>"Выбрать"</button>
                </div>
            })}
        </div>
        <h3>"Прокси"</h3>
        <div class="group"><ProxyForm /></div>
    }
}

/// Настройки прокси. Нужны и до входа: без них до Telegram бывает не достучаться.
#[component]
pub fn ProxyForm() -> impl IntoView {
    let app = app();
    let now = app.settings.with_untracked(|s| s.proxy.clone());
    let enabled = RwSignal::new(now.enabled);
    let host = RwSignal::new(now.host);
    let port = RwSignal::new(match now.port {
        0 => String::new(),
        port => port.to_string(),
    });
    let user = RwSignal::new(now.user);
    let password = RwSignal::new(now.password);
    let filled = move || {
        !host.with(|h| h.trim().is_empty())
            && port.with(|p| p.trim().parse::<u16>().is_ok_and(|p| p > 0))
    };
    view! {
        <form on:submit=move |event| {
            event.prevent_default();
            let proxy = ProxySettings {
                enabled: enabled.get_untracked(),
                host: host.get_untracked().trim().into(),
                port: port.get_untracked().trim().parse().unwrap_or(0),
                user: user.get_untracked().trim().into(),
                password: password.get_untracked(),
            };
            if app.settings.with_untracked(|s| s.proxy == proxy) {
                return app.toast(false, "Ничего не изменилось");
            }
            app.change(|s| s.proxy = proxy);
            app.toast(false, match enabled.get_untracked() {
                true => "Подключаемся через прокси",
                false => "Сохранено",
            });
        }>
            <Toggle
                label="Подключаться через SOCKS5"
                hint="Для переписки и файлов. Разговоры идут напрямую: им нужен быстрый канал, которого прокси не даёт."
                value=enabled
                on_change=move |on| enabled.set(on)
            />
            <div class="pair">
                <label>"Адрес" <input autocomplete="off" spellcheck="false" placeholder="например, 127.0.0.1" bind:value=host /></label>
                <label>"Порт" <input inputmode="numeric" maxlength="5" placeholder="1080" bind:value=port /></label>
            </div>
            <div class="pair even">
                <label>"Имя, если нужно" <input autocomplete="off" spellcheck="false" bind:value=user /></label>
                <label>"Пароль" <input type="password" autocomplete="off" bind:value=password /></label>
            </div>
            <div class="buttons start">
                <button disabled=move || enabled.get() && !filled()>"Сохранить"</button>
            </div>
        </form>
    }
}

#[component]
pub fn SystemTab() -> impl IntoView {
    let app = app();
    // Значки у часов рабочий стол мог включить уже после запуска.
    app.fetch("platform", json!({}), move |now: PlatformInfo| app.platform.set(now));
    let read = move |read: fn(&SystemSettings) -> bool| {
        Signal::derive(move || app.settings.with(|s| read(&s.system)))
    };
    let (autostart, tray) = (read(|s| s.autostart), read(|s| s.tray));
    let possible = move || app.platform.with(|p| p.tray);
    view! {
        <div class="group">
            <Toggle
                label="Запускать вместе с системой"
                value=autostart
                on_change=move |on| app.change(|s| s.system.autostart = on)
            />
            <Show when=move || autostart.get() && tray.get() && possible()>
                <Toggle
                    label="Запускать свёрнутым"
                    hint="Окно не появится само: останется значок у часов."
                    value=read(|s| s.start_hidden)
                    on_change=move |on| app.change(|s| s.system.start_hidden = on)
                />
            </Show>
            <Toggle
                label="При закрытии окна оставаться у часов"
                hint="Уведомления и разговор продолжаются. Выйти совсем можно через значок."
                value=tray
                on_change=move |on| app.change(|s| s.system.tray = on)
            />
        </div>
        <Show when=move || tray.get() && !possible()>
            <p class="hint warn">"Ваш рабочий стол не показывает значки у часов, поэтому закрытие окна пока завершает программу. В GNOME нужно расширение AppIndicator."</p>
        </Show>
    }
}
