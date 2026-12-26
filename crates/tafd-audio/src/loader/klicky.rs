use crate::loader::{convert_channels, resample_linear};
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

/// Load a Klicky / KeyEcho single-file slice sound pack (`config.json` + `sound.ogg` / `sound.wav`).
pub fn load(entry: &PackEntry, target_rate: u32, target_channels: u16) -> Result<SoundBank> {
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
    let (decoded, src_rate, src_ch) = decode_audio_file(&sound_path)?;

    let dst_ch = (target_channels as usize).max(1);
    let ch_matched = convert_channels(&decoded, src_ch, dst_ch);
    let final_rate = if target_rate > 0 {
        target_rate
    } else {
        src_rate
    };
    let pcm = if src_rate > 0 && src_rate != final_rate {
        resample_linear(&ch_matched, dst_ch, src_rate, final_rate)
    } else {
        ch_matched
    };

    let total_frames = pcm.len() / dst_ch;
    if total_frames == 0 {
        return Err(TafdError::SoundPackLoad {
            path: sound_path,
            reason: "decoded audio contains zero frames".into(),
        });
    }

    // Build slice table keyed by normalized define name so key_overrides can alias cleanly.
    let mut named_slices: HashMap<String, SampleSlice> = HashMap::new();
    let mut key_lut = [None; KEY_COUNT];
    let mut letter_fallback: Vec<SampleSlice> = Vec::new();
    let mut any_fallback: Vec<SampleSlice> = Vec::new();

    for (raw_name, maybe_range) in &cfg.defines {
        let Some([start_ms, duration_ms]) = maybe_range else {
            continue;
        };
        if *duration_ms <= 0.0 || *start_ms < 0.0 {
            continue;
        }
        let start_frame = ((start_ms / 1000.0) * final_rate as f64).round() as usize;
        let len_frames = ((duration_ms / 1000.0) * final_rate as f64).round() as usize;
        if start_frame >= total_frames || len_frames == 0 {
            continue;
        }
        let clamped_len = len_frames.min(total_frames - start_frame);
        let slice = SampleSlice::new(start_frame, clamped_len);

        named_slices.insert(raw_name.to_ascii_lowercase(), slice);
        any_fallback.push(slice);

        if let Some(key) = Key::from_name(raw_name) {
            key_lut[key.as_index()] = Some(slice);
            if matches!(key.as_index(), 1..=26) {
                letter_fallback.push(slice);
            }
        }
    }

    // Apply user key_overrides (mapping a Key name to another define key in config.json)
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

    if fallback_pool.is_empty() {
        return Err(TafdError::SoundPackLoad {
            path: cfg_path,
            reason: "no valid key slices found in config.json".into(),
        });
    }

    Ok(SoundBank {
        pcm: Arc::from(pcm.into_boxed_slice()),
        channels: dst_ch,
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

fn decode_audio_file(path: &Path) -> Result<(Vec<f32>, u32, usize)> {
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
    let mut channels = track
        .codec_params
        .channels
        .map(|c| c.count())
        .unwrap_or(1);

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| TafdError::SoundPackLoad {
            path: path.to_path_buf(),
            reason: format!("decoder init failed: {e}"),
        })?;

    let mut out = Vec::new();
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
        channels = spec.channels.count().max(1);
        let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        buf.copy_interleaved_ref(decoded);
        out.extend_from_slice(buf.samples());
    }

    Ok((out, sample_rate, channels))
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

        // Write a 200ms 48kHz mono WAV (9600 frames)
        let sound_path = dir.join("sound.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&sound_path, spec).unwrap();
        for i in 0..9600 {
            let val = if i < 4800 { 8000i16 } else { 16000i16 };
            writer.write_sample(val).unwrap();
        }
        writer.finalize().unwrap();

        let cfg_json = r#"{
            "key_define_type": "single",
            "defines": {
                "KeyA": [0, 50],
                "Enter": [100, 100]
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

        let bank = crate::load_sound_bank(&entry, 48_000, 1).unwrap();
        let mut rng = 1u64;
        let mut seq = 0usize;
        let mut last = usize::MAX;

        let s_a = bank
            .resolve(Key::KeyA, FallbackStrategy::Random, &mut rng, &mut seq, &mut last)
            .unwrap();
        assert_eq!(s_a.offset, 0);
        assert_eq!(s_a.len, 2400);

        let s_enter = bank
            .resolve(Key::Enter, FallbackStrategy::Random, &mut rng, &mut seq, &mut last)
            .unwrap();
        assert_eq!(s_enter.offset, 4800);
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
            let bank = crate::load_sound_bank(&pack_entry, 48_000, 1)
                .unwrap_or_else(|e| panic!("failed to load {}: {e}", path.display()));
            assert!(!bank.is_empty(), "empty bank for {}", path.display());
            assert!(
                bank.key_lut[Key::KeyA.as_index()].is_some(),
                "KeyA missing in {}",
                path.display()
            );
            assert!(
                bank.key_lut[Key::Enter.as_index()].is_some(),
                "Enter missing in {}",
                path.display()
            );
            assert!(
                bank.key_lut[Key::Space.as_index()].is_some(),
                "Space missing in {}",
                path.display()
            );
            loaded += 1;
        }
        assert_eq!(loaded, 10, "expected all 10 vendored klicky packs to load");
    }
}
