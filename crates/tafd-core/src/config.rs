use crate::focus::FocusConfig;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

/// Hard structural invariant: maximum simultaneous voices.
pub const MAX_VOICES: usize = 8;

/// Default config values.
pub const DEFAULT_SAMPLE_RATE: u32 = 0; // 0 = follow output device
pub const DEFAULT_CHANNELS: u16 = 0; // 0 = follow output device
pub const DEFAULT_BUFFER_SIZE: u32 = 128;
pub const DEFAULT_MASTER_GAIN: f32 = 1.0;
pub const DEFAULT_VOICE_COUNT: usize = 8;
pub const DEFAULT_SUPPRESS_REPEAT: bool = true;
pub const DEFAULT_PLAY_ON_RELEASE: bool = false;
pub const DEFAULT_WATCH_CONFIG: bool = true;
pub const DEFAULT_PITCH_JITTER: f32 = 0.03;
pub const DEFAULT_GAIN_JITTER: f32 = 0.08;
pub const DEFAULT_PACK_GAIN: f32 = 1.0;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Config {
    #[serde(default)]
    pub runtime: RuntimeConfig,
    #[serde(default)]
    pub audio: AudioConfig,
    #[serde(default)]
    pub input: InputConfig,
    #[serde(default)]
    pub focus: FocusConfig,
    #[serde(default)]
    pub sound: SoundConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            runtime: RuntimeConfig::default(),
            audio: AudioConfig::default(),
            input: InputConfig::default(),
            focus: FocusConfig::default(),
            sound: SoundConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimeConfig {
    #[serde(default = "default_watch_config")]
    pub watch_config: bool,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            watch_config: DEFAULT_WATCH_CONFIG,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AudioConfig {
    #[serde(default = "default_sample_rate")]
    pub sample_rate: u32,
    #[serde(default = "default_channels")]
    pub channels: u16,
    #[serde(default = "default_buffer_size")]
    pub buffer_size: u32,
    #[serde(default = "default_master_gain")]
    pub master_gain: f32,
    #[serde(default)]
    pub preferred_device: Option<String>,
    #[serde(default = "default_voice_count")]
    pub voice_count: usize,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            sample_rate: DEFAULT_SAMPLE_RATE,
            channels: DEFAULT_CHANNELS,
            buffer_size: DEFAULT_BUFFER_SIZE,
            master_gain: DEFAULT_MASTER_GAIN,
            preferred_device: None,
            voice_count: DEFAULT_VOICE_COUNT,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InputConfig {
    #[serde(default = "default_suppress_repeat")]
    pub suppress_repeat: bool,
    #[serde(default = "default_play_on_release")]
    pub play_on_release: bool,
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            suppress_repeat: DEFAULT_SUPPRESS_REPEAT,
            play_on_release: DEFAULT_PLAY_ON_RELEASE,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum FallbackStrategy {
    #[default]
    Random,
    Sequential,
    Hash,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PackFormat {
    #[default]
    Auto,
    Klicky,
    WavDir,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PackEntry {
    pub path: PathBuf,
    #[serde(default)]
    pub format: PackFormat,
    #[serde(default = "default_pack_gain")]
    pub gain: f32,
    #[serde(default)]
    pub key_overrides: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SoundConfig {
    #[serde(default)]
    pub active: String,
    #[serde(default)]
    pub fallback_strategy: FallbackStrategy,
    #[serde(default = "default_pitch_jitter")]
    pub pitch_jitter: f32,
    #[serde(default = "default_gain_jitter")]
    pub gain_jitter: f32,
    #[serde(default)]
    pub packs: BTreeMap<String, PackEntry>,
}

impl Default for SoundConfig {
    fn default() -> Self {
        Self {
            active: String::new(),
            fallback_strategy: FallbackStrategy::Random,
            pitch_jitter: DEFAULT_PITCH_JITTER,
            gain_jitter: DEFAULT_GAIN_JITTER,
            packs: BTreeMap::new(),
        }
    }
}

impl SoundConfig {
    /// Returns true when the active pack explicitly requests mute (`"none"` or `""` when packs exist).
    pub fn is_muted(&self) -> bool {
        self.active.eq_ignore_ascii_case("none")
    }

    /// Resolve the active `PackEntry` if named and present in `packs`.
    pub fn active_pack(&self) -> Option<&PackEntry> {
        if self.active.is_empty() || self.is_muted() {
            return None;
        }
        self.packs.get(&self.active)
    }
}

fn default_watch_config() -> bool {
    DEFAULT_WATCH_CONFIG
}
fn default_sample_rate() -> u32 {
    DEFAULT_SAMPLE_RATE
}
fn default_channels() -> u16 {
    DEFAULT_CHANNELS
}
fn default_buffer_size() -> u32 {
    DEFAULT_BUFFER_SIZE
}
fn default_master_gain() -> f32 {
    DEFAULT_MASTER_GAIN
}
fn default_voice_count() -> usize {
    DEFAULT_VOICE_COUNT
}
fn default_suppress_repeat() -> bool {
    DEFAULT_SUPPRESS_REPEAT
}
fn default_play_on_release() -> bool {
    DEFAULT_PLAY_ON_RELEASE
}
fn default_pitch_jitter() -> f32 {
    DEFAULT_PITCH_JITTER
}
fn default_gain_jitter() -> f32 {
    DEFAULT_GAIN_JITTER
}
fn default_pack_gain() -> f32 {
    DEFAULT_PACK_GAIN
}

/// Default template written on first launch when no config file exists.
pub fn default_config_toml() -> &'static str {
    r#"[runtime]
watch_config = true

[audio]
sample_rate = 0     # 0 = follow system output device
channels = 0        # 0 = follow system output device
buffer_size = 128
master_gain = 1.0
voice_count = 8
# preferred_device = "Speakers"

[input]
suppress_repeat = true
play_on_release = false

[focus]
mode = "all"        # "all" | "allowlist" | "denylist"
processes = []      # e.g. ["rio", "WindowsTerminal"]
title_contains = []
match_policy = "any"
idle_pause_ms = 2000

[sound]
active = ""         # pack name below, or "none" to mute
fallback_strategy = "random" # "random" | "sequential" | "hash"
pitch_jitter = 0.03
gain_jitter = 0.08

# Example pack definitions:
# [sound.packs.typewriter]
# path = "C:/Users/Me/sounds/typewriter"
# format = "auto"   # "auto" | "klicky" | "wav_dir"
# gain = 1.0
# [sound.packs.typewriter.key_overrides]
# Enter = "return_bell.wav"
# Space = "spacebar.wav"
"#
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::focus::{FocusMode, MatchPolicy};

    #[test]
    fn minimal_config_deserializes_with_defaults() {
        let toml_str = r#"
[focus]
mode = "allowlist"
processes = ["rio"]

[sound]
active = "cherry_blue"

[sound.packs.cherry_blue]
path = "C:/packs/cherry"
"#;
        let cfg: Config = toml::from_str(toml_str).expect("parse minimal config");
        assert!(cfg.runtime.watch_config);
        assert_eq!(cfg.audio.sample_rate, 0);
        assert_eq!(cfg.audio.buffer_size, 128);
        assert_eq!(cfg.focus.mode, FocusMode::Allowlist);
        assert_eq!(cfg.focus.match_policy, MatchPolicy::Any);
        assert_eq!(cfg.focus.idle_pause_ms, 2000);
        assert_eq!(cfg.sound.active, "cherry_blue");
        let pack = cfg.sound.active_pack().expect("active pack");
        assert_eq!(pack.format, PackFormat::Auto);
        assert!((pack.gain - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn default_template_is_valid_toml() {
        let cfg: Config = toml::from_str(default_config_toml()).expect("parse default template");
        assert_eq!(cfg.focus.mode, FocusMode::All);
        assert_eq!(cfg.sound.fallback_strategy, FallbackStrategy::Random);
    }
}
