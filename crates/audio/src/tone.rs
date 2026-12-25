//! Гудки и звонок: рисуются формулой, поэтому файлов со звуками в приложении нет.

use std::f32::consts::TAU;

use crate::{FRAME, SAMPLE_RATE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Длинные гудки: ждём, пока человек ответит.
    Ringback,
    /// Короткие гудки: занято или отклонили.
    Busy,
    /// Нам звонят.
    Incoming,
}

/// Края нот сглажены, иначе они щёлкали бы.
const EDGE: f32 = 0.008;

fn note(at: f32, length: f32, pitch: f32, fades: bool) -> f32 {
    if !(0.0..length).contains(&at) {
        return 0.0;
    }
    let edge = (at / EDGE).min((length - at) / EDGE).min(1.0);
    let body = if fades { (-at * 5.0).exp() } else { 1.0 };
    (at * pitch * TAU).sin() * edge * body
}

impl Tone {
    /// Громкость в момент `at`, секунды от начала.
    fn sample(self, at: f32) -> f32 {
        match self {
            Self::Ringback => 0.12 * note(at % 5.0, 1.0, 425.0, false),
            Self::Busy if at < 2.1 => 0.12 * note(at % 0.7, 0.35, 425.0, false),
            Self::Busy => 0.0,
            Self::Incoming => {
                const TUNE: [(f32, f32); 6] = [
                    (0.0, 659.3),
                    (0.18, 784.0),
                    (0.36, 1046.5),
                    (0.80, 659.3),
                    (0.98, 784.0),
                    (1.16, 1174.7),
                ];
                let at = at % 3.0;
                let tune = TUNE.iter().map(|(start, pitch)| {
                    note(at - start, 0.6, *pitch, true)
                        + 0.3 * note(at - start, 0.6, pitch * 2.0, true)
                });
                0.22 * tune.sum::<f32>()
            }
        }
    }

    /// Добавляет очередные 10 мс к уже сведённому звуку.
    pub(crate) fn mix(self, frame: u64, volume: f32, stereo: &mut [f32; FRAME * 2]) {
        let start = frame * FRAME as u64;
        for (index, pair) in stereo.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let at = (start + index as u64) as f64 / f64::from(SAMPLE_RATE);
            let sample = self.sample(at as f32) * volume;
            pair.iter_mut().for_each(|side| *side = (*side + sample).clamp(-1.0, 1.0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loudness(tone: Tone, second: f32) -> f32 {
        let mut stereo = [0.0; FRAME * 2];
        tone.mix((second * 100.0) as u64, 1.0, &mut stereo);
        crate::peak(&stereo)
    }

    #[test]
    fn tones_sound_and_pause() {
        assert!(loudness(Tone::Ringback, 0.5) > 0.1 && loudness(Tone::Ringback, 5.5) > 0.1);
        assert_eq!(loudness(Tone::Ringback, 2.0), 0.0);
        assert!(loudness(Tone::Busy, 0.1) > 0.1);
        assert_eq!(loudness(Tone::Busy, 0.5), 0.0);
        assert_eq!(loudness(Tone::Busy, 3.0), 0.0, "короткие гудки кончаются сами");
        assert!(loudness(Tone::Incoming, 0.05) > 0.05);
        assert_eq!(loudness(Tone::Incoming, 2.5), 0.0);
        let loudest = (0..300).map(|i| loudness(Tone::Incoming, i as f32 / 100.0));
        assert!(loudest.fold(0.0, f32::max) < 0.6, "ноты не перегружают звук");
    }
}
