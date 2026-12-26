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
