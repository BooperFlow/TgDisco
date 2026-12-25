//! Эмодзи: список с поиском по-русски, недавние, подсказки после двоеточия и реакции.

use std::sync::OnceLock;

use leptos::prelude::*;

use crate::api;
use crate::state::app;

/// Раздел и его эмодзи.
struct Group {
    name: &'static str,
    list: Vec<Emoji>,
}

struct Emoji {
    text: &'static str,
    name: &'static str,
    /// Имена как в Discord: `joy`, `fire`.
    codes: Vec<&'static str>,
    words: Vec<&'static str>,
}

/// Реакции, которые Telegram принимает от всех; в списке разрешённых группой их может быть меньше.
pub const REACTIONS: &str = "👍 👎 ❤ 🔥 🥰 👏 😁 🤔 🤯 😱 🤬 😢 🎉 🤩 🤮 💩 🙏 👌 🕊 🤡 🥱 🥴 😍 🐳 ❤‍🔥 🌚 🌭 💯 🤣 ⚡ 🍌 🏆 💔 🤨 😐 🍓 🍾 💋 🖕 😈 😴 😭 🤓 👻 👨‍💻 👀 🎃 🙈 😇 😨 🤝 ✍ 🤗 🫡 🎅 🎄 ☃ 💅 🤪 🗿 🆒 💘 🙉 🦄 😘 💊 🙊 😎 👾 🤷‍♂ 🤷 🤷‍♀ 😡";

const RECENT: usize = 32;

fn groups() -> &'static [Group] {
    static GROUPS: OnceLock<Vec<Group>> = OnceLock::new();
    GROUPS.get_or_init(|| parse(include_str!("../data/emoji.tsv")))
}

fn parse(data: &'static str) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for line in data.lines() {
        // Знак «#» есть и среди самих эмодзи (клавиша #️⃣), но там за ним сразу идёт не буква.
        if let Some(name) = line.strip_prefix('#').filter(|_| !line.contains('\t')) {
            groups.push(Group { name, list: Vec::new() });
            continue;
        }
        let mut fields = line.split('\t');
        let (Some(text), Some(name), Some(group)) =
            (fields.next(), fields.next(), groups.last_mut())
        else {
            continue;
        };
        let mut split = || -> Vec<&'static str> {
            fields.next().unwrap_or_default().split(',').filter(|w| !w.is_empty()).collect()
        };
        let (codes, words) = (split(), split());
        group.list.push(Emoji { text, name, codes, words });
    }
    groups
}

/// Насколько эмодзи подходит к запросу: меньше — лучше, `None` — не подходит.
fn rank(emoji: &Emoji, query: &str) -> Option<u8> {
    let starts = |text: &str| text.split([' ', '_', '-']).any(|word| word.starts_with(query));
    let name = emoji.name.to_lowercase().replace('ё', "е");
    if emoji.codes.contains(&query) || name == query {
        Some(0)
    } else if emoji.words.contains(&query)
        || name.starts_with(query)
        || emoji.codes.iter().any(|code| code.starts_with(query))
    {
        Some(1)
    } else if starts(&name) || emoji.words.iter().any(|word| starts(word)) {
        Some(2)
    } else if emoji.codes.iter().any(|code| starts(code)) {
        Some(3)
    } else {
        None
    }
}

fn search(query: &str, limit: usize) -> Vec<&'static Emoji> {
    let query = query.trim().to_lowercase().replace('ё', "е");
    if query.is_empty() {
        return Vec::new();
    }
    let all = groups().iter().flat_map(|group| &group.list);
    let mut found: Vec<_> = all.filter_map(|e| Some((rank(e, &query)?, e))).collect();
    // Сортировка устойчивая: при равенстве остаётся привычный порядок.
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().take(limit).map(|(_, emoji)| emoji).collect()
}

/// Слово после двоеточия, которое сейчас набирают: `(начало, слово)` в байтах текста.
///
/// Двоеточие должно начинать слово, иначе подсказки вылезали бы на «12:30» и ссылках.
fn typed(before_cursor: &str) -> Option<(usize, &str)> {
    let colon = before_cursor.rfind(':')?;
    let word = &before_cursor[colon + 1..];
    let fresh = before_cursor[..colon].chars().next_back().is_none_or(char::is_whitespace);
    let good = |c: char| c.is_alphanumeric() || c == '_';
    (fresh && word.chars().count() >= 2 && word.chars().all(good)).then_some((colon, word))
}

/// Подсказка после двоеточия.
#[derive(Clone, PartialEq)]
pub struct Hint {
    pub text: &'static str,
    pub name: &'static str,
    pub code: Option<&'static str>,
}

pub fn hints(before_cursor: &str) -> Vec<Hint> {
    let Some((_, word)) = typed(before_cursor) else { return Vec::new() };
    let hint =
        |e: &'static Emoji| Hint { text: e.text, name: e.name, code: e.codes.first().copied() };
    search(word, 8).into_iter().map(hint).collect()
}

/// Меняет набранное `:слово` на эмодзи; возвращает новый текст и место курсора в байтах.
pub fn complete(text: &str, cursor: usize, emoji: &str) -> (String, usize) {
    let start = typed(&text[..cursor]).map_or(cursor, |(start, _)| start);
    insert(text, start, cursor, &format!("{emoji} "))
}

pub fn insert(text: &str, start: usize, end: usize, what: &str) -> (String, usize) {
    let (start, end) = (start.min(end), start.max(end));
    (format!("{}{what}{}", &text[..start], &text[end..]), start + what.len())
}

/// Браузер считает курсор в единицах UTF-16, а строки Rust — в байтах.
pub fn bytes(text: &str, units: usize) -> usize {
    let mut passed = 0;
    for (at, letter) in text.char_indices() {
        if passed >= units {
            return at;
        }
        passed += letter.len_utf16();
    }
    text.len()
}

pub fn units(text: &str, bytes: usize) -> usize {
    text[..bytes].encode_utf16().count()
}

fn recent() -> Vec<String> {
    let saved = api::recall("emoji").unwrap_or_default();
    saved.split(' ').filter(|e| !e.is_empty()).map(str::to_owned).collect()
}

pub fn remember(emoji: &str) {
    let mut list = recent();
    list.retain(|old| old != emoji);
    list.insert(0, emoji.to_owned());
    list.truncate(RECENT);
    api::remember("emoji", &list.join(" "));
}

/// Разметка кнопок. Недавние приходят из хранилища, поэтому лишние знаки обезвреживаем и там.
fn cells<'a>(list: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    let safe = |text: &str| text.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
    list.map(|(text, name)| {
        format!(r#"<button type="button" title="{}">{}</button>"#, safe(name), safe(text))
    })
    .collect()
}

/// Эмодзи из набора Telegram. Пока картинка не готова или её нет, виден обычный.
#[component]
pub fn CustomEmoji(id: String, #[prop(into)] text: String) -> impl IntoView {
    let app = app();
    app.learn_emoji(&id);
    let host = NodeRef::<leptos::html::I>::new();
    let known = id.clone();
    let kind = Memo::new(move |_| app.emoji.with(|emoji| emoji.get(&known).cloned()));
    let key = format!("emoji:{id}:file");
    Effect::new(move |_| {
        let (Some(host), Some(kind)) = (host.get(), kind.get()) else { return };
        let stop = StoredValue::new_local(api::show_sticker(&host, &key, &kind.mime, || {}));
        on_cleanup(move || {
            stop.with_value(|stop| {
                let _ = stop.call0(&wasm_bindgen::JsValue::NULL);
            });
        });
    });
    view! {
        <span class="custom-emoji" class:mono=move || kind.with(|k| k.as_ref().is_some_and(|k| k.mono))>
            <span>{text}</span>
            <i node_ref=host></i>
        </span>
    }
}

/// Панель эмодзи: недавние, все разделы подряд и поиск сверху.
#[component]
pub fn EmojiPanel(on_pick: impl Fn(&str) + Copy + Send + Sync + 'static) -> impl IntoView {
    let app = app();
    let query = RwSignal::new(String::new());
    let grid = NodeRef::<leptos::html::Div>::new();
    let pick = move |emoji: &str| {
        remember(emoji);
        on_pick(emoji);
    };
    // Недавние читаем один раз: переставлять кнопки под пальцем нельзя.
    let used = StoredValue::new(recent());
    let jump = move |section: usize| {
        query.set(String::new());
        request_animation_frame(move || {
            let Some(grid) = grid.get_untracked() else { return };
            if let Ok(Some(title)) = grid.query_selector(&format!("[data-section='{section}']")) {
                title.scroll_into_view();
            }
        });
    };
    let field = NodeRef::<leptos::html::Input>::new();
    Effect::new(move |_| {
        // На телефоне клавиатура закрыла бы саму панель.
        if let Some(field) = field.get()
            && !app.platform.with_untracked(|p| p.mobile)
        {
            let _ = field.focus();
        }
    });
    view! {
        <input
            node_ref=field
            class="emoji-search"
            type="search"
            placeholder="Найти эмодзи"
            aria-label="Найти эмодзи"
            bind:value=query
            on:keydown=move |event| {
                if event.key() == "Enter" {
                    event.prevent_default();
                    if let Some(first) = search(&query.get_untracked(), 1).first() {
                        pick(first.text);
                    }
                }
            }
        />
        // Кнопок почти две тысячи, поэтому это готовая разметка и один обработчик на всех.
        <div class="emoji-grid" node_ref=grid on:click=move |event| {
            let pressed = event_target::<web_sys::Element>(&event).closest("button").ok().flatten();
            if let Some(emoji) = pressed.and_then(|button| button.text_content()) {
                pick(&emoji);
            }
        }>
            {move || {
                let wanted = query.get();
                if !wanted.trim().is_empty() {
                    let found = search(&wanted, 120);
                    if found.is_empty() {
                        return view! { <p class="hint">"Ничего не нашлось"</p> }.into_any();
                    }
                    let found = cells(found.into_iter().map(|e| (e.text, e.name)));
                    return view! { <div class="emoji-cells" inner_html=found></div> }.into_any();
                }
                let used = used.get_value();
                view! {
                    {(!used.is_empty()).then(|| view! {
                        <h3>"Недавние"</h3>
                        <div class="emoji-cells" inner_html=cells(used.iter().map(|e| (e.as_str(), "")))></div>
                    })}
                    {groups().iter().enumerate().map(|(section, group)| view! {
                        <h3 data-section=section.to_string()>{group.name}</h3>
                        <div class="emoji-cells far" inner_html=cells(group.list.iter().map(|e| (e.text, e.name)))></div>
                    }).collect_view()}
                }.into_any()
            }}
        </div>
        <div class="emoji-sections" role="tablist">
            {groups().iter().enumerate().map(|(section, group)| view! {
                <button type="button" role="tab" title=group.name on:click=move |_| jump(section)>
                    {group.list.first().map(|e| e.text)}
                </button>
            }).collect_view()}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(query: &str) -> &'static str {
        search(query, 1).first().map_or("", |e| e.text)
    }

    #[test]
    fn list_is_complete() {
        let names: Vec<_> = groups().iter().map(|g| g.name).collect();
        assert_eq!(names.len(), 9, "{names:?}");
        assert_eq!(groups().iter().map(|g| g.list.len()).sum::<usize>(), 1870);
        assert!(groups().iter().flat_map(|g| &g.list).any(|e| e.text.starts_with('#')));
    }

    #[test]
    fn finds_by_russian_words_and_discord_names() {
        assert_eq!(first("огонь"), "🔥");
        assert_eq!(first("ОГОНЬ"), "🔥");
        assert_eq!(first("joy"), "😂");
        assert!(search("слёзы", 10).iter().any(|e| e.text == "😂"));
        assert!(search("", 10).is_empty());
        assert!(search("абракадабра", 10).is_empty());
    }

    #[test]
    fn colon_word_is_replaced_at_the_cursor() {
        assert!(hints("в 12:30").is_empty());
        assert!(hints("https://a").is_empty());
        assert!(hints("ну :о").is_empty());
        assert_eq!(hints("ну :огонь")[0].text, "🔥");
        let text = "ну :fire и всё";
        let cursor = "ну :fire".len();
        let (text, cursor) = complete(text, cursor, "🔥");
        assert_eq!(text, "ну 🔥  и всё");
        assert_eq!(&text[..cursor], "ну 🔥 ");
    }

    #[test]
    fn cursor_survives_wide_letters() {
        let text = "а🔥б";
        assert_eq!(bytes(text, 0), 0);
        assert_eq!(bytes(text, 3), "а🔥".len());
        assert_eq!(bytes(text, 99), text.len());
        assert_eq!(units(text, "а🔥".len()), 3);
    }
}
