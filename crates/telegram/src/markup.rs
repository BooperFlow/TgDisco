//! Разметка сообщений в стиле Discord → сущности Telegram.
//!
//! Понимает `**жирный**`, `*курсив*`, `_курсив_`, `__подчёркнутый__`, `~~зачёркнутый~~`,
//! `||спойлер||`, `` `код` `` и блоки из трёх обратных кавычек. Незакрытые маркеры остаются текстом.

use grammers_tl_types as tl;
use tl::enums::MessageEntity as E;

const MARKERS: [(&str, Kind); 7] = [
    // Длинные маркеры раньше коротких: `**` — не два курсива.
    ("**", Kind::Bold),
    ("__", Kind::Underline),
    ("~~", Kind::Strike),
    ("||", Kind::Spoiler),
    ("*", Kind::Italic),
    ("_", Kind::Italic),
    ("`", Kind::Code),
];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Bold,
    Italic,
    Underline,
    Strike,
    Spoiler,
    Code,
}

pub fn parse(source: &str) -> (String, Vec<E>) {
    let mut out = Output::default();
    out.walk(source);
    out.entities.sort_by_key(E::offset);
    (out.text, out.entities)
}

#[derive(Default)]
struct Output {
    text: String,
    entities: Vec<E>,
}

impl Output {
    fn position(&self) -> i32 {
        self.text.encode_utf16().count() as i32
    }

    fn walk(&mut self, mut rest: &str) {
        let mut previous: Option<char> = None;
        while let Some(next) = rest.chars().next() {
            if let Some(after) = rest.strip_prefix("```")
                && let Some(end) = after.find("```")
            {
                let (language, body) = split_language(&after[..end]);
                let offset = self.position();
                self.text.push_str(body);
                let length = self.position() - offset;
                if length > 0 {
                    self.entities.push(
                        tl::types::MessageEntityPre { offset, length, language: language.into() }
                            .into(),
                    );
                }
                rest = &after[end + 3..];
                previous = Some('`');
                continue;
            }
            if let Some((inner, tail, kind)) = delimited(rest, previous) {
                let offset = self.position();
                if kind == Kind::Code {
                    self.text.push_str(inner);
                } else {
                    self.walk(inner);
                }
                let length = self.position() - offset;
                if length > 0 {
                    self.entities.push(entity(kind, offset, length));
                }
                rest = tail;
                previous = Some('*');
                continue;
            }
            self.text.push(next);
            previous = Some(next);
            rest = &rest[next.len_utf8()..];
        }
    }
}

/// Если `rest` начинается с закрытой пары маркеров, возвращает содержимое и остаток.
fn delimited(rest: &str, previous: Option<char>) -> Option<(&str, &str, Kind)> {
    let (marker, kind) = MARKERS.into_iter().find(|(m, _)| rest.starts_with(m))?;
    // Подчёркивания внутри слов — это snake_case, а не разметка.
    let word = marker.starts_with('_');
    if word && previous.is_some_and(char::is_alphanumeric) {
        return None;
    }
    let body = &rest[marker.len()..];
    if body.starts_with(char::is_whitespace) {
        return None;
    }
    let mut from = 0;
    while let Some(found) = body[from..].find(marker) {
        let end = from + found;
        let tail = &body[end + marker.len()..];
        // `*` не закрывается половинкой от `**`.
        let half = marker.len() == 1 && kind != Kind::Code && tail.starts_with(marker);
        let spaced = kind != Kind::Code && body[..end].ends_with(char::is_whitespace);
        let glued = word && tail.chars().next().is_some_and(char::is_alphanumeric);
        if end > 0 && !half && !spaced && !glued {
            return Some((&body[..end], tail, kind));
        }
        from = end + if half { marker.len() * 2 } else { marker.len() };
        if from > body.len() {
            break;
        }
    }
    None
}

fn split_language(body: &str) -> (&str, &str) {
    match body.split_once('\n') {
        Some((first, code))
            if !first.is_empty()
                && first.chars().all(|c| c.is_ascii_alphanumeric() || c == '+') =>
        {
            (first, code.trim_end_matches('\n'))
        }
        Some(("", code)) => ("", code.trim_end_matches('\n')),
        _ => ("", body),
    }
}

fn entity(kind: Kind, offset: i32, length: i32) -> E {
    match kind {
        Kind::Bold => tl::types::MessageEntityBold { offset, length }.into(),
        Kind::Italic => tl::types::MessageEntityItalic { offset, length }.into(),
        Kind::Underline => tl::types::MessageEntityUnderline { offset, length }.into(),
        Kind::Strike => tl::types::MessageEntityStrike { offset, length }.into(),
        Kind::Spoiler => tl::types::MessageEntitySpoiler { offset, length }.into(),
        Kind::Code => tl::types::MessageEntityCode { offset, length }.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(source: &str, text: &str, spans: &[(&str, i32, i32)]) {
        let (parsed, entities) = parse(source);
        assert_eq!(parsed, text, "{source}");
        let found: Vec<_> = entities
            .iter()
            .map(|e| {
                let name = match e {
                    E::Bold(_) => "b",
                    E::Italic(_) => "i",
                    E::Underline(_) => "u",
                    E::Strike(_) => "s",
                    E::Spoiler(_) => "||",
                    E::Code(_) => "c",
                    E::Pre(_) => "pre",
                    _ => "?",
                };
                (name, e.offset(), e.length())
            })
            .collect();
        assert_eq!(found, spans, "{source}");
    }

    #[test]
    fn parses_common_markup() {
        check("**да** и *нет*", "да и нет", &[("b", 0, 2), ("i", 5, 3)]);
        check(
            "__a__ ~~b~~ ||c|| `d`",
            "a b c d",
            &[("u", 0, 1), ("s", 2, 1), ("||", 4, 1), ("c", 6, 1)],
        );
        check("**a *b* c**", "a b c", &[("b", 0, 5), ("i", 2, 1)]);
        check("```rust\nlet a = 1;\n```", "let a = 1;", &[("pre", 0, 10)]);
    }

    #[test]
    fn leaves_ordinary_text_alone() {
        for text in ["2 * 3 * 4", "snake_case_name", "**не закрыт", "a ** b", "`", "||", "* пункт"]
        {
            check(text, text, &[]);
        }
    }

    #[test]
    fn code_is_literal_and_offsets_are_utf16() {
        check("`**x**`", "**x**", &[("c", 0, 5)]);
        check("😀 **я**", "😀 я", &[("b", 3, 1)]);
    }
}
