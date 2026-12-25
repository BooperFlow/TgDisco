//! Вид приложения: тема, цвет, фон — и вкладка, где их выбирают.

use leptos::prelude::*;
use serde_json::json;
use tgd_shared::{Accent, Appearance, DoubleClick, Theme, Wallpaper};

use crate::api;
use crate::chat::QUICK_REACTIONS;
use crate::state::{App, app};
use crate::widgets::{Choice, Slider, Toggle, percent};

/// Держит страницу в выбранном виде.
pub fn follow(app: App) {
    let system_light = RwSignal::new(api::system_light());
    api::on_system_light(move || system_light.set(api::system_light()));
    let look = Memo::new(move |_| {
        app.settings.with(|s| {
            let look = &s.appearance;
            let theme = look.theme.name(system_light.get());
            json!({
                "theme": theme,
                "colors": colors(look.accent, theme == "light"),
                "wallpaper": look.wallpaper.name(),
                "calm": !look.animations,
                "system": look.theme == Theme::System,
            })
            .to_string()
        })
    });
    Effect::new(move |_| api::apply_look(&look.get()));
}

/// Насыщенность и светлота, при которых цвет читается и сам, и под надписью.
fn tone(accent: Accent, light: bool) -> (u8, u8) {
    match (accent, light) {
        (Accent::Teal, false) => (70, 45),
        (Accent::Blue, false) => (85, 64),
        (Accent::Violet, false) => (85, 74),
        (Accent::Pink, false) => (75, 69),
        (Accent::Red, false) => (85, 68),
        (Accent::Orange, false) => (85, 58),
        (Accent::Green, false) => (50, 50),
        (Accent::Teal, true) => (85, 23),
        (Accent::Blue, true) => (80, 37),
        (Accent::Violet, true) => (55, 48),
        (Accent::Pink, true) => (65, 38),
        (Accent::Red, true) => (65, 40),
        (Accent::Orange, true) => (90, 27),
        (Accent::Green, true) => (70, 23),
    }
}

fn colors(accent: Accent, light: bool) -> String {
    // Бирюзовый в тёмной теме — родной цвет таблицы стилей.
    if accent == Accent::Teal && !light {
        return String::new();
    }
    let hue = accent.hue();
    let (saturation, lightness) = tone(accent, light);
    let main = format!("{hue} {saturation}% {lightness}%");
    let (ink, own, own_dim, text) = match light {
        true => ("0 0% 100%", "50% 87%", "35% 27%", main.clone()),
        false => ("0 0% 6%", "36% 19%", "36% 76%", format!("{hue} 65% 78%")),
    };
    format!(
        ":root {{ --accent: hsl({main}); --accent-ink: hsl({ink}); --accent-soft: hsl({main} / .15); \
         --accent-text: hsl({text}); --own: hsl({hue} {own}); --own-dim: hsl({hue} {own_dim}); }}"
    )
}

#[component]
pub fn ChatsTab() -> impl IntoView {
    let app = app();
    let mobile = app.platform.with_untracked(|p| p.mobile);
    let change = move |edit: &dyn Fn(&mut Appearance)| app.change(|s| edit(&mut s.appearance));
    let double_click = Signal::derive(move || app.settings.with(|s| s.appearance.double_click));
    let themed = move || app.plugins.with(|p| p.iter().any(|p| p.enabled && p.style.is_some()));
    view! {
        <Preview />
        <h3>"Тема"</h3>
        <div class="group"><div class="chips">
            {Theme::ALL.map(|theme| view! {
                <button
                    class:selected=move || app.settings.with(|s| s.appearance.theme == theme)
                    on:click=move |_| change(&|a| a.theme = theme)
                >{theme.label()}</button>
            }).collect_view()}
        </div></div>
        <Show when=themed>
            <p class="hint warn">"Включена тема из плагина. Она перекрывает цвета, выбранные здесь."</p>
        </Show>
        <h3>"Цвет"</h3>
        <div class="group"><div class="hues accents">
            {Accent::ALL.map(|accent| view! {
                <button
                    title=accent.label()
                    aria-label=accent.label()
                    style=format!("--hue:{}", accent.hue())
                    class:selected=move || app.settings.with(|s| s.appearance.accent == accent)
                    on:click=move |_| change(&|a| a.accent = accent)
                ></button>
            }).collect_view()}
        </div></div>
        <h3>"Фон чата"</h3>
        <div class="group"><div class="wallpapers">
            {Wallpaper::ALL.map(|wallpaper| view! {
                <button
                    class:selected=move || app.settings.with(|s| s.appearance.wallpaper == wallpaper)
                    on:click=move |_| change(&|a| a.wallpaper = wallpaper)
                ><i class=wallpaper.name()></i>{wallpaper.label()}</button>
            }).collect_view()}
        </div></div>
        <h3>"Сообщения"</h3>
        <div class="group">
        <Slider
            label="Размер текста"
            value=Signal::derive(move || app.settings.with(|s| s.appearance.text_scale))
            min=0.8 max=1.6 step=0.05 format=percent
            on_change=move |v| change(&|a| a.text_scale = v)
        />
        <Toggle
            label="Сообщения в пузырях"
            hint="Каждое сообщение отдельно, как в Telegram. Выключите, если привычнее сплошная лента Discord."
            value=Signal::derive(move || app.settings.with(|s| s.appearance.bubbles))
            on_change=move |on| change(&|a| a.bubbles = on)
        />
        <Choice
            label="Двойное нажатие на сообщение"
            options=DoubleClick::ALL.map(|c| (c, c.label().to_owned())).to_vec()
            value=double_click
            on_change=move |choice| change(&|a| a.double_click = choice)
        />
        <Show when=move || double_click.get() == DoubleClick::React>
            <div class="chips">
                {QUICK_REACTIONS.map(|emoji| view! {
                    <button
                        aria-label=format!("Реакция {emoji}")
                        class:selected=move || app.settings.with(|s| s.appearance.reaction == emoji)
                        on:click=move |_| change(&|a| a.reaction = emoji.into())
                    >{emoji}</button>
                }).collect_view()}
            </div>
        </Show>
        {(!mobile).then(|| view! {
            <Toggle
                label="Отправлять по Enter"
                hint="Новая строка — Shift+Enter. Если выключить, отправляет Ctrl+Enter."
                value=Signal::derive(move || app.settings.with(|s| s.appearance.enter_sends))
                on_change=move |on| change(&|a| a.enter_sends = on)
            />
        })}
        <Toggle
            label="Анимации"
            hint="Движение в стикерах и плавные переходы. Без них приложение меньше нагружает компьютер и батарею."
            value=Signal::derive(move || app.settings.with(|s| s.appearance.animations))
            on_change=move |on| change(&|a| a.animations = on)
        />
        </div>
    }
}

/// Пара сообщений, на которых сразу видно выбранное.
#[component]
fn Preview() -> impl IntoView {
    let app = app();
    view! {
        <div
            class="shell-look"
            class:bubbles=move || app.settings.with(|s| s.appearance.bubbles)
            style=move || format!("--scale:{}", app.settings.with(|s| s.appearance.text_scale))
            aria-hidden="true"
        >
            <div class="messages settings-preview">
                <div class="message head">
                    <span class="avatar" style="--hue:200">"К"</span>
                    <div class="bubble">
                        <header><span class="author" style="--hue:200">"Костя"</span></header>
                        <div class="text">"Залетайте в голосовой, начинаем"</div>
                        <small class="stamp"><time>"20:01"</time></small>
                    </div>
                </div>
                <div class="message head own">
                    <span class="avatar" style="--hue:30">"Я"</span>
                    <div class="bubble">
                        <header><span class="author" style="--hue:30">"Вы"</span></header>
                        <blockquote class="reply"><strong>"Костя"</strong><span>"Залетайте в голосовой"</span></blockquote>
                        <div class="text">"Уже иду"</div>
                        <small class="stamp"><time>"20:02"</time></small>
                    </div>
                </div>
            </div>
        </div>
    }
}
