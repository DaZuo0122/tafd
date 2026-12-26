use crate::loader::{mix_to_mono_i16, resample_mono_i16};
use serde::Deserialize;
use std::collections::HashMap;
use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use tafd_core::{Key, PackEntry, Result, SampleSlice, SoundBank, TafdError, KEY_COUNT};

#[derive(Debug, Deserialize)]
struct KlickyConfig {
    #[serde(default)]
    sound: Option<String>,
    #[serde(default)]
    defines: HashMap<String, Option<[f64; 2]>>,
}

/// Load a Klicky / KeyEcho single-file slice pack (`config.json` + `sound.ogg` / `sound.wav`).
/// Decodes straight to mono `i16` and compacts ONLY the defined key slices, stripping all
/// inter-key silence to minimize steady-state and peak memory usage.
pub fn load(entry: &PackEntry, target_rate: u32) -> Result<SoundBank> {
    let dir = &entry.path;
    let cfg_path = dir.join("config.json");
    let cfg_text = std::fs::read_to_string(&cfg_path).map_err(|e| TafdError::SoundPackLoad {
        path: cfg_path.clone(),
        reason: e.to_string(),
    })?;
    let cfg: KlickyConfig =
        serde_json::from_str(&cfg_text).map_err(|e| TafdError::SoundPackLoad {
            path: cfg_path.clone(),
            reason: format!("invalid config.json: {e}"),
        })?;

    let sound_path = resolve_sound_file(dir, cfg.sound.as_deref())?;
    let (raw_mono, src_rate) = decode_audio_to_mono_i16(&sound_path)?;
    let total_src_frames = raw_mono.len();
    if total_src_frames == 0 {
        return Err(TafdError::SoundPackLoad {
            path: sound_path,
            reason: "decoded audio contains zero frames".into(),
        });
    }

    let final_rate = if target_rate > 0 {
        target_rate
    } else {
        src_rate
    };

    // Sort define entries for deterministic compact packing and deduplicate identical ranges.
    let mut entries: Vec<(&String, [f64; 2])> = cfg
        .defines
        .iter()
        .filter_map(|(name, range)| range.map(|r| (name, r)))
        .collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));

    let mut compacted: Vec<i16> = Vec::new();
    let mut range_cache: HashMap<(usize, usize), SampleSlice> = HashMap::new();
    let mut named_slices: HashMap<String, SampleSlice> = HashMap::new();
    let mut key_lut = [None; KEY_COUNT];
    let mut letter_fallback: Vec<SampleSlice> = Vec::new();
    let mut any_fallback: Vec<SampleSlice> = Vec::new();

    for (raw_name, [start_ms, duration_ms]) in entries {
        if duration_ms <= 0.0 || start_ms < 0.0 {
            continue;
        }
        let start_src = ((start_ms / 1000.0) * src_rate as f64).round() as usize;
        let len_src = ((duration_ms / 1000.0) * src_rate as f64).round() as usize;
        if start_src >= total_src_frames || len_src == 0 {
            continue;
        }
        let clamped_len = len_src.min(total_src_frames - start_src);

        let slice = *range_cache.entry((start_src, clamped_len)).or_insert_with(|| {
            let src_chunk = &raw_mono[start_src..start_src + clamped_len];
            let offset = compacted.len();
            if src_rate != final_rate {
                let resampled = resample_mono_i16(src_chunk, src_rate, final_rate);
                let len = resampled.len();
                compacted.extend_from_slice(&resampled);
                SampleSlice::new(offset, len)
            } else {
                compacted.extend_from_slice(src_chunk);
                SampleSlice::new(offset, clamped_len)
            }
        });

        named_slices.insert(raw_name.to_ascii_lowercase(), slice);
        any_fallback.push(slice);

        if let Some(key) = Key::from_name(raw_name) {
            key_lut[key.as_index()] = Some(slice);
            if matches!(key.as_index(), 1..=26) {
                letter_fallback.push(slice);
            }
        }
    }

    // Drop the full uncompacted recording before finalizing the bank.
    drop(raw_mono);

    for (key_name, target_define) in &entry.key_overrides {
        let Some(key) = Key::from_name(key_name) else {
            log::warn!("Unknown key name '{}' in key_overrides", key_name);
            continue;
        };
        let lookup = target_define.trim().to_ascii_lowercase();
        if let Some(&slice) = named_slices.get(&lookup) {
            key_lut[key.as_index()] = Some(slice);
        } else {
            log::warn!(
                "key_overrides: '{}' -> '{}' not found in {}",
                key_name,
                target_define,
                cfg_path.display()
            );
        }
    }

    let fallback_pool = if !letter_fallback.is_empty() {
        letter_fallback
    } else {
        any_fallback
    };

    if fallback_pool.is_empty() || compacted.is_empty() {
        return Err(TafdError::SoundPackLoad {
            path: cfg_path,
            reason: "no valid key slices found in config.json".into(),
        });
    }

    log::debug!(
        "Compacted klicky pack '{}': {:.2} MB mono i16 ({} frames @ {} Hz)",
        dir.display(),
        (compacted.len() * std::mem::size_of::<i16>()) as f64 / 1_048_576.0,
        compacted.len(),
        final_rate
    );

    Ok(SoundBank {
        pcm: Arc::from(compacted.into_boxed_slice()),
        key_lut,
        fallback_pool,
        pack_gain: entry.gain.max(0.0),
    })
}

fn resolve_sound_file(dir: &Path, configured: Option<&str>) -> Result<std::path::PathBuf> {
    if let Some(name) = configured {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    for default_name in ["sound.ogg", "sound.wav"] {
        let candidate = dir.join(default_name);
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    Err(TafdError::SoundPackLoad {
        path: dir.to_path_buf(),
        reason: "sound.ogg (or sound.wav) not found in klicky pack directory".into(),
    })
}

/// Decode directly packet-by-packet into a single mono `i16` Vec to keep peak RAM tiny.
fn decode_audio_to_mono_i16(path: &Path) -> Result<(Vec<i16>, u32)> {
    let file = File::open(path).map_err(|e| TafdError::SoundPackLoad {
        path: path.to_path_buf(),
        reason: e.to_string(),
    })?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| TafdError::SoundPackLoad {
            path: path.to_path_buf(),
            reason: format!("probe failed: {e}"),
        })?;

    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or_else(|| TafdError::SoundPackLoad {
            path: path.to_path_buf(),
            reason: "no supported audio track found".into(),
        })?;

    let track_id = track.id;
    let sample_rate = track.codec_params.sample_rate.unwrap_or(48_000);

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| TafdError::SoundPackLoad {
            path: path.to_path_buf(),
            reason: format!("decoder init failed: {e}"),
        })?;

    let mut out_mono: Vec<i16> = Vec::new();
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(e) => {
                return Err(TafdError::SoundPackLoad {
                    path: path.to_path_buf(),
                    reason: format!("packet read failed: {e}"),
                });
            }
        };

        if packet.track_id() != track_id {
            continue;
        }

        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(e) => {
                return Err(TafdError::SoundPackLoad {
                    path: path.to_path_buf(),
                    reason: format!("decode error: {e}"),
                });
            }
        };

        let spec = *decoded.spec();
        let ch = spec.channels.count().max(1);
        let needed_cap = decoded.capacity() as u64;
        let buf = match sample_buf.as_mut() {
            Some(b) if b.capacity() as u64 >= needed_cap => b,
            _ => {
                sample_buf = Some(SampleBuffer::<f32>::new(needed_cap, spec));
                sample_buf.as_mut().unwrap()
            }
        };
        buf.copy_interleaved_ref(decoded);
        out_mono.extend_from_slice(&mix_to_mono_i16(buf.samples(), ch));
    }

    Ok((out_mono, sample_rate))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tafd_core::{FallbackStrategy, PackFormat};

    #[test]
    fn loads_klicky_pack_slices_and_overrides() {
        let dir = std::env::temp_dir().join("tafd_klicky_loader_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // Write a 300ms 48kHz mono WAV (14400 frames) with 100ms unused silence in the middle.
        let sound_path = dir.join("sound.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&sound_path, spec).unwrap();
        for i in 0..14400 {
            let val = if i < 2400 {
                8000i16
            } else if i >= 9600 {
                16000i16
            } else {
                0i16
            };
            writer.write_sample(val).unwrap();
        }
        writer.finalize().unwrap();

        let cfg_json = r#"{
            "key_define_type": "single",
            "defines": {
                "KeyA": [0, 50],
                "Enter": [200, 100]
            }
        }"#;
        std::fs::write(dir.join("config.json"), cfg_json).unwrap();

        let mut overrides = HashMap::new();
        overrides.insert("Space".into(), "Enter".into());

        let entry = PackEntry {
            path: dir.clone(),
            format: PackFormat::Auto,
            gain: 0.9,
            key_overrides: overrides,
        };

        let bank = crate::load_sound_bank(&entry, 48_000).unwrap();
        // Compacted PCM should contain ONLY 2400 + 4800 = 7200 frames (silence stripped!)
        assert_eq!(bank.pcm.len(), 7200);

        let mut rng = 1u64;
        let mut seq = 0usize;
        let mut last = usize::MAX;

        let s_a = bank
            .resolve(Key::KeyA, FallbackStrategy::Random, &mut rng, &mut seq, &mut last)
            .unwrap();
        assert_eq!(s_a.len, 2400);

        let s_enter = bank
            .resolve(Key::Enter, FallbackStrategy::Random, &mut rng, &mut seq, &mut last)
            .unwrap();
        assert_eq!(s_enter.len, 4800);

        // Space was overridden to alias Enter
        let s_space = bank
            .resolve(Key::Space, FallbackStrategy::Random, &mut rng, &mut seq, &mut last)
            .unwrap();
        assert_eq!(s_space, s_enter);

        // Unmapped key falls back to letter pool (KeyA)
        let s_z = bank
            .resolve(Key::KeyZ, FallbackStrategy::Random, &mut rng, &mut seq, &mut last)
            .unwrap();
        assert_eq!(s_z, s_a);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn loads_all_vendored_klicky_ogg_packs() {
        let packs_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/packs");
        if !packs_dir.is_dir() {
            return;
        }
        let mut loaded = 0usize;
        for entry in std::fs::read_dir(&packs_dir).unwrap().flatten() {
            let path = entry.path();
            if !path.is_dir() || !path.join("config.json").is_file() {
                continue;
            }
            let pack_entry = PackEntry {
                path: path.clone(),
                format: PackFormat::Auto,
                gain: 1.0,
                key_overrides: HashMap::new(),
            };
            let bank = crate::load_sound_bank(&pack_entry, 48_000)
                .unwrap_or_else(|e| panic!("failed to load {}: {e}", path.display()));
            assert!(!bank.is_empty(), "empty bank for {}", path.display());
            // Verify compaction keeps every pack well under 2.5 MB of PCM.
            let bytes = bank.pcm.len() * std::mem::size_of::<i16>();
            assert!(
                bytes < 2_500_000,
                "expected compacted PCM < 2.5MB for {}, got {} bytes",
                path.display(),
                bytes
            );
            assert!(bank.key_lut[Key::KeyA.as_index()].is_some());
            assert!(bank.key_lut[Key::Enter.as_index()].is_some());
            assert!(bank.key_lut[Key::Space.as_index()].is_some());
            loaded += 1;
        }
        assert_eq!(loaded, 10, "expected all 10 vendored klicky packs to load");
    }
}
