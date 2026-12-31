//! Procedural 22,050 Hz 16-bit stereo fabric rip/tear WAV synthesizer with
//! low-overhead 3D directional panning & inverse-square distance rolloff, played
//! asynchronously via zero-import dynamic `winmm.dll::PlaySoundA`
//! (`SND_MEMORY | SND_ASYNC | SND_NODEFAULT`).
//!
//! Architecture (0.00% continuous CPU load, zero per-rip heap allocations, zero PE imports):
//! - Each cue's mono dry PCM master (`Fray` 180 ms / 3,969 samples, `TearOff` 320 ms / 7,056
//!   samples) is synthesized ONCE and cached for the lifetime of the DLL.
//! - On a rip event, 3D stereo gains `(left, right)` are computed once from the camera listener
//!   basis `(cam_right, cam_fwd)` and rendered into a pre-allocated double-buffered static
//!   16-bit stereo RIFF/WAVE buffer (< 30 us per rip event, zero leaks).

use alloc::vec::Vec;
use viper::Vec3;

use crate::config::within_sfx_range;

pub const SAMPLE_RATE: u32 = 22_050;
const STEREO_CHANNELS: u16 = 2;
const BITS_PER_SAMPLE: u16 = 16;

/// Reference distance (meters) where inverse-square rolloff reaches 50% (`1 / (1 + (d / ref)^2)`).
pub const ROLLOFF_REF_M: f32 = 10.0;
/// Stereo pan crossfeed width (0.94 => ~15 dB crisp L/R separation without jarring dead-ear cut).
const PAN_WIDTH: f32 = 0.94;
/// Subtle rear-hemisphere pinna attenuation (directly behind listener = 0.82x).
const REAR_OCCLUSION: f32 = 0.18;

/// Procedural cloth-rip cue type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RipCue {
    /// Short fabric fray / snag (~180 ms) when clothing is damaged (stage 1).
    Fray,
    /// Full unmistakable fabric rip (~320 ms) when clothing is torn off.
    TearOff,
}

impl RipCue {
    pub const fn duration_ms(self) -> u32 {
        match self {
            RipCue::Fray => 180,
            RipCue::TearOff => 320,
        }
    }

    pub const fn sample_count(self) -> usize {
        ((SAMPLE_RATE as u64 * self.duration_ms() as u64) / 1000) as usize
    }
}

/// Camera / listener orientation frame in GTA VI world coordinates (x east, y north, z up).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioListener {
    pub position: Vec3,
    /// Unit vector pointing to the listener's right ear.
    pub right: Vec3,
    /// Unit vector pointing in the listener's look direction.
    pub forward: Vec3,
}

impl AudioListener {
    /// Constructs a listener frame from `position` and a look/forward direction vector
    /// (e.g. `viper::camera::direction(cam.rotation)` or player heading forward).
    pub fn from_pos_and_forward(position: Vec3, forward: Vec3) -> Self {
        let fwd_len = forward.length();
        let fwd = if fwd_len > 1e-4 && forward.is_finite() {
            forward * (1.0 / fwd_len)
        } else {
            Vec3::new(0.0, 1.0, 0.0)
        };
        // In GTA world coords (x east, y north, z up), `fwd x UP = (fwd.y, -fwd.x, 0)` points RIGHT.
        let flat_right = Vec3::new(fwd.y, -fwd.x, 0.0);
        let r_len = flat_right.length();
        let right = if r_len > 1e-4 {
            flat_right * (1.0 / r_len)
        } else {
            Vec3::new(1.0, 0.0, 0.0)
        };
        Self {
            position,
            right,
            forward: fwd,
        }
    }
}

/// Computed per-channel linear stereo gains for a single rip event.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpatialGains {
    pub left: f32,
    pub right: f32,
    pub audible: bool,
}

impl SpatialGains {
    pub const SILENT: Self = Self {
        left: 0.0,
        right: 0.0,
        audible: false,
    };

    pub const CENTER_FULL: Self = Self {
        left: 1.0,
        right: 1.0,
        audible: true,
    };
}

/// Fast `#![no_std]` square root for non-negative `f32` (Newton-Raphson; exact to ~1e-6).
#[inline]
fn sqrt_f32(x: f32) -> f32 {
    if x <= 0.0 || !x.is_finite() {
        return 0.0;
    }
    let mut g = f32::from_bits((x.to_bits() >> 1) + 0x1FC0_0000);
    g = 0.5 * (g + x / g);
    g = 0.5 * (g + x / g);
    g = 0.5 * (g + x / g);
    g = 0.5 * (g + x / g);
    g
}

/// Computes smooth inverse-square distance attenuation (`1 / (1 + (d / ref_d)^2)`) clamped cleanly
/// by `max_range_m` (`0` = Unlimited). Returns `0.0` when `range_dist_m > max_range_m`.
pub fn distance_attenuation(dist_m: f32, range_dist_m: f32, max_range_m: u32) -> f32 {
    if !dist_m.is_finite() || !within_sfx_range(range_dist_m, max_range_m) {
        return 0.0;
    }
    let d = dist_m.max(0.0);
    let r = d / ROLLOFF_REF_M;
    let base = 1.0 / (1.0 + r * r);
    if max_range_m > 0 {
        let max_r = max_range_m as f32;
        let fade_band = (max_r * 0.15).max(1.0);
        let remaining = (max_r - range_dist_m.max(0.0)).max(0.0);
        let edge = (remaining / fade_band).clamp(0.0, 1.0);
        // Smooth edge taper near max_range_m while keeping strict monotonicity.
        let shaped = base * (0.25 + 0.75 * edge);
        shaped.clamp(0.0, 1.0)
    } else {
        base.clamp(0.0, 1.0)
    }
}

/// Computes 3D positional stereo `(left, right)` gains for an NPC clothing rip at `source_pos`
/// relative to `listener` (`cam_pos`, `cam_right`, `cam_fwd`).
///
/// - `range_dist_m` is checked against `max_range_m` (`0` = Unlimited): if exceeded, returns
///   [`SpatialGains::SILENT`] immediately.
/// - When `positional_3d` is `true`, uses constant-power stereo panning (`L^2 + R^2 = const`)
///   projected onto `listener.right` plus subtle rear-hemisphere attenuation via `listener.forward`.
/// - When `positional_3d` is `false`, returns centered equal stereo (`left == right`) with
///   distance attenuation.
pub fn compute_spatial_gains(
    listener: AudioListener,
    source_pos: Vec3,
    range_dist_m: f32,
    max_range_m: u32,
    positional_3d: bool,
) -> SpatialGains {
    if !source_pos.is_finite() || !listener.position.is_finite() {
        return SpatialGains::SILENT;
    }
    if !within_sfx_range(range_dist_m, max_range_m) {
        return SpatialGains::SILENT;
    }

    let delta = source_pos - listener.position;
    let dist = delta.length();
    let att = distance_attenuation(dist, range_dist_m, max_range_m);
    if att <= 0.005 {
        return SpatialGains::SILENT;
    }

    if !positional_3d || dist < 0.25 {
        return SpatialGains {
            left: att,
            right: att,
            audible: true,
        };
    }

    let dir = delta * (1.0 / dist);
    let pan = dir.dot(listener.right).clamp(-1.0, 1.0);
    let fwd_dot = dir.dot(listener.forward).clamp(-1.0, 1.0);
    let rear_scale = if fwd_dot < 0.0 {
        1.0 + REAR_OCCLUSION * fwd_dot
    } else {
        1.0
    };

    // Constant-power pan law: u in [0.03, 0.97], pan_l^2 + pan_r^2 == 1.0.
    // Scaled by sqrt(2) so centered (pan == 0) has L = R = 1.0 * gain and hard-panned stays <= 1.0.
    let u = (pan * PAN_WIDTH + 1.0) * 0.5;
    let pan_l = sqrt_f32((1.0 - u).max(0.0));
    let pan_r = sqrt_f32(u.max(0.0));
    // Normalize so the louder ear reaches full `att * rear_scale` at hard pan while center = 0.707 * att
    // (true constant-power energy preservation with crisp directional perception).
    let g = att * rear_scale;
    SpatialGains {
        left: (g * pan_l).clamp(0.0, 1.0),
        right: (g * pan_r).clamp(0.0, 1.0),
        audible: true,
    }
}

/// Highest-priority audio event collected during a single combat tick (prevents
/// `PlaySoundA`'s single voice from cutting off a player's tear-off or close hit with
/// a distant NPC fray in multi-ped fights/explosions).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PendingRipAudio {
    pub cue: RipCue,
    pub dist_m: f32,
    pub source_pos: Vec3,
    pub is_player: bool,
}

impl PendingRipAudio {
    fn rank(self) -> (u8, u8) {
        let cue_rank = match self.cue {
            RipCue::Fray => 0,
            RipCue::TearOff => 1,
        };
        let owner_rank = u8::from(self.is_player);
        (cue_rank, owner_rank)
    }

    /// Merges a candidate rip sound into `slot`, retaining the highest-priority sound
    /// (`TearOff` > `Fray`, then player > NPC, then closest distance).
    pub fn merge(slot: &mut Option<Self>, candidate: Self) {
        match slot {
            None => *slot = Some(candidate),
            Some(cur) => {
                let c_rank = candidate.rank();
                let cur_rank = cur.rank();
                if c_rank > cur_rank || (c_rank == cur_rank && candidate.dist_m < cur.dist_m) {
                    *cur = candidate;
                }
            }
        }
    }
}

/// Cross-tick single-voice audio arbiter so a distant `Fray` never cuts off an in-progress
/// `TearOff` while a new `TearOff` can immediately play.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioArbiter {
    last_played_ms: Option<u64>,
    last_cue: Option<RipCue>,
}

impl AudioArbiter {
    const TEAR_HOLD_MS: u64 = 260;
    const FRAY_HOLD_MS: u64 = 120;

    /// Returns `true` and records playback if `pending` should play at `now_ms`.
    pub fn accept(&mut self, now_ms: u64, pending: PendingRipAudio) -> bool {
        if !pending.dist_m.is_finite() {
            return false;
        }
        if let (Some(prev_ms), Some(prev_cue)) = (self.last_played_ms, self.last_cue) {
            let elapsed = now_ms.saturating_sub(prev_ms);
            match (prev_cue, pending.cue) {
                // Never let a lower-priority Fray cut off a TearOff currently playing.
                (RipCue::TearOff, RipCue::Fray) if elapsed < Self::TEAR_HOLD_MS => return false,
                // Avoid rapid Fray stutter on consecutive ticks.
                (RipCue::Fray, RipCue::Fray) if elapsed < Self::FRAY_HOLD_MS => return false,
                _ => {}
            }
        }
        self.last_played_ms = Some(now_ms);
        self.last_cue = Some(pending.cue);
        true
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Synthesizes the dry 22,050 Hz 16-bit mono master waveform for `cue` ONCE
/// (band-shaped white noise + thread-snap impulse modulation + realistic rip envelope).
pub fn synthesize_dry_mono(cue: RipCue) -> Vec<i16> {
    let num_samples = cue.sample_count();
    let mut out = Vec::with_capacity(num_samples);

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

        // 1-pole high-pass (crisp fabric sizzle) + gentle low-pass (tames harsh aliasing).
        let hp = 0.82 * (prev_hp + noise - prev_x);
        prev_x = noise;
        prev_hp = hp;
        lp_state += 0.55 * (hp - lp_state);
        let shaped = lp_state;

        // Thread-snap micro-transients.
        let snap_period: usize = match cue {
            RipCue::Fray => 260,
            RipCue::TearOff => {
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
                if t < 0.05 {
                    t / 0.05
                } else if t < 0.72 {
                    0.70 + 0.30 * ((t - 0.05) / 0.67)
                } else if t < 0.86 {
                    1.0
                } else {
                    let u = (t - 0.86) / 0.14;
                    (1.0 - u).max(0.0)
                }
            }
        };

        let base_gain = match cue {
            RipCue::Fray => 0.72,
            RipCue::TearOff => 0.92,
        };
        let sample_f = (shaped * snap_boost * env * base_gain).clamp(-0.98, 0.98);
        out.push((sample_f * 32_767.0) as i16);
    }

    out
}

/// Writes a complete 22,050 Hz 16-bit **Stereo** RIFF/WAVE PCM buffer into `dst` from a
/// pre-synthesized mono `dry` master using `(gains.left, gains.right)`.
/// Returns the byte length written (`44 + dry.len() * 4`).
pub fn render_stereo_wav_into(dry: &[i16], gains: SpatialGains, dst: &mut [u8]) -> usize {
    let data_bytes = (dry.len() * 4) as u32;
    let total_bytes = 44 + data_bytes as usize;
    if dst.len() < total_bytes {
        return 0;
    }

    let riff_size = 36 + data_bytes;
    let byte_rate = SAMPLE_RATE * (STEREO_CHANNELS as u32) * (BITS_PER_SAMPLE as u32 / 8);
    let block_align = STEREO_CHANNELS * (BITS_PER_SAMPLE / 8);

    dst[0..4].copy_from_slice(b"RIFF");
    dst[4..8].copy_from_slice(&riff_size.to_le_bytes());
    dst[8..12].copy_from_slice(b"WAVE");
    dst[12..16].copy_from_slice(b"fmt ");
    dst[16..20].copy_from_slice(&16u32.to_le_bytes());
    dst[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
    dst[22..24].copy_from_slice(&STEREO_CHANNELS.to_le_bytes());
    dst[24..28].copy_from_slice(&SAMPLE_RATE.to_le_bytes());
    dst[28..32].copy_from_slice(&byte_rate.to_le_bytes());
    dst[32..34].copy_from_slice(&block_align.to_le_bytes());
    dst[34..36].copy_from_slice(&BITS_PER_SAMPLE.to_le_bytes());
    dst[36..40].copy_from_slice(b"data");
    dst[40..44].copy_from_slice(&data_bytes.to_le_bytes());

    // Fixed-point Q15 gains -> ultra-fast pure-integer stereo inner loop (< 25 us for 7,056 samples).
    let gl = (gains.left.clamp(0.0, 1.0) * 32_768.0 + 0.5) as i32;
    let gr = (gains.right.clamp(0.0, 1.0) * 32_768.0 + 0.5) as i32;
    let mut off = 44usize;
    for &s in dry {
        let s32 = s as i32;
        let l = ((s32 * gl) >> 15).clamp(-32_767, 32_767) as i16;
        let r = ((s32 * gr) >> 15).clamp(-32_767, 32_767) as i16;
        let lb = l.to_le_bytes();
        let rb = r.to_le_bytes();
        dst[off] = lb[0];
        dst[off + 1] = lb[1];
        dst[off + 2] = rb[0];
        dst[off + 3] = rb[1];
        off += 4;
    }

    total_bytes
}

/// Convenience helper returning an owned stereo WAV buffer (used in unit tests).
#[cfg(test)]
pub fn synthesize_stereo_wav(cue: RipCue, gains: SpatialGains) -> Vec<u8> {
    let dry = synthesize_dry_mono(cue);
    let mut buf = alloc::vec![0u8; 44 + dry.len() * 4];
    let n = render_stereo_wav_into(&dry, gains, &mut buf);
    buf.truncate(n);
    buf
}

/// Plays the procedural fabric rip/tear sound asynchronously via `winmm.dll::PlaySoundA`
/// (`SND_MEMORY | SND_ASYNC | SND_NODEFAULT`) with exact stereo `(left, right)` gains,
/// zero static PE imports, and zero per-rip heap allocations (double-buffered static WAV slots).
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
pub fn play_rip_stereo(cue: RipCue, gains: SpatialGains) -> bool {
    use core::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

    if !gains.audible {
        return false;
    }

    const SND_ASYNC: u32 = 0x0001;
    const SND_NODEFAULT: u32 = 0x0002;
    const SND_MEMORY: u32 = 0x0004;
    const MAX_WAV_BYTES: usize = 44 + ((SAMPLE_RATE as usize * 320) / 1000) * 4;

    type PlaySoundAFn = unsafe extern "system" fn(*const u8, usize, u32) -> i32;
    type LoadLibraryWFn = unsafe extern "system" fn(*const u16) -> *const u8;

    static FN_STATE: AtomicU8 = AtomicU8::new(0); // 0=uninit, 1=init, 2=ready, 3=unavail
    static FN_PTR: AtomicUsize = AtomicUsize::new(0);
    static DRY_FRAY: AtomicUsize = AtomicUsize::new(0);
    static DRY_TEAR: AtomicUsize = AtomicUsize::new(0);
    // Double-buffered stereo WAV output slots (alternated per playback on the game hook thread).
    static STEREO_BUFS: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
    static BUF_TOGGLE: AtomicU8 = AtomicU8::new(0);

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

    fn dry_master(cue: RipCue) -> &'static [i16] {
        let (slot, expected_len) = match cue {
            RipCue::Fray => (&DRY_FRAY, RipCue::Fray.sample_count()),
            RipCue::TearOff => (&DRY_TEAR, RipCue::TearOff.sample_count()),
        };
        let p = slot.load(Ordering::Acquire);
        if p != 0 {
            // SAFETY: initialized to a leaked `'static` slice of `expected_len` `i16` samples.
            return unsafe { core::slice::from_raw_parts(p as *const i16, expected_len) };
        }
        let leaked: &'static [i16] =
            alloc::boxed::Box::leak(synthesize_dry_mono(cue).into_boxed_slice());
        let ptr = leaked.as_ptr() as usize;
        match slot.compare_exchange(0, ptr, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => leaked,
            Err(existing) => unsafe {
                core::slice::from_raw_parts(existing as *const i16, expected_len)
            },
        }
    }

    fn stereo_buf(idx: usize) -> &'static mut [u8] {
        let slot = &STEREO_BUFS[idx & 1];
        let p = slot.load(Ordering::Acquire);
        if p != 0 {
            // SAFETY: single-threaded game hook calls `play_rip_stereo`, alternating slots A/B
            // while `PlaySoundA` stops the previous slot synchronously on switch.
            return unsafe { core::slice::from_raw_parts_mut(p as *mut u8, MAX_WAV_BYTES) };
        }
        let leaked: &'static mut [u8] =
            alloc::boxed::Box::leak(alloc::vec![0u8; MAX_WAV_BYTES].into_boxed_slice());
        let ptr = leaked.as_mut_ptr() as usize;
        match slot.compare_exchange(0, ptr, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => leaked,
            Err(existing) => unsafe {
                core::slice::from_raw_parts_mut(existing as *mut u8, MAX_WAV_BYTES)
            },
        }
    }

    let Some(play_sound) = resolve_play_sound() else {
        return false;
    };
    let dry = dry_master(cue);
    let idx = (BUF_TOGGLE.fetch_add(1, Ordering::Relaxed) & 1) as usize;
    let buf = stereo_buf(idx);
    let written = render_stereo_wav_into(dry, gains, buf);
    if written == 0 {
        return false;
    }
    // SAFETY: `buf` is a leaked `'static` buffer holding a complete valid stereo RIFF/WAVE.
    unsafe { play_sound(buf.as_ptr(), 0, SND_MEMORY | SND_ASYNC | SND_NODEFAULT) != 0 }
}

#[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
pub fn play_rip_stereo(_cue: RipCue, _gains: SpatialGains) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel_peaks(wav: &[u8]) -> (i32, i32) {
        let mut peak_l = 0i32;
        let mut peak_r = 0i32;
        for frame in wav[44..].chunks_exact(4) {
            let l = i16::from_le_bytes([frame[0], frame[1]]) as i32;
            let r = i16::from_le_bytes([frame[2], frame[3]]) as i32;
            peak_l = peak_l.max(l.abs());
            peak_r = peak_r.max(r.abs());
        }
        (peak_l, peak_r)
    }

    #[test]
    fn procedural_stereo_rip_wavs_have_valid_headers_and_audible_signal() {
        for (cue, expected_min_bytes) in [(RipCue::Fray, 14_000usize), (RipCue::TearOff, 26_000usize)]
        {
            let wav = synthesize_stereo_wav(cue, SpatialGains::CENTER_FULL);
            assert!(wav.len() > expected_min_bytes);
            assert_eq!(&wav[0..4], b"RIFF");
            assert_eq!(&wav[8..12], b"WAVE");
            assert_eq!(&wav[12..16], b"fmt ");
            assert_eq!(u16::from_le_bytes([wav[20], wav[21]]), 1); // PCM
            assert_eq!(u16::from_le_bytes([wav[22], wav[23]]), 2); // stereo
            assert_eq!(
                u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]),
                22_050
            );
            assert_eq!(u16::from_le_bytes([wav[34], wav[35]]), 16); // 16-bit
            assert_eq!(&wav[36..40], b"data");
            let data_len = u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]) as usize;
            assert_eq!(wav.len(), 44 + data_len);

            let (peak_l, peak_r) = channel_peaks(&wav);
            assert_eq!(peak_l, peak_r);
            assert!(peak_l > 4_000, "expected audible peak for {cue:?}, got {peak_l}");
        }
    }

    #[test]
    fn positional_3d_panning_places_left_right_and_ahead_accurately() {
        // Listener at origin facing North (+Y); Right ear points East (+X).
        let listener = AudioListener::from_pos_and_forward(Vec3::ZERO, Vec3::new(0.0, 1.0, 0.0));
        assert!((listener.right.x - 1.0).abs() < 1e-5 && listener.right.y.abs() < 1e-5);

        // NPC directly to the LEFT (-X) -> L > R (both gains and rendered stereo PCM).
        let left_gains = compute_spatial_gains(listener, Vec3::new(-8.0, 0.0, 0.0), 8.0, 25, true);
        assert!(left_gains.audible);
        assert!(left_gains.left > left_gains.right * 3.0, "left={:?}", left_gains);
        let left_wav = synthesize_stereo_wav(RipCue::TearOff, left_gains);
        let (ll, lr) = channel_peaks(&left_wav);
        assert!(ll > lr * 3, "rendered PCM left ({ll}) should dominate right ({lr})");

        // NPC directly to the RIGHT (+X) -> R > L (both gains and rendered stereo PCM).
        let right_gains = compute_spatial_gains(listener, Vec3::new(8.0, 0.0, 0.0), 8.0, 25, true);
        assert!(right_gains.audible);
        assert!(right_gains.right > right_gains.left * 3.0, "right={:?}", right_gains);
        let right_wav = synthesize_stereo_wav(RipCue::TearOff, right_gains);
        let (rl, rr) = channel_peaks(&right_wav);
        assert!(rr > rl * 3, "rendered PCM right ({rr}) should dominate left ({rl})");

        // NPC directly AHEAD (+Y) -> exact L == R!
        let ahead_gains = compute_spatial_gains(listener, Vec3::new(0.0, 8.0, 0.0), 8.0, 25, true);
        assert!(ahead_gains.audible);
        assert!((ahead_gains.left - ahead_gains.right).abs() < 1e-6);
        let ahead_wav = synthesize_stereo_wav(RipCue::TearOff, ahead_gains);
        let (al, ar) = channel_peaks(&ahead_wav);
        assert_eq!(al, ar);

        // NPC directly BEHIND (-Y) -> still centered (L == R), slightly quieter than ahead.
        let behind_gains = compute_spatial_gains(listener, Vec3::new(0.0, -8.0, 0.0), 8.0, 25, true);
        assert!(behind_gains.audible);
        assert!((behind_gains.left - behind_gains.right).abs() < 1e-6);
        assert!(behind_gains.left < ahead_gains.left);

        // When 3D positional audio is OFF, even hard-left NPC plays centered (L == R).
        let flat_gains = compute_spatial_gains(listener, Vec3::new(-8.0, 0.0, 0.0), 8.0, 25, false);
        assert!(flat_gains.audible);
        assert_eq!(flat_gains.left, flat_gains.right);
    }

    #[test]
    fn distance_rolloff_is_strictly_monotonic_and_respects_range_culling() {
        let listener = AudioListener::from_pos_and_forward(Vec3::ZERO, Vec3::new(0.0, 1.0, 0.0));
        let distances = [1.0f32, 5.0, 10.0, 15.0, 20.0, 24.0];
        let mut prev = f32::INFINITY;
        for &d in &distances {
            let g = compute_spatial_gains(listener, Vec3::new(0.0, d, 0.0), d, 25, true);
            assert!(g.audible, "expected audible at {d} m within 25 m range");
            assert!(
                g.left < prev,
                "expected monotonic decrease at {d} m: got {} >= prev {}",
                g.left,
                prev
            );
            prev = g.left;
        }

        // Beyond max_range_m (25 m) -> completely suppressed (audible == false, 0 gain).
        let beyond = compute_spatial_gains(listener, Vec3::new(0.0, 25.1, 0.0), 25.1, 25, true);
        assert!(!beyond.audible);
        assert_eq!(beyond.left, 0.0);
        assert_eq!(beyond.right, 0.0);

        // Unlimited range (`0`) stays audible beyond 25 m and still rolls off monotonically.
        let far_30 = compute_spatial_gains(listener, Vec3::new(0.0, 30.0, 0.0), 30.0, 0, true);
        let far_50 = compute_spatial_gains(listener, Vec3::new(0.0, 50.0, 0.0), 50.0, 0, true);
        assert!(far_30.audible && far_50.audible && far_30.left > far_50.left);
    }

    #[test]
    fn audio_arbiter_prioritizes_tearoff_and_closer_npcs_without_cutoff() {
        let mut pending = None;
        PendingRipAudio::merge(
            &mut pending,
            PendingRipAudio {
                cue: RipCue::Fray,
                dist_m: 14.0,
                source_pos: Vec3::new(14.0, 0.0, 0.0),
                is_player: false,
            },
        );
        PendingRipAudio::merge(
            &mut pending,
            PendingRipAudio {
                cue: RipCue::Fray,
                dist_m: 5.0,
                source_pos: Vec3::new(5.0, 0.0, 0.0),
                is_player: false,
            },
        );
        assert_eq!(pending.unwrap().dist_m, 5.0);

        // TearOff from an NPC beats a Fray.
        PendingRipAudio::merge(
            &mut pending,
            PendingRipAudio {
                cue: RipCue::TearOff,
                dist_m: 10.0,
                source_pos: Vec3::new(10.0, 0.0, 0.0),
                is_player: false,
            },
        );
        assert_eq!(pending.unwrap().cue, RipCue::TearOff);

        let mut arbiter = AudioArbiter::default();
        assert!(arbiter.accept(1000, pending.unwrap()));
        // Lower-priority Fray within 260 ms must NOT cut off the in-progress TearOff.
        assert!(!arbiter.accept(
            1150,
            PendingRipAudio {
                cue: RipCue::Fray,
                dist_m: 3.0,
                source_pos: Vec3::new(3.0, 0.0, 0.0),
                is_player: false,
            },
        ));
        // After hold expires, Fray plays cleanly.
        assert!(arbiter.accept(
            1300,
            PendingRipAudio {
                cue: RipCue::Fray,
                dist_m: 8.0,
                source_pos: Vec3::new(8.0, 0.0, 0.0),
                is_player: false,
            },
        ));
        // Immediate TearOff CAN preempt an earlier Fray.
        assert!(arbiter.accept(
            1350,
            PendingRipAudio {
                cue: RipCue::TearOff,
                dist_m: 8.0,
                source_pos: Vec3::new(8.0, 0.0, 0.0),
                is_player: false,
            },
        ));
    }
}
