//! Проигрыватель Android: музыка и голосовые, которые звучат и за пределами окна.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    /// Ключ вложения, тот же, что для команды `media`.
    pub key: String,
    pub title: String,
    pub artist: String,
    /// Чужое голосовое, которое ещё не слушали: как зазвучит, отметим прослушанным.
    pub unheard: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerState {
    pub key: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub loading: bool,
    /// Секунды.
    pub position: f64,
    /// Секунды; 0 — пока неизвестно.
    pub length: f64,
    pub speed: f64,
}
