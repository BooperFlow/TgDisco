//! Цепочка обработки микрофона.
//!
//! Порядок: усиление → WebRTC APM (эхо, шум, автогромкость) → срез низа → RNNoise →
//! эквалайзер → гейт → компрессор → лимитер. Гейт стоит после шумодава, чтобы его порог
//! сравнивался с уже очищенным сигналом, а срез низа — до RNNoise: тот плохо узнаёт
//! сетевой гул.

use nnnoiseless::DenoiseState;
use sonora::config::{
    AdaptiveDigital, EchoCanceller, GainController2, HighPassFilter, NoiseSuppression as ApmNoise,
    NoiseSuppressionLevel,
};
use sonora::{AudioProcessing, Config, StreamConfig};
use tgd_shared::{MicLevel, NoiseSuppression, VoiceProcessing};

use crate::{FRAME, SAMPLE_RATE, db_to_gain, peak};

pub struct VoiceChain {
    settings: VoiceProcessing,
    apm: AudioProcessing,
    rnnoise: Box<DenoiseState<'static>>,
    high_pass: Biquad,
    eq: [Biquad; 3],
    gate: Gate,
    compressor: Compressor,
    limiter: Limiter,
}

impl VoiceChain {
    pub fn new(settings: VoiceProcessing) -> Self {
        let mono = StreamConfig::new(SAMPLE_RATE, 1);
        let mut chain = Self {
            apm: AudioProcessing::builder().capture_config(mono).render_config(mono).build(),
            rnnoise: DenoiseState::new(),
            high_pass: Biquad::identity(),
            eq: [Biquad::identity(); 3],
            gate: Gate::new(),
            compressor: Compressor::default(),
            limiter: Limiter::default(),
            settings: settings.clone(),
        };
        chain.configure(settings);
        chain
    }

    pub fn configure(&mut self, settings: VoiceProcessing) {
        let noise = match settings.noise {
            NoiseSuppression::Off => None,
            // Ровное шипение RNNoise почти не трогает, его снимает WebRTC.
            NoiseSuppression::Neural => Some(NoiseSuppressionLevel::Low),
            NoiseSuppression::Standard | NoiseSuppression::Maximum => {
                Some(NoiseSuppressionLevel::High)
            }
        };
        self.apm.apply_config(Config {
            pipeline: sonora::config::Pipeline {
                maximum_internal_processing_rate: sonora::config::MaxProcessingRate::Rate48kHz,
                ..Default::default()
            },
            high_pass_filter: settings.echo_cancellation.then(HighPassFilter::default),
            echo_canceller: settings.echo_cancellation.then(EchoCanceller::default),
            noise_suppression: noise.map(|level| ApmNoise { level, ..Default::default() }),
            gain_controller2: settings.auto_gain.then(|| GainController2 {
                adaptive_digital: Some(AdaptiveDigital {
                    max_gain_db: 30.0,
                    initial_gain_db: 6.0,
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        });
        self.high_pass = if settings.high_pass_hz > 0.0 {
            Biquad::high_pass(settings.high_pass_hz)
        } else {
            Biquad::identity()
        };
        self.eq = [
            Biquad::low_shelf(180.0, settings.bass_db),
            Biquad::peaking(3_200.0, 0.9, settings.presence_db),
            Biquad::high_shelf(8_000.0, settings.treble_db),
        ];
        self.settings = settings;
    }

    /// Кадр, который сейчас уходит в колонки, — опорный сигнал эхоподавителя.
    pub fn feed_playback(&mut self, frame: &[f32; FRAME]) {
        if self.settings.echo_cancellation {
            let mut sink = [0.0; FRAME];
            // Ошибка возможна только при неверной длине кадра, а она задана типом.
            let _ = self.apm.process_render_f32(&[frame], &mut [&mut sink]);
        }
    }

    /// Обрабатывает кадр на месте.
    pub fn process(&mut self, frame: &mut [f32; FRAME]) -> MicLevel {
        let gain = db_to_gain(self.settings.input_gain_db);
        frame.iter_mut().for_each(|s| *s *= gain);
        let input = peak(frame).min(1.0);

        let source = *frame;
        let _ = self.apm.process_capture_f32(&[&source], &mut [frame]);

        self.high_pass.process(frame);
        if matches!(self.settings.noise, NoiseSuppression::Neural | NoiseSuppression::Maximum) {
            // RNNoise ждёт амплитуду 16-битного звука.
            let scaled = frame.map(|s| s * 32768.0);
            self.rnnoise.process_frame(frame, &scaled);
            frame.iter_mut().for_each(|s| *s /= 32768.0);
        }

        for band in &mut self.eq {
            band.process(frame);
        }
        let open = !self.settings.gate
            || self.gate.process(
                frame,
                (!self.settings.gate_auto).then_some(self.settings.gate_threshold_db),
            );
        if self.settings.compressor {
            self.compressor.process(frame);
        }
        self.limiter.process(frame);
        MicLevel { input, output: peak(frame), open }
    }
}

#[derive(Clone, Copy)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}

impl Biquad {
    fn identity() -> Self {
        Self { b: [1.0, 0.0, 0.0], a: [0.0; 2], z: [0.0; 2] }
    }

    fn from_coefficients(b: [f32; 3], a: [f32; 3]) -> Self {
        Self { b: b.map(|x| x / a[0]), a: [a[1] / a[0], a[2] / a[0]], z: [0.0; 2] }
    }

    fn angle(hz: f32) -> (f32, f32) {
        (std::f32::consts::TAU * hz / SAMPLE_RATE as f32).sin_cos()
    }

    fn high_pass(hz: f32) -> Self {
        let (sin, cos) = Self::angle(hz);
        let alpha = sin * std::f32::consts::FRAC_1_SQRT_2;
        let b = (1.0 + cos) / 2.0;
        Self::from_coefficients([b, -2.0 * b, b], [1.0 + alpha, -2.0 * cos, 1.0 - alpha])
    }

    fn peaking(hz: f32, q: f32, db: f32) -> Self {
        let (sin, cos) = Self::angle(hz);
        let a = 10f32.powf(db / 40.0);
        let alpha = sin / (2.0 * q);
        Self::from_coefficients(
            [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a],
            [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a],
        )
    }

    fn low_shelf(hz: f32, db: f32) -> Self {
        Self::shelf(hz, db, 1.0)
    }

    fn high_shelf(hz: f32, db: f32) -> Self {
        Self::shelf(hz, db, -1.0)
    }

    /// `side` = 1 для нижней полки и −1 для верхней (формулы RBJ отличаются знаком cos).
    fn shelf(hz: f32, db: f32, side: f32) -> Self {
        let (sin, cos) = Self::angle(hz);
        let cos = cos * side;
        let a = 10f32.powf(db / 40.0);
        let k = 2.0 * a.sqrt() * sin * std::f32::consts::FRAC_1_SQRT_2;
        Self::from_coefficients(
            [
                a * ((a + 1.0) - (a - 1.0) * cos + k),
                2.0 * a * ((a - 1.0) - (a + 1.0) * cos) * side,
                a * ((a + 1.0) - (a - 1.0) * cos - k),
            ],
            [
                (a + 1.0) + (a - 1.0) * cos + k,
                -2.0 * ((a - 1.0) + (a + 1.0) * cos) * side,
                (a + 1.0) + (a - 1.0) * cos - k,
            ],
        )
    }

    fn process(&mut self, frame: &mut [f32]) {
        for s in frame {
            let x = *s;
            let y = self.b[0] * x + self.z[0];
            self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
            self.z[1] = self.b[2] * x - self.a[1] * y;
            *s = y;
        }
    }
}

/// Плавный гейт с гистерезисом; в авторежиме следит за уровнем фона.
struct Gate {
    floor_db: f32,
    gain: f32,
    hold: u32,
}

impl Gate {
    /// Кадров по 10 мс, на которые гейт задерживается открытым, чтобы не съедать окончания.
    const HOLD: u32 = 25;

    fn new() -> Self {
        Self { floor_db: -60.0, gain: 0.0, hold: 0 }
    }

    fn process(&mut self, frame: &mut [f32], threshold_db: Option<f32>) -> bool {
        let rms = (frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32).sqrt();
        let level_db = 20.0 * rms.max(1e-6).log10();
        // Фон быстро опускается к тишине и медленно ползёт вверх, не принимая речь за шум.
        let rate = if level_db < self.floor_db { 0.2 } else { 0.002 };
        self.floor_db += (level_db - self.floor_db) * rate;

        let open_at = threshold_db.unwrap_or_else(|| (self.floor_db + 12.0).clamp(-60.0, -30.0));
        let is_open = self.hold > 0;
        let limit = if is_open { open_at - 6.0 } else { open_at };
        if level_db > limit {
            self.hold = Self::HOLD;
        } else {
            self.hold = self.hold.saturating_sub(1);
        }

        let open = self.hold > 0;
        // Открытие ~2 мс, закрытие ~60 мс.
        let (target, coefficient) = if open { (1.0, 0.01) } else { (0.0, 0.00035) };
        for s in frame {
            self.gain += (target - self.gain) * coefficient;
            *s *= self.gain;
        }
        open
    }
}

/// Мягкий голосовой компрессор: порог −20 дБ, 3:1, подъём +5 дБ.
#[derive(Default)]
struct Compressor {
    envelope: f32,
}

impl Compressor {
    fn process(&mut self, frame: &mut [f32]) {
        const THRESHOLD_DB: f32 = -20.0;
        const RATIO: f32 = 3.0;
        const MAKEUP_DB: f32 = 5.0;
        for s in frame {
            let level = s.abs();
            let coefficient = if level > self.envelope { 0.005 } else { 0.00015 };
            self.envelope += (level - self.envelope) * coefficient;
            let over = 20.0 * self.envelope.max(1e-6).log10() - THRESHOLD_DB;
            let reduction = over.max(0.0) * (1.0 - 1.0 / RATIO);
            *s *= db_to_gain(MAKEUP_DB - reduction);
        }
    }
}

/// Не даёт сигналу упереться в 0 дБ, что бы ни накрутили выше.
struct Limiter {
    gain: f32,
}

impl Default for Limiter {
    fn default() -> Self {
        Self { gain: 1.0 }
    }
}

impl Limiter {
    fn process(&mut self, frame: &mut [f32]) {
        const CEILING: f32 = 0.95;
        for s in frame {
            let needed = if s.abs() * self.gain > CEILING { CEILING / s.abs() } else { 1.0 };
            self.gain =
                if needed < self.gain { needed } else { self.gain + (1.0 - self.gain) * 0.0004 };
            *s = (*s * self.gain).clamp(-CEILING, CEILING);
        }
    }
}

#[cfg(test)]
mod tests {
    use tgd_shared::Preset;

    use super::*;

    /// Белый шум −1..1 (xorshift).
    fn white(seed: &mut u64) -> f32 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 40) as f32 / (1 << 23) as f32 - 1.0
    }

    fn rms(s: &[f32]) -> f32 {
        (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt()
    }

    /// Прогоняет сигнал и возвращает громкость последней секунды.
    fn run(settings: VoiceProcessing, seconds: usize, mut next: impl FnMut(usize) -> f32) -> f32 {
        let mut chain = VoiceChain::new(settings);
        let mut tail = Vec::new();
        for f in 0..seconds * 100 {
            let mut frame = std::array::from_fn(|i| next(f * FRAME + i));
            chain.process(&mut frame);
            if f >= (seconds - 1) * 100 {
                tail.extend_from_slice(&frame);
            }
        }
        rms(&tail)
    }

    #[test]
    fn denoisers_remove_noise() {
        use NoiseSuppression::*;
        // Ожидаемое ослабление, дБ: шорох комнаты и тихое шипение предусилителя.
        for (mode, room_db, hiss_db) in
            [(Standard, 12.0, 12.0), (Neural, 30.0, 6.0), (Maximum, 30.0, 14.0)]
        {
            let settings =
                VoiceProcessing { noise: mode, auto_gain: false, ..Preset::Clear.processing() };
            for (name, smoothing, scale, expected) in
                [("комната", 0.1, 0.15, room_db), ("шипение", 1.0, 0.005, hiss_db)]
            {
                let make = || {
                    let (mut seed, mut low) = (88_172_645_463_325_252u64, 0.0f32);
                    move |_: usize| {
                        low += (white(&mut seed) - low) * smoothing;
                        low * scale
                    }
                };
                let mut reference = make();
                let before = rms(&(0..48_000).map(&mut reference).collect::<Vec<_>>());
                let after = run(settings.clone(), 5, make());
                let reduction = 20.0 * (before / after.max(1e-9)).log10();
                assert!(reduction > expected, "{mode:?}, {name}: {reduction:.1} дБ");
            }
        }
    }

    #[test]
    fn echo_canceller_removes_what_the_speakers_play() {
        let settings = VoiceProcessing {
            echo_cancellation: true,
            noise: NoiseSuppression::Off,
            auto_gain: false,
            high_pass_hz: 0.0,
            ..Preset::Speakers.processing()
        };
        let mut chain = VoiceChain::new(VoiceProcessing { gate: false, ..settings });
        let mut seed = 3u64;
        let mut previous = [0.0; FRAME];
        let (mut before, mut after) = (Vec::new(), Vec::new());
        for f in 0..600 {
            let played: [f32; FRAME] = std::array::from_fn(|_| white(&mut seed) * 0.3);
            chain.feed_playback(&played);
            // Микрофон слышит колонки на 10 мс позже и вдвое тише.
            let mut heard = previous.map(|s| s * 0.5);
            previous = played;
            if f >= 500 {
                before.extend_from_slice(&heard);
            }
            chain.process(&mut heard);
            if f >= 500 {
                after.extend_from_slice(&heard);
            }
        }
        assert!(rms(&after) < rms(&before) * 0.1, "{} -> {}", rms(&before), rms(&after));
    }

    #[test]
    fn music_preset_keeps_the_signal() {
        let level = run(Preset::Music.processing(), 2, |i| {
            (i as f32 * 440.0 * std::f32::consts::TAU / SAMPLE_RATE as f32).sin() * 0.5
        });
        assert!((level - 0.3535).abs() < 0.03, "{level}");
    }

    #[test]
    fn output_never_clips_even_with_extreme_settings() {
        for preset in Preset::ALL {
            let settings = VoiceProcessing {
                input_gain_db: 24.0,
                bass_db: 12.0,
                presence_db: 12.0,
                treble_db: 12.0,
                ..preset.processing()
            };
            let mut chain = VoiceChain::new(settings);
            for f in 0..200 {
                let mut frame = std::array::from_fn(|i| ((f * FRAME + i) as f32 * 0.03).sin());
                chain.process(&mut frame);
                assert!(frame.iter().all(|s| s.is_finite() && s.abs() <= 0.95), "{preset:?}");
            }
        }
    }

    #[test]
    fn gate_closes_on_silence_and_opens_on_voice() {
        let mut gate = Gate::new();
        let mut quiet = [0.0005; FRAME];
        let mut open = true;
        for _ in 0..100 {
            quiet = [0.0005; FRAME];
            open = gate.process(&mut quiet, None);
        }
        assert!(!open && peak(&quiet) < 0.0001);
        let mut loud = [0.2; FRAME];
        assert!(gate.process(&mut loud, None));
        assert!(loud[FRAME - 1] > 0.15);
    }

    #[test]
    fn eq_bands_change_the_right_frequencies() {
        let level = |filter: Biquad, hz: f32| {
            let mut f = filter;
            let mut s: Vec<f32> = (0..9600)
                .map(|i| (i as f32 * hz * std::f32::consts::TAU / SAMPLE_RATE as f32).sin())
                .collect();
            f.process(&mut s);
            20.0 * (rms(&s[4800..]) / std::f32::consts::FRAC_1_SQRT_2).log10()
        };
        assert!((level(Biquad::low_shelf(180.0, 6.0), 40.0) - 6.0).abs() < 0.5);
        assert!(level(Biquad::low_shelf(180.0, 6.0), 5_000.0).abs() < 0.3);
        assert!((level(Biquad::high_shelf(8_000.0, 6.0), 18_000.0) - 6.0).abs() < 0.5);
        assert!(level(Biquad::high_shelf(8_000.0, 6.0), 200.0).abs() < 0.3);
        assert!((level(Biquad::peaking(3_200.0, 0.9, 6.0), 3_200.0) - 6.0).abs() < 0.3);
        assert!(level(Biquad::high_pass(100.0), 20.0) < -20.0);
    }
}
