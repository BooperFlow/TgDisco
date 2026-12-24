mod api;
mod channels;
mod chat;
mod dialogs;
mod keys;
mod login;
mod overlay;
mod report;
mod settings;
mod stage;
mod state;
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
    if api::window_label() == "overlay" {
        return overlay::Overlay().into_any();
    }
    app.start_main();
    keys::listen(app);
    keys::listen_back(app);
    let ready = Memo::new(move |_| matches!(app.auth.get(), AuthState::Ready { .. }));
    view! {
        <Show when=move || ready.get() fallback=login::Login>
            <main class="shell" class:detail=move || app.detail_open.get()>
                <channels::Rail />
                <channels::Sidebar />
                <chat::Main />
            </main>
        </Show>
        <dialogs::Dialogs />
        <widgets::Toasts />
    }
    .into_any()
}
