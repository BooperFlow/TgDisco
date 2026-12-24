//! Отчёт о проблеме: человек видит всё, что отправит, и отправляет сам.

use leptos::prelude::*;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::json;

use crate::api;
use crate::state::app;

const ISSUES: &str = "https://github.com/BooperFlow/TgDisco/issues/new?template=bug.yml";

#[component]
pub fn Report() -> impl IntoView {
    let app = app();
    let (what, details) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    app.fetch("report", json!({}), move |text: String| {
        details.try_set(text);
    });
    let whole = move || format!("{}\n\n{}", what.get_untracked(), details.get_untracked());
    view! {
        <form on:submit=move |event| {
            event.prevent_default();
            // Windows не открывает из программ очень длинные ссылки, GitHub не принимает их вовсе.
            let limit = if app.platform.with_untracked(|p| p.os == "windows") { 2000 } else { 7000 };
            let (url, complete) =
                issue_url(&what.get_untracked(), &details.get_untracked(), limit);
            if !complete {
                let _ = api::copy_text(&whole());
                app.toast(false, "Отчёт не поместился в ссылку. Он скопирован целиком — вставьте его в черновик");
            }
            api::open_url(&url);
            app.dialog.set(None);
        }>
            <label>
                "Что случилось"
                <textarea rows="4" autofocus placeholder="Что вы делали и что пошло не так" bind:value=what></textarea>
            </label>
            <label>
                "Технические данные"
                <textarea class="technical" rows="9" spellcheck="false" bind:value=details></textarea>
            </label>
            <p class="hint">
                "Отчёт откроется черновиком на GitHub, отправите его вы сами. Его увидят все, поэтому проверьте, нет ли в тексте личного."
            </p>
            <p class="hint">
                "Нет аккаунта GitHub? Скопируйте отчёт и пришлите тому, кто посоветовал вам TgDisco."
            </p>
            <div class="buttons">
                <button type="button" class="secondary" on:click=move |_| app.copy(whole())>"Скопировать"</button>
                <button>"Открыть черновик"</button>
            </div>
        </form>
    }
}

/// Ссылка на заполненный черновик. Лишнее отрезается с конца: там самые старые записи журнала.
fn issue_url(what: &str, details: &str, limit: usize) -> (String, bool) {
    let mut url = format!("{ISSUES}&what=");
    let mut complete = push(&mut url, what, limit);
    url.push_str("&details=");
    complete &= push(&mut url, details, limit);
    (url, complete)
}

fn push(url: &mut String, text: &str, limit: usize) -> bool {
    let mut buffer = [0; 4];
    for letter in text.chars() {
        let encoded = utf8_percent_encode(letter.encode_utf8(&mut buffer), NON_ALPHANUMERIC);
        let size: usize = encoded.clone().map(str::len).sum();
        // Запас — на «&details=», которое дописывается после текста.
        if url.len() + size + 9 > limit {
            return false;
        }
        url.extend(encoded);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_report_fits_whole() {
        let (url, complete) = issue_url("a&b", "c d", 2000);
        assert_eq!(url, format!("{ISSUES}&what=a%26b&details=c%20d"));
        assert!(complete);
    }

    #[test]
    fn long_report_is_cut_between_letters() {
        let (url, complete) = issue_url("звук", &"ж".repeat(5000), 2000);
        assert!(!complete);
        assert!(url.len() <= 2000 && url.len() > 1900);
        assert!(url.ends_with("%D0%B6"));
        let (url, complete) = issue_url(&"ж".repeat(5000), "x", 2000);
        assert!(!complete && url.len() <= 2000 + 9);
    }
}
