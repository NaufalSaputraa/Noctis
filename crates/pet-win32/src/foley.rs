use std::f32::consts::TAU;

use windows::core::PCWSTR;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT, SND_PURGE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoleySound {
    Purr,
    LandSoft,
    ShockBlip,
}

/// Lightweight micro-foley player backed by pre-synthesized in-memory PCM WAV buffers
/// and Win32 `PlaySoundW(SND_MEMORY | SND_ASYNC)` (zero extra audio crate bloat).
pub struct MicroFoleyPlayer {
    muted: bool,
    volume: f32,
    purr_wav: Vec<u8>,
    land_wav: Vec<u8>,
    shock_wav: Vec<u8>,
}

impl MicroFoleyPlayer {
    pub fn new(muted: bool, volume: f32) -> Self {
        let clamped = volume.clamp(0.0, 1.0);
        Self {
            muted,
            volume: clamped,
            purr_wav: synthesize_wav(110.0, 95.0, 0.22, 0.45 * clamped, true),
            land_wav: synthesize_wav(140.0, 62.0, 0.09, 0.40 * clamped, false),
            shock_wav: synthesize_wav(520.0, 780.0, 0.11, 0.30 * clamped, false),
        }
    }

    pub fn is_muted(&self) -> bool {
        self.muted
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        if muted {
            self.stop_all();
        }
    }

    pub fn play(&self, sound: FoleySound) {
        if self.muted || self.volume <= 0.001 {
            return;
        }
        let wav = match sound {
            FoleySound::Purr => &self.purr_wav,
            FoleySound::LandSoft => &self.land_wav,
            FoleySound::ShockBlip => &self.shock_wav,
        };
        if wav.is_empty() {
            return;
        }
        unsafe {
            let _ = PlaySoundW(
                PCWSTR(wav.as_ptr().cast::<u16>()),
                HMODULE::default(),
                SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
            );
        }
    }

    pub fn stop_all(&self) {
        unsafe {
            let _ = PlaySoundW(PCWSTR::null(), HMODULE::default(), SND_PURGE);
        }
    }
}

fn synthesize_wav(
    freq_start: f32,
    freq_end: f32,
    duration_sec: f32,
    gain: f32,
    tremolo: bool,
) -> Vec<u8> {
    const SAMPLE_RATE: u32 = 22_050;
    let num_samples = (SAMPLE_RATE as f32 * duration_sec).max(1.0) as usize;
    let data_bytes = (num_samples * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);

    // RIFF WAVE PCM 16-bit mono header.
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());

    let mut phase = 0.0_f32;
    for i in 0..num_samples {
        let t = i as f32 / num_samples as f32;
        let freq = freq_start + (freq_end - freq_start) * t;
        phase += TAU * freq / SAMPLE_RATE as f32;
        // Soft attack/release envelope to avoid clicks.
        let env = (t * 8.0).min(1.0) * (1.0 - t).powf(1.4);
        let mod_amp = if tremolo {
            0.55 + 0.45 * (t * duration_sec * TAU * 22.0).sin()
        } else {
            1.0
        };
        let sample = (phase.sin() * env * mod_amp * gain).clamp(-1.0, 1.0);
        let pcm = (sample * i16::MAX as f32) as i16;
        out.extend_from_slice(&pcm.to_le_bytes());
    }

    out
}
