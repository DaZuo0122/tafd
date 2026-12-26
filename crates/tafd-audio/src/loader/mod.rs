#[cfg(feature = "klicky-packs")]
pub mod klicky;
pub mod wav_dir;

use std::path::Path;
use tafd_core::{f32_to_i16, PackEntry, PackFormat, Result, SoundBank};

/// Load a compacted mono `i16` `SoundBank` from `entry`, resampled to `target_rate`.
pub fn load_sound_bank(entry: &PackEntry, target_rate: u32) -> Result<SoundBank> {
    let format = resolve_format(&entry.path, entry.format);
    match format {
        PackFormat::WavDir => wav_dir::load(entry, target_rate),
        PackFormat::Klicky => {
            #[cfg(feature = "klicky-packs")]
            {
                klicky::load(entry, target_rate)
            }
            #[cfg(not(feature = "klicky-packs"))]
            {
                Err(tafd_core::TafdError::SoundPackLoad {
                    path: entry.path.clone(),
                    reason: "klicky-packs feature is disabled in this build".into(),
                })
            }
        }
        PackFormat::Auto => unreachable!("resolve_format never returns Auto"),
    }
}

/// Convenience loader for a plain WAV directory (e.g. CLI `--sound-pack` or bundled `assets/sounds`).
pub fn load_wav_dir_default(dir: &Path, target_rate: u32) -> Result<SoundBank> {
    let entry = PackEntry {
        path: dir.to_path_buf(),
        format: PackFormat::Auto,
        gain: 1.0,
        key_overrides: Default::default(),
    };
    load_sound_bank(&entry, target_rate)
}

fn resolve_format(dir: &Path, requested: PackFormat) -> PackFormat {
    match requested {
        PackFormat::Auto => {
            if dir.join("config.json").is_file() {
                PackFormat::Klicky
            } else {
                PackFormat::WavDir
            }
        }
        other => other,
    }
}

/// Downmix interleaved `f32` samples directly into mono `i16`.
pub(crate) fn mix_to_mono_i16(input: &[f32], src_ch: usize) -> Vec<i16> {
    if src_ch == 0 || input.is_empty() {
        return Vec::new();
    }
    if src_ch == 1 {
        return input.iter().map(|&s| f32_to_i16(s)).collect();
    }
    let frames = input.len() / src_ch;
    let inv = 1.0 / src_ch as f32;
    let mut out = Vec::with_capacity(frames);
    for frame in input.chunks_exact(src_ch) {
        let sum: f32 = frame.iter().copied().sum();
        out.push(f32_to_i16(sum * inv));
    }
    out
}

/// Linear resampler for mono `i16` slices (executed once at pack load time).
pub(crate) fn resample_mono_i16(input: &[i16], src_rate: u32, dst_rate: u32) -> Vec<i16> {
    if src_rate == 0 || dst_rate == 0 || input.is_empty() {
        return Vec::new();
    }
    if src_rate == dst_rate || input.len() < 2 {
        return input.to_vec();
    }
    let src_frames = input.len();
    let ratio = src_rate as f64 / dst_rate as f64;
    let dst_frames = ((src_frames as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(dst_frames);

    for i in 0..dst_frames {
        let src_pos = i as f64 * ratio;
        let idx0 = (src_pos.floor() as usize).min(src_frames - 1);
        let idx1 = (idx0 + 1).min(src_frames - 1);
        let frac = (src_pos - idx0 as f64) as f32;

        let s0 = input[idx0] as f32;
        let s1 = input[idx1] as f32;
        let interp = (s0 + (s1 - s0) * frac).round().clamp(-32768.0, 32767.0) as i16;
        out.push(interp);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downmixes_stereo_to_mono_i16() {
        let stereo = vec![0.5, 0.5, -0.5, -0.5];
        let mono = mix_to_mono_i16(&stereo, 2);
        assert_eq!(mono.len(), 2);
        assert!((mono[0] as f32 / 32767.0 - 0.5).abs() < 1e-3);
        assert!((mono[1] as f32 / 32767.0 + 0.5).abs() < 1e-3);
    }

    #[test]
    fn resample_mono_i16_doubles_length() {
        let input = vec![0i16, 10000, 20000, 10000];
        let out = resample_mono_i16(&input, 24_000, 48_000);
        assert_eq!(out.len(), 8);
    }
}
