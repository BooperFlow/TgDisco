//! Голосовые сообщения: Opus в контейнере Ogg — именно такие Telegram показывает волной.

use anyhow::{Result, bail};
use ogg::writing::{PacketWriteEndInfo, PacketWriter};
use tgd_shared::{WAVE_BARS, WAVE_MAX};
use unsafe_libopus::{
    OPUS_APPLICATION_VOIP, OPUS_GET_LOOKAHEAD_REQUEST, OPUS_OK, OPUS_SET_BITRATE_REQUEST,
    OpusEncoder, opus_encode, opus_encoder_create, opus_encoder_ctl, opus_encoder_destroy,
};

use crate::SAMPLE_RATE;

const BITRATE: i32 = 32_000;
/// 20 мс — обычная длина пакета Opus.
const PACKET: usize = SAMPLE_RATE as usize / 50;
/// Больше этого пакет Opus не бывает.
const MAX_PACKET: usize = 1275;

#[derive(Debug, Clone, PartialEq)]
pub struct VoiceNote {
    pub ogg: Vec<u8>,
    pub seconds: u32,
    /// Громкость по столбикам, 0–31.
    pub waveform: Vec<u8>,
}

/// Владеет сырым кодировщиком libopus.
struct Encoder(*mut OpusEncoder);

impl Encoder {
    fn new() -> Result<Self> {
        let mut error = OPUS_OK;
        // SAFETY: частота и число каналов допустимы, `error` живёт дольше вызова.
        let raw = unsafe {
            opus_encoder_create(SAMPLE_RATE as i32, 1, OPUS_APPLICATION_VOIP, &mut error)
        };
        if error != OPUS_OK || raw.is_null() {
            bail!("кодировщик Opus не создан: {error}");
        }
        let encoder = Self(raw);
        // SAFETY: указатель только что получен, запрос принимает одно число.
        let answer = unsafe { opus_encoder_ctl!(encoder.0, OPUS_SET_BITRATE_REQUEST, BITRATE) };
        if answer != OPUS_OK {
            bail!("кодировщик Opus не принял скорость: {answer}");
        }
        Ok(encoder)
    }

    /// Сколько отсчётов в начале добавляет сам кодировщик.
    fn delay(&self) -> u16 {
        let mut delay = 0i32;
        // SAFETY: запрос пишет одно число по переданному адресу.
        let answer = unsafe { opus_encoder_ctl!(self.0, OPUS_GET_LOOKAHEAD_REQUEST, &mut delay) };
        if answer == OPUS_OK { delay.try_into().unwrap_or(0) } else { 0 }
    }

    fn encode(&mut self, packet: &[i16; PACKET]) -> Result<Vec<u8>> {
        let mut data = vec![0; MAX_PACKET];
        // SAFETY: длины совпадают с буферами: `PACKET` отсчётов на входе, `MAX_PACKET` на выходе.
        let size = unsafe {
            opus_encode(
                self.0,
                packet.as_ptr(),
                PACKET as i32,
                data.as_mut_ptr(),
                MAX_PACKET as i32,
            )
        };
        let Ok(size) = usize::try_from(size) else { bail!("Opus: ошибка {size}") };
        data.truncate(size);
        Ok(data)
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: указатель наш и больше нигде не используется.
        unsafe { opus_encoder_destroy(self.0) }
    }
}

/// `samples` — моно, 48 кГц.
pub fn encode(samples: &[i16]) -> Result<VoiceNote> {
    if samples.is_empty() {
        bail!("Запись пустая");
    }
    const STREAM: u32 = 1;
    let mut encoder = Encoder::new()?;
    let delay = encoder.delay();
    let mut writer = PacketWriter::new(Vec::new());
    writer.write_packet(head(delay), STREAM, PacketWriteEndInfo::EndPage, 0)?;
    writer.write_packet(tags(), STREAM, PacketWriteEndInfo::EndPage, 0)?;

    // Хвост длиной в задержку кодировщика, иначе последние миллисекунды не прозвучат.
    let total = samples.len() + usize::from(delay);
    let packets = total.div_ceil(PACKET);
    for index in 0..packets {
        let start = (index * PACKET).min(samples.len());
        let chunk = &samples[start..samples.len().min(start + PACKET)];
        let mut packet = [0; PACKET];
        packet[..chunk.len()].copy_from_slice(chunk);
        let last = index + 1 == packets;
        let end = if last {
            PacketWriteEndInfo::EndStream
        } else if index % 50 == 49 {
            // Страница в секунду: по ним плеер перематывает.
            PacketWriteEndInfo::EndPage
        } else {
            PacketWriteEndInfo::NormalPacket
        };
        // В последней странице стоит точная длина, и плеер отрежет добавленную тишину.
        let position = if last { total } else { (index + 1) * PACKET };
        writer.write_packet(encoder.encode(&packet)?, STREAM, end, position as u64)?;
    }
    Ok(VoiceNote {
        ogg: writer.into_inner(),
        seconds: (samples.len() as u32).div_ceil(SAMPLE_RATE),
        waveform: waveform(samples),
    })
}

/// Заголовок потока по RFC 7845.
fn head(delay: u16) -> Vec<u8> {
    let mut head = b"OpusHead".to_vec();
    head.extend([1, 1]);
    head.extend(delay.to_le_bytes());
    head.extend(SAMPLE_RATE.to_le_bytes());
    head.extend([0, 0, 0]);
    head
}

fn tags() -> Vec<u8> {
    const VENDOR: &[u8] = b"TgDisco";
    let mut tags = b"OpusTags".to_vec();
    tags.extend((VENDOR.len() as u32).to_le_bytes());
    tags.extend(VENDOR);
    tags.extend(0u32.to_le_bytes());
    tags
}

/// Самый громкий столбик всегда в полный рост: тихая запись тоже должна быть видна.
fn waveform(samples: &[i16]) -> Vec<u8> {
    let bars = WAVE_BARS.min(samples.len());
    let peaks: Vec<u32> = (0..bars)
        .map(|bar| {
            let part = &samples[bar * samples.len() / bars..(bar + 1) * samples.len() / bars];
            part.iter().map(|s| u32::from(s.unsigned_abs())).max().unwrap_or(0)
        })
        .collect();
    // Ниже этого — тишина, и растягивать её в крик незачем.
    let loudest = peaks.iter().copied().max().unwrap_or(0).max(600);
    peaks.iter().map(|peak| (peak * u32::from(WAVE_MAX) / loudest) as u8).collect()
}

#[cfg(test)]
mod tests {
    use ogg::PacketReader;
    use unsafe_libopus::{opus_decode, opus_decoder_create, opus_decoder_destroy};

    use super::*;

    fn tone(seconds: f32) -> Vec<i16> {
        let count = (seconds * SAMPLE_RATE as f32) as usize;
        let step = std::f32::consts::TAU * 440.0 / SAMPLE_RATE as f32;
        (0..count).map(|i| ((i as f32 * step).sin() * 12_000.0) as i16).collect()
    }

    #[test]
    fn note_can_be_played_back() {
        let source = tone(1.3);
        let note = encode(&source).unwrap();
        assert_eq!(note.seconds, 2);
        assert_eq!(note.waveform, vec![WAVE_MAX; WAVE_BARS]);

        let mut reader = PacketReader::new(std::io::Cursor::new(note.ogg));
        let head = reader.read_packet().unwrap().unwrap();
        assert!(head.data.starts_with(b"OpusHead") && head.first_in_stream());
        let delay = u16::from_le_bytes([head.data[10], head.data[11]]) as usize;
        assert!(reader.read_packet().unwrap().unwrap().data.starts_with(b"OpusTags"));

        let mut error = 0;
        let decoder = unsafe { opus_decoder_create(SAMPLE_RATE as i32, 1, &mut error) };
        assert_eq!(error, OPUS_OK);
        let (mut sound, mut length) = (Vec::new(), 0);
        while let Some(packet) = reader.read_packet().unwrap() {
            let mut pcm = [0i16; PACKET];
            let count = unsafe {
                opus_decode(
                    decoder,
                    packet.data.as_ptr(),
                    packet.data.len() as i32,
                    pcm.as_mut_ptr(),
                    PACKET as i32,
                    0,
                )
            };
            assert_eq!(count as usize, PACKET);
            sound.extend(pcm);
            if packet.last_in_stream() {
                length = packet.absgp_page() as usize - delay;
            }
        }
        unsafe { opus_decoder_destroy(decoder) };
        assert_eq!(length, source.len(), "плеер покажет точную длину");

        // Звук тот же: частота по переходам через ноль и громкость совпадают.
        let middle = &sound[delay + 10_000..delay + 50_000];
        let crossings = middle.windows(2).filter(|w| (w[0] < 0) != (w[1] < 0)).count();
        let hz = crossings as f32 / 2.0 / (middle.len() as f32 / SAMPLE_RATE as f32);
        assert!((hz - 440.0).abs() < 5.0, "{hz} Гц");
        let loud = middle.iter().map(|s| s.unsigned_abs()).max().unwrap();
        assert!((9_000..15_000).contains(&loud), "{loud}");
    }

    #[test]
    fn silence_stays_flat_and_short_notes_work() {
        assert_eq!(waveform(&[3; 48_000]), vec![0; WAVE_BARS]);
        assert_eq!(encode(&[100; 10]).unwrap().waveform.len(), 10);
        assert!(encode(&[]).is_err());
    }
}
