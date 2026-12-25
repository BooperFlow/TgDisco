mod account;
mod api;
mod calls;
mod channels;
mod chat;
mod dialogs;
mod emoji;
mod keys;
mod login;
mod look;
mod media;
mod menus;
mod notifications;
mod outgoing;
mod overlay;
mod people;
mod player;
mod privacy;
mod rail;
mod report;
mod settings;
mod sound;
mod stage;
mod state;
mod stickers;
mod system;
mod widgets;

use leptos::prelude::*;
use tgd_shared::AuthState;

use crate::state::App;

fn main() {
    console_error_panic_hook::set_once();
    mount_to_body(Root);
}

#[component]
fn Root() -> impl IntoView {
    let app = App::new();
    provide_context(app);
    app.start();
    look::follow(app);
    if api::in_overlay() {
        return overlay::Overlay().into_any();
    }
    app.start_main();
    keys::listen(app);
    keys::listen_back(app);
    let ready = Memo::new(move |_| matches!(app.auth.get(), AuthState::Ready { .. }));
    view! {
        <Show when=move || ready.get() fallback=login::Login>
            <main
                class="shell"
                class:detail=move || app.detail_open.get()
                class:bubbles=move || app.settings.with(|s| s.appearance.bubbles)
                style=move || format!("--scale:{}", app.settings.with(|s| s.appearance.text_scale))
            >
                <rail::Rail />
                <channels::Sidebar />
                <chat::Main />
            </main>
            <calls::Incoming />
        </Show>
        <dialogs::Dialogs />
        <menus::ContextMenu />
        <widgets::Toasts />
    }
    .into_any()
}
