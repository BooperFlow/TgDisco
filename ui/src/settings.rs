use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;
use tgd_shared::{Corner, CustomPreset, Hotkeys, PluginInfo, PluginManifest, VoiceProcessing};

use crate::account::{AboutTab, AccountTab};
use crate::api;
use crate::channels::{Microphone, NoiseChoice, PresetChips, Speakers};
use crate::dialogs::QualityChoice;
use crate::keys::combination;
use crate::look::ChatsTab;
use crate::notifications::NotificationsTab;
use crate::privacy::{DevicesTab, PrivacyTab};
use crate::state::{Dialog, Tab, app};
use crate::system::{StorageTab, SystemTab};
use crate::widgets::{Glyph, Icon, IconButton, Slider, Toggle, decibels, percent};

#[component]
pub fn Settings(tab: Option<Tab>) -> impl IntoView {
    let app = app();
    // В узком окне сначала показываем список разделов, а раздел открывается поверх него.
    let page = RwSignal::new(tab.is_some());
    let tab = RwSignal::new(tab.unwrap_or(Tab::Account));
    // «Назад» на телефоне возвращает к списку. Меню внутри раздела закрывается раньше него.
    Effect::new(move |_| {
        if page.get() && app.menu.get().is_none() && api::narrow() {
            app.menu.set(Some(page));
        }
    });
    on_cleanup(move || {
        if app.menu.try_get_untracked().flatten() == Some(page) {
            app.menu.try_set(None);
        }
    });
    let tabs = [
        (Tab::Account, Icon::User, "Мой аккаунт"),
        (Tab::Notifications, Icon::Bell, "Уведомления"),
        (Tab::Privacy, Icon::Lock, "Конфиденциальность"),
        (Tab::Chats, Icon::Chat, "Настройки чатов"),
        (Tab::Storage, Icon::Disk, "Данные и память"),
        (Tab::Devices, Icon::Phone, "Устройства"),
        (Tab::Voice, Icon::Mic, "Звук и голос"),
        (Tab::Stream, Icon::Screen, "Стрим"),
        (Tab::Hotkeys, Icon::Keyboard, "Клавиши"),
        (Tab::Overlay, Icon::Expand, "Оверлей"),
        (Tab::System, Icon::Power, "Система"),
        (Tab::Plugins, Icon::Puzzle, "Плагины"),
        (Tab::About, Icon::Info, "О программе"),
    ];
    let mobile = app.platform.with_untracked(|p| p.mobile);
    let name = move || {
        let now = tab.get();
        tabs.iter().find(|(tab, ..)| *tab == now).map(|(.., name)| *name)
    };
    view! {
        <div class="settings" class:page=move || page.get()>
            <nav role="tablist">
                {tabs.into_iter().filter(|(t, ..)| !(mobile && matches!(t, Tab::Hotkeys | Tab::System))).map(|(this, icon, name)| view! {
                    <button
                        role="tab"
                        class:selected=move || tab.get() == this
                        aria-selected=move || (tab.get() == this).to_string()
                        on:click=move |_| {
                            tab.set(this);
                            page.set(true);
                        }
                    ><Glyph icon /> {name}</button>
                }).collect_view()}
            </nav>
            <div class="settings-page">
                <div class="settings-back">
                    <IconButton icon=Icon::Back label="К разделам" on_press=move || {
                        page.set(false);
                        app.menu.set(None);
                    } />
                    <h2>{name}</h2>
                </div>
                {move || match tab.get() {
                    Tab::Account => view! { <AccountTab /> }.into_any(),
                    Tab::Notifications => view! { <NotificationsTab /> }.into_any(),
                    Tab::Privacy => view! { <PrivacyTab /> }.into_any(),
                    Tab::Devices => view! { <DevicesTab /> }.into_any(),
                    Tab::Chats => view! { <ChatsTab /> }.into_any(),
                    Tab::Storage => view! { <StorageTab /> }.into_any(),
                    Tab::System => view! { <SystemTab /> }.into_any(),
                    Tab::Voice => view! { <VoiceTab /> }.into_any(),
                    Tab::Stream => view! { <StreamTab /> }.into_any(),
                    Tab::Hotkeys => view! { <HotkeysTab /> }.into_any(),
                    Tab::Overlay => view! { <OverlayTab /> }.into_any(),
                    Tab::Plugins => view! { <PluginsTab /> }.into_any(),
                    Tab::About => view! { <AboutTab /> }.into_any(),
                }}
            </div>
        </div>
    }
}

#[component]
fn VoiceTab() -> impl IntoView {
    let app = app();
    app.load_devices();
    let processing = move |read: fn(&VoiceProcessing) -> f32| {
        Signal::derive(move || app.settings.with(|s| read(&s.audio.processing)))
    };
    let flag = move |read: fn(&VoiceProcessing) -> bool| {
        Signal::derive(move || app.settings.with(|s| read(&s.audio.processing)))
    };
    let edit = move |edit: fn(&mut VoiceProcessing, f32), value: f32| {
        app.change(|s| edit(&mut s.audio.processing, value));
    };
    let gate = flag(|p| p.gate);
    let gate_auto = flag(|p| p.gate_auto);
    view! {
        <MicTest />
        <Microphone />
        <Speakers />
        <h3>"Пресет голоса"</h3>
        <PresetChips />
        <SavePreset />
        <h3>"Шумодав"</h3>
        <NoiseChoice />
        <Toggle
            label="Говорить по нажатию"
            hint="Микрофон работает, пока держите клавишу. Её выбирают во вкладке «Клавиши»."
            value=Signal::derive(move || app.settings.with(|s| s.audio.push_to_talk))
            on_change=move |on| app.change(|s| s.audio.push_to_talk = on)
        />
        <details>
            <summary>"Тонкая настройка"</summary>
            <Slider label="Усиление микрофона" value=processing(|p| p.input_gain_db)
                min=-20.0 max=20.0 step=1.0 format=decibels
                on_change=move |v| edit(|p, v| p.input_gain_db = v, v) />
            <Toggle label="Подавление эха" hint="Нужно, если звук идёт из колонок."
                value=flag(|p| p.echo_cancellation)
                on_change=move |on| app.change(|s| s.audio.processing.echo_cancellation = on) />
            <Toggle label="Автоматическая громкость" hint="Выравнивает тихую и громкую речь."
                value=flag(|p| p.auto_gain)
                on_change=move |on| app.change(|s| s.audio.processing.auto_gain = on) />
            <Toggle label="Компрессор" hint="Делает голос плотнее, как на радио."
                value=flag(|p| p.compressor)
                on_change=move |on| app.change(|s| s.audio.processing.compressor = on) />
            <Toggle label="Тишина между фразами" hint="Полностью закрывает микрофон, когда вы молчите."
                value=gate
                on_change=move |on| app.change(|s| s.audio.processing.gate = on) />
            <Show when=move || gate.get()>
                <Toggle label="Порог подбирается сам"
                    value=gate_auto
                    on_change=move |on| app.change(|s| s.audio.processing.gate_auto = on) />
                <Show when=move || !gate_auto.get()>
                    <Slider label="Порог срабатывания" value=processing(|p| p.gate_threshold_db)
                        min=-80.0 max=-10.0 step=1.0 format=decibels
                        on_change=move |v| edit(|p, v| p.gate_threshold_db = v, v) />
                </Show>
            </Show>
            <Slider label="Срез низких частот" value=processing(|p| p.high_pass_hz)
                min=0.0 max=300.0 step=10.0
                format=|v| if v == 0.0 { "выключен".into() } else { format!("{v:.0} Гц") }
                on_change=move |v| edit(|p, v| p.high_pass_hz = v, v) />
            <Slider label="Низкие" value=processing(|p| p.bass_db)
                min=-12.0 max=12.0 step=1.0 format=decibels
                on_change=move |v| edit(|p, v| p.bass_db = v, v) />
            <Slider label="Разборчивость" value=processing(|p| p.presence_db)
                min=-12.0 max=12.0 step=1.0 format=decibels
                on_change=move |v| edit(|p, v| p.presence_db = v, v) />
            <Slider label="Высокие" value=processing(|p| p.treble_db)
                min=-12.0 max=12.0 step=1.0 format=decibels
                on_change=move |v| edit(|p, v| p.treble_db = v, v) />
        </details>
    }
}

/// Проверка микрофона: слышно себя после обработки, видно уровни до и после.
#[component]
fn MicTest() -> impl IntoView {
    let app = app();
    let active = RwSignal::new(false);
    on_cleanup(move || {
        if active.get_untracked() {
            app.act("mic_test", json!({ "active": false }));
        }
    });
    let meter = move |read: fn(tgd_shared::MicLevel) -> f32| {
        // Логарифмическая шкала: 60 дБ на всю ширину.
        let level = read(app.level.get()).max(1e-6);
        format!("width:{:.0}%", ((20.0 * level.log10() + 60.0) / 60.0).clamp(0.0, 1.0) * 100.0)
    };
    view! {
        <div class="mic-test">
            <button class="secondary" on:click=move |_| {
                active.update(|a| *a = !*a);
                app.act("mic_test", json!({ "active": active.get_untracked() }));
            }>{move || if active.get() { "Закончить проверку" } else { "Проверить микрофон" }}</button>
            <div class="meters" class:open=move || app.level.get().open>
                <span>"До"</span><div class="meter"><i style=move || meter(|l| l.input)></i></div>
                <span>"После"</span><div class="meter"><i style=move || meter(|l| l.output)></i></div>
            </div>
            <Show when=move || active.get()>
                <small>"Говорите — вы услышите себя так, как слышат другие. Лучше в наушниках."</small>
            </Show>
        </div>
    }
}

#[component]
fn SavePreset() -> impl IntoView {
    let app = app();
    let name = RwSignal::new(String::new());
    let saved = move || app.settings.get().audio.custom_presets;
    view! {
        <form class="inline" on:submit=move |event| {
            event.prevent_default();
            let title = name.get_untracked().trim().to_owned();
            if title.is_empty() {
                return;
            }
            name.set(String::new());
            app.change(|s| {
                let preset = CustomPreset { name: title, processing: s.audio.processing.clone() };
                s.audio.custom_presets.retain(|p| p.name != preset.name);
                s.audio.custom_presets.push(preset);
            });
        }>
            <input placeholder="Сохранить текущие настройки как…" maxlength="24" bind:value=name />
            <button class="secondary" disabled=move || name.with(|n| n.trim().is_empty())>"Сохранить"</button>
        </form>
        <Show when=move || !saved().is_empty()>
            <div class="chips">
                <For each=saved key=|p| p.name.clone() let:preset>
                    {
                        let title = preset.name.clone();
                        view! {
                            <button class="remove" on:click=move |_| {
                                app.change(|s| s.audio.custom_presets.retain(|p| p.name != title));
                            }>"Удалить «" {preset.name} "»"</button>
                        }
                    }
                </For>
            </div>
        </Show>
    }
}

#[component]
fn StreamTab() -> impl IntoView {
    view! {
        <h3>"Качество стрима"</h3>
        <QualityChoice />
        <p class="hint">
            "Чем выше качество, тем больше нужно исходящего канала: для 1080p и 60 кадров — от 6 Мбит/с. Если картинка рассыпается, снизьте качество."
        </p>
    }
}

#[component]
fn HotkeysTab() -> impl IntoView {
    let app = app();
    let global = move || app.platform.with(|p| p.global_hotkeys);
    view! {
        <p class="hint">{move || if global() {
            "Работают поверх любых программ и игр."
        } else {
            "Wayland не даёт программам ловить клавиши за пределами своего окна, поэтому здесь они работают, только пока открыт TgDisco. Чтобы работали везде, войдите в систему с сеансом X11."
        }}</p>
        <HotkeyRow label="Микрофон" read=|h| &h.mute write=|h, v| h.mute = v />
        <HotkeyRow label="Весь звук" read=|h| &h.deafen write=|h, v| h.deafen = v />
        <HotkeyRow label="Говорить по нажатию" read=|h| &h.push_to_talk write=|h, v| h.push_to_talk = v />
        <HotkeyRow label="Выйти из канала" read=|h| &h.leave write=|h, v| h.leave = v />
        <HotkeyRow label="Оверлей" read=|h| &h.overlay write=|h, v| h.overlay = v />
    }
}

#[component]
fn HotkeyRow(
    label: &'static str,
    read: fn(&Hotkeys) -> &String,
    write: fn(&mut Hotkeys, String),
) -> impl IntoView {
    let app = app();
    let listening = RwSignal::new(false);
    let current = move || app.settings.with(|s| read(&s.hotkeys).clone());
    view! {
        <div class="row">
            <span class="row-text">{label}</span>
            <button
                class="secondary hotkey"
                on:click=move |_| listening.set(true)
                on:blur=move |_| listening.set(false)
                on:keydown=move |event| {
                    if !listening.get_untracked() {
                        return;
                    }
                    event.prevent_default();
                    event.stop_propagation();
                    if event.key() == "Escape" {
                        listening.set(false);
                    } else if let Some(keys) = combination(&event) {
                        listening.set(false);
                        app.change(|s| write(&mut s.hotkeys, keys));
                    }
                }
            >{move || match (listening.get(), current()) {
                (true, _) => "Нажмите сочетание…".into(),
                (false, keys) if keys.is_empty() => "Не задано".to_owned(),
                (false, keys) => keys,
            }}</button>
            <button
                class="link"
                disabled=move || current().is_empty()
                on:click=move |_| app.change(|s| write(&mut s.hotkeys, String::new()))
            >"Убрать"</button>
        </div>
    }
}

#[component]
fn OverlayTab() -> impl IntoView {
    let app = app();
    let mobile = app.platform.with_untracked(|p| p.mobile);
    let enabled = Signal::derive(move || app.settings.with(|s| s.overlay.enabled));
    view! {
        <Toggle
            label="Показывать оверлей"
            hint=if mobile {
                "Окошко поверх других приложений: кто в голосовом канале и кто говорит. Его можно перетащить, а касание открывает TgDisco. Телефон спросит разрешение: найдите TgDisco в списке и включите."
            } else {
                "Небольшое окно поверх игр: кто в голосовом канале и кто говорит. Клики проходят сквозь него."
            }
            value=enabled
            on_change=move |on| app.change(|s| s.overlay.enabled = on)
        />
        <Toggle
            label="Только говорящие"
            value=Signal::derive(move || app.settings.with(|s| s.overlay.speaking_only))
            on_change=move |on| app.change(|s| s.overlay.speaking_only = on)
        />
        {(!mobile).then(|| view! {
            <h3>"Где на экране"</h3>
            <div class="chips">
                {Corner::ALL.map(|corner| view! {
                    <button
                        class:selected=move || app.settings.with(|s| s.overlay.corner == corner)
                        on:click=move |_| app.change(|s| s.overlay.corner = corner)
                    >{corner.label()}</button>
                }).collect_view()}
            </div>
            <Slider
                label="Непрозрачность"
                value=Signal::derive(move || app.settings.with(|s| s.overlay.opacity))
                min=0.2 max=1.0 step=0.05 format=percent
                on_change=move |v| app.change(|s| s.overlay.opacity = v)
            />
            <Show when=move || enabled.get() && !app.platform.with(|p| p.overlay_on_top)>
                <p class="hint warn">"Перезапустите TgDisco: на Wayland оверлей держится поверх окон только после перезапуска."</p>
            </Show>
            <p class="hint">"Поверх игр в исключительном полноэкранном режиме окна не показываются. Включите в игре режим «окно без рамки»."</p>
        })}
    }
}

#[component]
fn PluginsTab() -> impl IntoView {
    let app = app();
    app.load_plugins();
    let install = move |_| {
        spawn_local(async move {
            let file = match api::pick_file(".zip,application/zip").await {
                Ok(Some(file)) => file,
                Ok(None) => return,
                Err(error) => return app.toast(true, error),
            };
            match api::call_bytes::<PluginManifest>("install_plugin", file.data, json!({})).await {
                // Сразу показываем, на что плагин претендует.
                Ok(manifest) => app.dialog.set(Some(Dialog::ApprovePlugin(manifest))),
                Err(error) => app.toast(true, error),
            }
        });
    };
    let mobile = app.platform.with_untracked(|p| p.mobile);
    view! {
        <div class="buttons start">
            <button on:click=install>"Установить из zip"</button>
            {(!mobile).then(|| view! {
                <button class="secondary" on:click=move |_| app.act("open_plugins_folder", json!({}))>
                    "Открыть папку"
                </button>
            })}
            <button class="link" on:click=move |_| {
                api::open_url("https://github.com/BooperFlow/TgDisco/blob/main/docs/PLUGINS.md");
            }>"Как написать свой"</button>
        </div>
        <Show when=move || app.plugins.with(Vec::is_empty)>
            <p class="hint">"Плагинов пока нет. Примеры лежат в репозитории TgDisco, в папке plugins."</p>
        </Show>
        <For
            each=move || app.plugins.get()
            key=|p| (p.manifest.id.clone(), p.manifest.version.clone(), p.enabled, p.needs_approval)
            let:plugin
        >
            <PluginRow plugin />
        </For>
    }
}

#[component]
fn PluginRow(plugin: PluginInfo) -> impl IntoView {
    let app = app();
    let PluginInfo { manifest, enabled, needs_approval, .. } = plugin;
    let id = manifest.id.clone();
    let removed = manifest.id.clone();
    let title = format!("{} {}", manifest.name, manifest.version);
    let hint = manifest.description.clone();
    view! {
        <div class="plugin">
            <Toggle
                label=title
                hint=hint
                value=Signal::stored(enabled)
                on_change=move |on| {
                    if on {
                        app.dialog.set(Some(Dialog::ApprovePlugin(manifest.clone())));
                    } else {
                        app.act("set_plugin_enabled", json!({ "id": id, "enabled": false }));
                    }
                }
            />
            {needs_approval.then(|| view! {
                <p class="hint warn">"Новая версия просит больше прав. Включите плагин заново, чтобы их увидеть."</p>
            })}
            <button class="link danger" on:click=move |_| app.act("remove_plugin", json!({ "id": removed }))>
                "Удалить"
            </button>
        </div>
    }
}
