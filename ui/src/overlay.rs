use leptos::prelude::*;
use tgd_shared::VoiceStatus;

use crate::state::app;
use crate::widgets::{Glyph, Icon, UserAvatar};

/// Содержимое прозрачного окна поверх игр.
#[component]
pub fn Overlay() -> impl IntoView {
    let app = app();
    let _ = document().body().map(|body| body.set_class_name("overlay-window"));
    let people = Memo::new(move |_| {
        let speaking = app.speaking.get();
        let only = app.settings.with(|s| s.overlay.speaking_only);
        let voice = app.voice.get();
        let mut people = Vec::new();
        if voice.status != VoiceStatus::Idle {
            people = voice.participants;
            people.retain(|p| !only || speaking.contains(&p.user.id));
            people.truncate(12);
        }
        people
    });
    view! {
        <div class="overlay" style=move || format!("opacity:{}", app.settings.with(|s| s.overlay.opacity))>
            <For each=move || people.get() key=|p| (p.user.id, p.muted, p.screen.is_some()) let:person>
                {
                    let id = person.user.id;
                    view! {
                        <div class="overlay-person" class:speaking=move || app.speaking.with(|s| s.contains(&id))>
                            <UserAvatar user=person.user.clone() />
                            <span>{person.user.name}</span>
                            {person.muted.then(|| view! { <Glyph icon=Icon::MicOff /> })}
                            {person.screen.is_some().then(|| view! { <Glyph icon=Icon::Screen /> })}
                        </div>
                    }
                }
            </For>
        </div>
    }
}
