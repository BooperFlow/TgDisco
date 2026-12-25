use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sticker {
    /// Строкой: число не помещается в JavaScript без потерь.
    pub id: String,
    pub emoji: String,
    /// Ключ неподвижной картинки для команды `media`.
    pub preview: String,
}

/// Чем нарисован эмодзи из набора Telegram. Файл отдаёт команда `media` по ключу `emoji:<id>:file`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomEmoji {
    pub id: String,
    pub mime: String,
    /// Одноцветный: красить его надо под текст.
    pub mono: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StickerSet {
    pub id: String,
    pub title: String,
    pub count: i32,
}

/// Сколько столбиков у голосового сообщения и какой они бывают высоты.
pub const WAVE_BARS: usize = 100;
pub const WAVE_MAX: u8 = 31;

/// Telegram хранит громкость голосового сообщения по пять бит на столбик.
pub fn pack_waveform(levels: &[u8]) -> Vec<u8> {
    let mut packed = vec![0; (levels.len() * 5).div_ceil(8)];
    for (index, level) in levels.iter().enumerate() {
        let level = u16::from((*level).min(WAVE_MAX)) << (index * 5 % 8);
        let byte = index * 5 / 8;
        packed[byte] |= level as u8;
        if let Some(next) = packed.get_mut(byte + 1) {
            *next |= (level >> 8) as u8;
        }
    }
    packed
}

pub fn unpack_waveform(packed: &[u8]) -> Vec<u8> {
    (0..(packed.len() * 8 / 5).min(WAVE_BARS))
        .map(|index| {
            let byte = index * 5 / 8;
            let next = packed.get(byte + 1).copied().unwrap_or(0);
            let pair = u16::from(packed[byte]) | u16::from(next) << 8;
            (pair >> (index * 5 % 8)) as u8 & WAVE_MAX
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waveform_survives_packing() {
        let levels: Vec<u8> = (0..WAVE_BARS).map(|i| (i * 7 % 32) as u8).collect();
        let packed = pack_waveform(&levels);
        assert_eq!(packed.len(), 63);
        assert_eq!(unpack_waveform(&packed), levels);
        assert_eq!(unpack_waveform(&pack_waveform(&[255])), [31]);
        assert!(unpack_waveform(&[]).is_empty());
    }
}
