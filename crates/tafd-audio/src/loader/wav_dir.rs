use crate::loader::{convert_channels, resample_linear};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tafd_core::{Key, PackEntry, Result, SampleSlice, SoundBank, TafdError, KEY_COUNT};

/// Load all `.wav` files in `entry.path` into a single contiguous `SoundBank`.
pub fn load(entry: &PackEntry, target_rate: u32, target_channels: u16) -> Result<SoundBank> {
    let dir = &entry.path;
    if !dir.is_dir() {
        return Err(TafdError::SoundPackLoad {
            path: dir.clone(),
            reason: "directory does not exist".into(),
        });
    }

    let mut wav_files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| TafdError::SoundPackLoad {
            path: dir.clone(),
            reason: e.to_string(),
        })?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
        })
        .collect();

    wav_files.sort();

    if wav_files.is_empty() {
        return Err(TafdError::SoundPackLoad {
            path: dir.clone(),
            reason: "no .wav files found in directory".into(),
        });
    }

    let dst_ch = (target_channels as usize).max(1);
    let mut pcm = Vec::new();
    let mut file_slices: HashMap<String, SampleSlice> = HashMap::new();
    let mut all_slices: Vec<(String, SampleSlice)> = Vec::with_capacity(wav_files.len());

    for path in &wav_files {
        let samples = decode_wav_normalized(path, target_rate, dst_ch)?;
        let frames = samples.len() / dst_ch;
        let offset = pcm.len() / dst_ch;
        pcm.extend_from_slice(&samples);

        let slice = SampleSlice::new(offset, frames);
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            let key = name.to_ascii_lowercase();
            file_slices.insert(key.clone(), slice);
            all_slices.push((key, slice));
        }
    }

    let mut key_lut = [None; KEY_COUNT];
    let mut override_files: HashSet<String> = HashSet::new();

    for (key_name, file_name) in &entry.key_overrides {
        let Some(key) = Key::from_name(key_name) else {
            log::warn!("Unknown key name '{}' in key_overrides", key_name);
            continue;
        };
        let lookup = file_name.trim().to_ascii_lowercase();
        if let Some(&slice) = file_slices.get(&lookup) {
            key_lut[key.as_index()] = Some(slice);
            override_files.insert(lookup);
        } else {
            log::warn!(
                "key_overrides: '{}' -> '{}' not found in {}",
                key_name,
                file_name,
                dir.display()
            );
        }
    }

    // Files referenced exclusively by key_overrides (e.g. return_bell.wav) stay out of fallback_pool
    // unless excluding them would leave fallback_pool empty.
    let mut fallback_pool: Vec<SampleSlice> = all_slices
        .iter()
        .filter(|(name, _)| !override_files.contains(name))
        .map(|(_, slice)| *slice)
        .collect();

    if fallback_pool.is_empty() {
        fallback_pool = all_slices.into_iter().map(|(_, s)| s).collect();
    }

    Ok(SoundBank {
        pcm: Arc::from(pcm.into_boxed_slice()),
        channels: dst_ch,
        key_lut,
        fallback_pool,
        pack_gain: entry.gain.max(0.0),
    })
}

fn decode_wav_normalized(path: &Path, target_rate: u32, target_channels: usize) -> Result<Vec<f32>> {
    let mut reader = hound::WavReader::open(path).map_err(|e| TafdError::SoundPackLoad {
        path: path.to_path_buf(),
        reason: e.to_string(),
    })?;
    let spec = reader.spec();
    let src_ch = (spec.channels as usize).max(1);
    let src_rate = spec.sample_rate;

    let raw: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .collect::<std::result::Result<Vec<f32>, _>>(),
        hound::SampleFormat::Int => {
            let bits = spec.bits_per_sample.clamp(1, 32);
            let scale = if bits >= 32 {
                i32::MAX as f32
            } else {
                ((1u32 << (bits - 1)) as f32).max(1.0)
            };
            let inv = 1.0 / scale;
            reader
                .samples::<i32>()
                .map(|r| r.map(|s| (s as f32 * inv).clamp(-1.0, 1.0)))
                .collect::<std::result::Result<Vec<f32>, _>>()
        }
    }
    .map_err(|e| TafdError::SoundPackLoad {
        path: path.to_path_buf(),
        reason: e.to_string(),
    })?;

    let ch_matched = convert_channels(&raw, src_ch, target_channels);
    let resampled = if target_rate > 0 && src_rate > 0 && src_rate != target_rate {
        resample_linear(&ch_matched, target_channels, src_rate, target_rate)
    } else {
        ch_matched
    };

    Ok(resampled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_16bit_wav_with_correct_full_scale() {
        let dir = std::env::temp_dir().join("tafd_wav_16bit_test");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("click1.wav");

        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 48000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&path, spec).unwrap();
        writer.write_sample(16384i16).unwrap(); // 0.5 full-scale
        writer.write_sample(-16384i16).unwrap(); // -0.5 full-scale
        writer.finalize().unwrap();

        let samples = decode_wav_normalized(&path, 48000, 1).unwrap();
        assert!((samples[0] - 0.5).abs() < 1e-3, "got {}", samples[0]);
        assert!((samples[1] + 0.5).abs() < 1e-3, "got {}", samples[1]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
