use crate::config::FallbackStrategy;
use crate::key::{Key, KEY_COUNT};
use std::sync::Arc;

/// A zero-copy slice into a `SoundBank`'s contiguous mono `i16` PCM buffer.
/// `offset` and `len` are measured in mono frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampleSlice {
    pub offset: usize,
    pub len: usize,
}

impl SampleSlice {
    pub const fn new(offset: usize, len: usize) -> Self {
        Self { offset, len }
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// Convert a normalized `f32` sample in `[-1.0, 1.0]` to `i16`.
#[inline]
pub fn f32_to_i16(s: f32) -> i16 {
    (s.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

/// Preloaded, compacted mono `i16` PCM sound bank shared lock-free with the real-time audio callback.
#[derive(Debug, Clone)]
pub struct SoundBank {
    /// Contiguous compacted mono `i16` PCM samples for active slices only.
    pub pcm: Arc<[i16]>,
    /// Per-key slice lookup table indexed by `Key::as_index()`.
    pub key_lut: [Option<SampleSlice>; KEY_COUNT],
    /// Pool of slices used when a key has no dedicated mapping in `key_lut`.
    pub fallback_pool: Vec<SampleSlice>,
    /// Per-pack loudness multiplier.
    pub pack_gain: f32,
}

impl SoundBank {
    /// An empty/muted sound bank that plays silence.
    pub fn empty() -> Self {
        Self {
            pcm: Arc::from([] as [i16; 0]),
            key_lut: [None; KEY_COUNT],
            fallback_pool: Vec::new(),
            pack_gain: 1.0,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.pcm.is_empty()
            || (self.fallback_pool.is_empty() && self.key_lut.iter().all(|s| s.is_none()))
    }

    /// Resolve a `SampleSlice` for `key` without heap allocations or locks.
    #[inline]
    pub fn resolve(
        &self,
        key: Key,
        strategy: FallbackStrategy,
        rng_state: &mut u64,
        seq_cursor: &mut usize,
        last_fallback: &mut usize,
    ) -> Option<SampleSlice> {
        let idx = key.as_index();
        if idx < KEY_COUNT {
            if let Some(slice) = self.key_lut[idx] {
                if !slice.is_empty() {
                    return Some(slice);
                }
            }
        }

        let pool_len = self.fallback_pool.len();
        if pool_len == 0 {
            return None;
        }
        if pool_len == 1 {
            return Some(self.fallback_pool[0]);
        }

        let picked = match strategy {
            FallbackStrategy::Random => {
                let mut choice = (xorshift64(rng_state) as usize) % pool_len;
                if choice == *last_fallback {
                    choice = (choice + 1) % pool_len;
                }
                *last_fallback = choice;
                choice
            }
            FallbackStrategy::Sequential => {
                let choice = *seq_cursor % pool_len;
                *seq_cursor = choice + 1;
                choice
            }
            FallbackStrategy::Hash => idx % pool_len,
        };

        Some(self.fallback_pool[picked])
    }
}

/// Fast lock-free PRNG for the real-time audio callback.
#[inline]
pub fn xorshift64(state: &mut u64) -> u64 {
    let mut x = *state;
    if x == 0 {
        x = 0x9E37_79B9_7F4A_7C15;
    }
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

/// Convert a u64 PRNG output to a symmetric float in `[-1.0, 1.0]`.
#[inline]
pub fn rand_bipolar(state: &mut u64) -> f32 {
    let u = (xorshift64(state) >> 40) as f32 * (1.0 / ((1u32 << 24) as f32));
    u * 2.0 - 1.0
}
