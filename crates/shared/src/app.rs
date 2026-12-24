//! Настройки самого приложения: вид, память, прокси, запуск.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    /// Как в системе.
    System,
    #[default]
    Dark,
    Black,
    Light,
}

impl Theme {
    pub const ALL: [Self; 4] = [Self::System, Self::Dark, Self::Black, Self::Light];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "Как в системе",
            Self::Dark => "Тёмная",
            Self::Black => "Чёрная",
            Self::Light => "Светлая",
        }
    }

    /// Имя для таблицы стилей. `system_light` — светлая ли сейчас система.
    pub fn name(self, system_light: bool) -> &'static str {
        match self {
            Self::System if system_light => "light",
            Self::System | Self::Dark => "dark",
            Self::Black => "black",
            Self::Light => "light",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Accent {
    #[default]
    Teal,
    Blue,
    Violet,
    Pink,
    Red,
    Orange,
    Green,
}

impl Accent {
    pub const ALL: [Self; 7] =
        [Self::Teal, Self::Blue, Self::Violet, Self::Pink, Self::Red, Self::Orange, Self::Green];

    pub fn label(self) -> &'static str {
        match self {
            Self::Teal => "Бирюзовый",
            Self::Blue => "Синий",
            Self::Violet => "Фиолетовый",
            Self::Pink => "Розовый",
            Self::Red => "Красный",
            Self::Orange => "Оранжевый",
            Self::Green => "Зелёный",
        }
    }

    /// Оттенок в градусах.
    pub fn hue(self) -> u16 {
        match self {
            Self::Teal => 170,
            Self::Blue => 210,
            Self::Violet => 262,
            Self::Pink => 325,
            Self::Red => 4,
            Self::Orange => 32,
            Self::Green => 135,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wallpaper {
    #[default]
    Plain,
    Accent,
    Dusk,
    Forest,
    Sea,
}

impl Wallpaper {
    pub const ALL: [Self; 5] = [Self::Plain, Self::Accent, Self::Dusk, Self::Forest, Self::Sea];

    pub fn label(self) -> &'static str {
        match self {
            Self::Plain => "Без фона",
            Self::Accent => "В цвет темы",
            Self::Dusk => "Сумерки",
            Self::Forest => "Лес",
            Self::Sea => "Море",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Accent => "accent",
            Self::Dusk => "dusk",
            Self::Forest => "forest",
            Self::Sea => "sea",
        }
    }
}

/// Что делает двойное нажатие на сообщение.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DoubleClick {
    #[default]
    React,
    Reply,
    Nothing,
}

impl DoubleClick {
    pub const ALL: [Self; 3] = [Self::React, Self::Reply, Self::Nothing];

    pub fn label(self) -> &'static str {
        match self {
            Self::React => "Ставит реакцию",
            Self::Reply => "Отвечает",
            Self::Nothing => "Ничего",
        }
    }
}

/// Как выглядит и ведёт себя переписка.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub theme: Theme,
    pub accent: Accent,
    pub wallpaper: Wallpaper,
    /// Размер текста, 1.0 = обычный.
    pub text_scale: f32,
    /// Каждое сообщение в своём пузыре; иначе — сплошной лентой.
    pub bubbles: bool,
    /// Enter отправляет, Shift+Enter переносит строку; иначе наоборот — Ctrl+Enter отправляет.
    pub enter_sends: bool,
    pub double_click: DoubleClick,
    /// Реакция, которую ставит двойное нажатие.
    pub reaction: String,
    /// Движение в интерфейсе и стикерах.
    pub animations: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: Theme::default(),
            accent: Accent::default(),
            wallpaper: Wallpaper::default(),
            text_scale: 1.0,
            bubbles: true,
            enter_sends: true,
            double_click: DoubleClick::default(),
            reaction: "👍".into(),
            animations: true,
        }
    }
}

/// Когда загружать фото и кадры видео самому.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoLoad {
    #[default]
    Always,
    /// Только без оплаты за трафик: Wi-Fi или провод.
    Free,
    Never,
}

impl AutoLoad {
    pub const ALL: [Self; 3] = [Self::Always, Self::Free, Self::Never];

    pub fn label(self) -> &'static str {
        match self {
            Self::Always => "Всегда",
            Self::Free => "Только по Wi-Fi",
            Self::Never => "Никогда",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StorageSettings {
    pub photos: AutoLoad,
    /// Сколько дней хранить загруженное; 0 — всегда.
    pub keep_days: u32,
    /// Предел в мегабайтах; 0 — без предела.
    pub limit_mb: u32,
    /// Куда сохранять файлы; `None` — в «Загрузки».
    pub downloads: Option<String>,
}

impl Default for StorageSettings {
    fn default() -> Self {
        Self { photos: AutoLoad::default(), keep_days: 30, limit_mb: 2048, downloads: None }
    }
}

/// Сколько места занимает загруженное, байты.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheUsage {
    pub media: u64,
    pub avatars: u64,
    pub stickers: u64,
}

impl CacheUsage {
    pub fn total(self) -> u64 {
        self.media + self.avatars + self.stickers
    }
}

/// Прокси SOCKS5 для переписки. Голос идёт напрямую: ему нужен UDP.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxySettings {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
}

/// Запуск и окно на компьютере.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SystemSettings {
    /// Запускаться вместе с системой.
    pub autostart: bool,
    /// При таком запуске не показывать окно.
    pub start_hidden: bool,
    /// Закрытое окно прячется в значок у часов, а не завершает программу.
    pub tray: bool,
}

impl Default for SystemSettings {
    fn default() -> Self {
        Self { autostart: false, start_hidden: true, tray: true }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_settings_keep_their_look() {
        let old = r#"{"text_scale":1.2,"bubbles":false,"enter_sends":true}"#;
        let read: Appearance = serde_json::from_str(old).unwrap();
        assert_eq!((read.text_scale, read.bubbles), (1.2, false));
        assert_eq!((read.theme, read.accent), (Theme::Dark, Accent::Teal));
    }

    #[test]
    fn system_theme_follows_the_system() {
        assert_eq!(Theme::System.name(true), "light");
        assert_eq!(Theme::System.name(false), "dark");
        assert_eq!(Theme::Dark.name(true), "dark", "выбранную тему система не меняет");
    }
}
