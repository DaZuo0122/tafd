#[cfg(feature = "klicky-packs")]
pub mod klicky;
pub mod wav_dir;

use std::path::Path;
use tafd_core::{PackEntry, PackFormat, Result, SoundBank};

/// Load a `SoundBank` from a configured `PackEntry`, converting to `(target_rate, target_channels)`.
pub fn load_sound_bank(
    entry: &PackEntry,
    target_rate: u32,
    target_channels: u16,
) -> Result<SoundBank> {
    let format = resolve_format(&entry.path, entry.format);
    match format {
        PackFormat::WavDir => wav_dir::load(entry, target_rate, target_channels),
        PackFormat::Klicky => {
            #[cfg(feature = "klicky-packs")]
            {
                klicky::load(entry, target_rate, target_channels)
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
pub fn load_wav_dir_default(
    dir: &Path,
    target_rate: u32,
    target_channels: u16,
) -> Result<SoundBank> {
    let entry = PackEntry {
        path: dir.to_path_buf(),
        format: PackFormat::Auto,
        gain: 1.0,
        key_overrides: Default::default(),
    };
    load_sound_bank(&entry, target_rate, target_channels)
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

/// Convert interleaved PCM between channel counts (e.g. mono<->stereo, multi->mono/stereo).
pub(crate) fn convert_channels(input: &[f32], src_ch: usize, dst_ch: usize) -> Vec<f32> {
    if src_ch == 0 || dst_ch == 0 || input.is_empty() {
        return Vec::new();
    }
    if src_ch == dst_ch {
        return input.to_vec();
    }
    let frames = input.len() / src_ch;
    let mut out = Vec::with_capacity(frames * dst_ch);

    match (src_ch, dst_ch) {
        (1, 2) => {
            for &s in input {
                out.push(s);
                out.push(s);
            }
        }
        (src, 1) => {
            let inv = 1.0 / src as f32;
            for frame in input.chunks_exact(src) {
                let sum: f32 = frame.iter().copied().sum();
                out.push(sum * inv);
            }
        }
        (src, 2) => {
            // Downmix >2 channels by averaging into L/R
            for frame in input.chunks_exact(src) {
                out.push(frame[0]);
                out.push(frame[1]);
            }
        }
        (src, dst) => {
            for frame in input.chunks_exact(src) {
                for ch in 0..dst {
                    out.push(frame[ch % src]);
                }
            }
        }
    }
    out
}

/// Linear resampler for interleaved PCM (executed once at pack load time).
pub(crate) fn resample_linear(
    input: &[f32],
    channels: usize,
    src_rate: u32,
    dst_rate: u32,
) -> Vec<f32> {
    if channels == 0 || src_rate == 0 || dst_rate == 0 || input.is_empty() {
        return Vec::new();
    }
    if src_rate == dst_rate {
        return input.to_vec();
    }
    let src_frames = input.len() / channels;
    if src_frames < 2 {
        return input.to_vec();
    }
    let ratio = src_rate as f64 / dst_rate as f64;
    let dst_frames = ((src_frames as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(dst_frames * channels);

    for i in 0..dst_frames {
        let src_pos = i as f64 * ratio;
        let idx0 = (src_pos.floor() as usize).min(src_frames - 1);
        let idx1 = (idx0 + 1).min(src_frames - 1);
        let frac = (src_pos - idx0 as f64) as f32;

        let base0 = idx0 * channels;
        let base1 = idx1 * channels;
        for ch in 0..channels {
            let s0 = input[base0 + ch];
            let s1 = input[base1 + ch];
            out.push(s0 + (s1 - s0) * frac);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_conversion_mono_stereo_roundtrip() {
        let mono = vec![0.25, -0.5, 0.75];
        let stereo = convert_channels(&mono, 1, 2);
        assert_eq!(stereo, vec![0.25, 0.25, -0.5, -0.5, 0.75, 0.75]);
        let back = convert_channels(&stereo, 2, 1);
        assert_eq!(back, mono);
    }

    #[test]
    fn resample_doubles_length_when_rate_doubles() {
        let input = vec![0.0, 0.5, 1.0, 0.5];
        let out = resample_linear(&input, 1, 24_000, 48_000);
        assert_eq!(out.len(), 8);
    }
}
