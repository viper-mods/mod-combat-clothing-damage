//! Procedural 22,050 Hz 16-bit mono fabric rip/tear WAV synthesizer and
//! zero-import dynamic `winmm.dll::PlaySoundA` (`SND_MEMORY | SND_ASYNC`) player.
//!
//! Zero external audio files and zero PE imports (`imports=0` strictly preserved).

use alloc::vec::Vec;

pub const SAMPLE_RATE: u32 = 22_050;
const CHANNELS: u16 = 1;
const BITS_PER_SAMPLE: u16 = 16;

/// Procedural cloth-rip cue type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RipCue {
    /// Short fabric fray / snag (~180 ms) when clothing is damaged (stage 1).
    Fray,
    /// Full unmistakable fabric rip (~320 ms) when clothing is torn off.
    TearOff,
}

/// Generates a complete in-memory RIFF/WAVE 22,050 Hz 16-bit mono PCM buffer
/// simulating crisp fabric tearing (band-shaped white noise + thread-snap
/// impulse modulation + realistic rip envelope).
pub fn synthesize_rip_wav(cue: RipCue) -> Vec<u8> {
    let duration_ms: u32 = match cue {
        RipCue::Fray => 180,
        RipCue::TearOff => 320,
    };
    let num_samples = ((SAMPLE_RATE as u64 * duration_ms as u64) / 1000) as usize;
    let data_bytes = (num_samples * 2) as u32;
    let riff_size = 36 + data_bytes;

    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    // RIFF header
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    // fmt chunk
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    wav.extend_from_slice(&CHANNELS.to_le_bytes());
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    let byte_rate = SAMPLE_RATE * (CHANNELS as u32) * (BITS_PER_SAMPLE as u32 / 8);
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    let block_align = CHANNELS * (BITS_PER_SAMPLE / 8);
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&BITS_PER_SAMPLE.to_le_bytes());
    // data chunk
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());

    // Deterministic xorshift32 PRNG for crisp noise without floating-point sin/cos deps.
    let mut rng: u32 = match cue {
        RipCue::Fray => 0x5A17_F4A1,
        RipCue::TearOff => 0x7E4A_0FF5,
    };
    let mut prev_x: f32 = 0.0;
    let mut prev_hp: f32 = 0.0;
    let mut lp_state: f32 = 0.0;

    for i in 0..num_samples {
        let t = i as f32 / num_samples as f32;

        // White noise in [-1.0, 1.0].
        rng ^= rng << 13;
        rng ^= rng >> 17;
        rng ^= rng << 5;
        let noise = ((rng as i32) as f32) * (1.0 / 2_147_483_648.0);

        // Simple 1-pole high-pass (removes muddy bass, keeps crisp fabric sizzle)
        // followed by gentle low-pass (tames harsh aliasing).
        let hp = 0.82 * (prev_hp + noise - prev_x);
        prev_x = noise;
        prev_hp = hp;
        lp_state += 0.55 * (hp - lp_state);
        let shaped = lp_state;

        // Thread-snap micro-transients: periodic sharp bursts simulating warp/weft threads snapping.
        let snap_period: usize = match cue {
            RipCue::Fray => 260, // ~85 Hz thread snaps
            RipCue::TearOff => {
                // Accelerating tear cadence as the fabric gives way.
                if t < 0.45 {
                    310
                } else if t < 0.80 {
                    210
                } else {
                    150
                }
            }
        };
        let phase = i % snap_period;
        let snap_boost = if phase < 28 {
            1.85 - (phase as f32 / 28.0) * 0.85
        } else {
            0.72
        };

        // Overall amplitude envelope.
        let env = match cue {
            RipCue::Fray => {
                if t < 0.08 {
                    t / 0.08
                } else {
                    let u = (t - 0.08) / 0.92;
                    (1.0 - u) * (1.0 - u * 0.5)
                }
            }
            RipCue::TearOff => {
                // Initial snag -> escalating rip -> crisp final snap tail.
                if t < 0.05 {
                    t / 0.05
                } else if t < 0.72 {
                    0.70 + 0.30 * ((t - 0.05) / 0.67)
                } else if t < 0.86 {
                    // Final rip accent
                    1.0
                } else {
                    let u = (t - 0.86) / 0.14;
                    (1.0 - u).max(0.0)
                }
            }
        };

        let gain = match cue {
            RipCue::Fray => 0.72,
            RipCue::TearOff => 0.92,
        };
        let sample_f = (shaped * snap_boost * env * gain).clamp(-0.98, 0.98);
        let sample_i16 = (sample_f * 32_767.0) as i16;
        wav.extend_from_slice(&sample_i16.to_le_bytes());
    }

    wav
}

/// Plays the procedural fabric rip/tear sound asynchronously via `winmm.dll::PlaySoundA`
/// (`SND_MEMORY | SND_ASYNC | SND_NODEFAULT`) with zero static PE imports.
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
pub fn play_rip(cue: RipCue) -> bool {
    use core::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

    const SND_ASYNC: u32 = 0x0001;
    const SND_NODEFAULT: u32 = 0x0002;
    const SND_MEMORY: u32 = 0x0004;

    type PlaySoundAFn = unsafe extern "system" fn(*const u8, usize, u32) -> i32;
    type LoadLibraryWFn = unsafe extern "system" fn(*const u16) -> *const u8;

    static FN_STATE: AtomicU8 = AtomicU8::new(0); // 0=uninit, 1=init, 2=ready, 3=unavail
    static FN_PTR: AtomicUsize = AtomicUsize::new(0);
    static FRAY_WAV: AtomicUsize = AtomicUsize::new(0);
    static TEAR_WAV: AtomicUsize = AtomicUsize::new(0);

    fn resolve_play_sound() -> Option<PlaySoundAFn> {
        loop {
            match FN_STATE.load(Ordering::Acquire) {
                2 => {
                    let addr = FN_PTR.load(Ordering::Relaxed);
                    // SAFETY: initialized to valid `winmm.dll!PlaySoundA` pointer before state 2.
                    return Some(unsafe { core::mem::transmute(addr) });
                }
                3 => return None,
                0 => {
                    if FN_STATE
                        .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
                        .is_ok()
                    {
                        let resolved = unsafe {
                            let base = viper_rt::win32::find_module("winmm.dll").or_else(|| {
                                let load_ptr = viper_rt::win32::resolve_proc(
                                    "kernelbase.dll",
                                    "LoadLibraryW",
                                )
                                .or_else(|| {
                                    viper_rt::win32::resolve_proc("kernel32.dll", "LoadLibraryW")
                                })?;
                                let load_lib: LoadLibraryWFn = core::mem::transmute(load_ptr);
                                const WINMM_W: [u16; 10] = [
                                    b'w' as u16, b'i' as u16, b'n' as u16, b'm' as u16,
                                    b'm' as u16, b'.' as u16, b'd' as u16, b'l' as u16,
                                    b'l' as u16, 0,
                                ];
                                let h = load_lib(WINMM_W.as_ptr());
                                (!h.is_null()).then_some(h)
                            });
                            base.and_then(|b| viper_rt::win32::find_export(b, "PlaySoundA"))
                        };
                        match resolved {
                            Some(p) => {
                                FN_PTR.store(p as usize, Ordering::Relaxed);
                                FN_STATE.store(2, Ordering::Release);
                                return Some(unsafe { core::mem::transmute(p) });
                            }
                            None => {
                                FN_STATE.store(3, Ordering::Release);
                                return None;
                            }
                        }
                    }
                }
                _ => core::hint::spin_loop(),
            }
        }
    }

    fn cached_wav_ptr(slot: &AtomicUsize, cue: RipCue) -> *const u8 {
        let p = slot.load(Ordering::Acquire);
        if p != 0 {
            return p as *const u8;
        }
        // Leak once for the lifetime of the DLL so `SND_ASYNC` playback never reads freed memory.
        let leaked: &'static [u8] = alloc::boxed::Box::leak(synthesize_rip_wav(cue).into_boxed_slice());
        let ptr = leaked.as_ptr() as usize;
        match slot.compare_exchange(0, ptr, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => leaked.as_ptr(),
            Err(existing) => existing as *const u8,
        }
    }

    let Some(play_sound) = resolve_play_sound() else {
        return false;
    };
    let wav_ptr = match cue {
        RipCue::Fray => cached_wav_ptr(&FRAY_WAV, RipCue::Fray),
        RipCue::TearOff => cached_wav_ptr(&TEAR_WAV, RipCue::TearOff),
    };
    // SAFETY: `wav_ptr` points to a valid `'static` RIFF/WAVE PCM buffer in memory.
    unsafe { play_sound(wav_ptr, 0, SND_MEMORY | SND_ASYNC | SND_NODEFAULT) != 0 }
}

#[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
pub fn play_rip(_cue: RipCue) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_rip_wavs_have_valid_headers_and_audible_signal() {
        for (cue, expected_min_bytes) in [(RipCue::Fray, 7_000usize), (RipCue::TearOff, 13_000usize)] {
            let wav = synthesize_rip_wav(cue);
            assert!(wav.len() > expected_min_bytes);
            assert_eq!(&wav[0..4], b"RIFF");
            assert_eq!(&wav[8..12], b"WAVE");
            assert_eq!(&wav[12..16], b"fmt ");
            assert_eq!(u16::from_le_bytes([wav[20], wav[21]]), 1); // PCM
            assert_eq!(u16::from_le_bytes([wav[22], wav[23]]), 1); // mono
            assert_eq!(u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]), 22_050);
            assert_eq!(u16::from_le_bytes([wav[34], wav[35]]), 16); // 16-bit
            assert_eq!(&wav[36..40], b"data");
            let data_len = u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]) as usize;
            assert_eq!(wav.len(), 44 + data_len);

            // Verify peak amplitude is clearly audible (not silent).
            let mut peak: i32 = 0;
            for chunk in wav[44..].chunks_exact(2) {
                let s = i16::from_le_bytes([chunk[0], chunk[1]]) as i32;
                peak = peak.max(s.abs());
            }
            assert!(peak > 4_000, "expected audible peak for {cue:?}, got {peak}");
        }
    }
}
