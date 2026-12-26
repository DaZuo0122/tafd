use tafd_core::{rand_bipolar, FallbackStrategy, Key, SampleSlice, SoundBank, MAX_VOICES};

/// A single playback voice operating on a zero-copy `SampleSlice` inside `SoundBank::pcm`.
pub struct Voice {
    slice: SampleSlice,
    frame_pos: f32,
    step: f32,
    active: bool,
    gain: f32,
}

impl Voice {
    pub const fn new() -> Self {
        Self {
            slice: SampleSlice::new(0, 0),
            frame_pos: 0.0,
            step: 1.0,
            active: false,
            gain: 1.0,
        }
    }

    #[inline]
    pub fn trigger(&mut self, slice: SampleSlice, gain: f32, pitch_rate: f32) {
        self.slice = slice;
        self.frame_pos = 0.0;
        self.step = pitch_rate.clamp(0.5, 2.0);
        self.gain = gain;
        self.active = !slice.is_empty();
    }

    #[inline]
    pub fn reset(&mut self) {
        self.active = false;
        self.frame_pos = 0.0;
    }

    #[inline]
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Mix this voice into `output` (interleaved with `bank.channels`). Returns true if still active.
    pub fn mix_into(&mut self, output: &mut [f32], bank: &SoundBank) -> bool {
        if !self.active {
            return false;
        }
        let channels = bank.channels.max(1);
        let pcm = bank.pcm.as_ref();
        let slice_start_sample = self.slice.offset * channels;
        let slice_end_sample = (self.slice.offset + self.slice.len) * channels;
        if slice_end_sample > pcm.len() || self.slice.len == 0 {
            self.active = false;
            return false;
        }

        let gain = self.gain;

        // Fast integer-step path when no pitch jitter is active.
        if (self.step - 1.0).abs() < 1e-5 {
            let cur_frame = self.frame_pos as usize;
            let remaining_frames = self.slice.len.saturating_sub(cur_frame);
            if remaining_frames == 0 {
                self.active = false;
                return false;
            }
            let out_frames = output.len() / channels;
            let to_mix_frames = remaining_frames.min(out_frames);
            let to_mix_samples = to_mix_frames * channels;
            let src_start = slice_start_sample + cur_frame * channels;
            let src = &pcm[src_start..src_start + to_mix_samples];

            for (out, &s) in output[..to_mix_samples].iter_mut().zip(src.iter()) {
                *out += s * gain;
            }

            let next_frame = cur_frame + to_mix_frames;
            self.frame_pos = next_frame as f32;
            if next_frame >= self.slice.len {
                self.active = false;
                return false;
            }
            return true;
        }

        // Linear-interpolated fractional pitch path for organic pitch jitter.
        let out_frames = output.len() / channels;
        let last_frame = self.slice.len - 1;
        for out_frame in 0..out_frames {
            let fpos = self.frame_pos;
            let idx0 = fpos as usize;
            if idx0 >= self.slice.len {
                self.active = false;
                return false;
            }
            let idx1 = (idx0 + 1).min(last_frame);
            let frac = fpos - idx0 as f32;
            let s0_base = slice_start_sample + idx0 * channels;
            let s1_base = slice_start_sample + idx1 * channels;
            let out_base = out_frame * channels;

            for ch in 0..channels {
                let s0 = pcm[s0_base + ch];
                let s1 = pcm[s1_base + ch];
                let interp = s0 + (s1 - s0) * frac;
                output[out_base + ch] += interp * gain;
            }

            self.frame_pos += self.step;
        }

        if self.frame_pos as usize >= self.slice.len {
            self.active = false;
            return false;
        }
        true
    }
}

/// Fixed-size voice stealer mixer. Zero heap allocations during playback.
pub struct Mixer {
    voices: [Voice; MAX_VOICES],
    next_voice: usize,
    master_gain: f32,
    active_voice_count: usize,
    fallback_strategy: FallbackStrategy,
    pitch_jitter: f32,
    gain_jitter: f32,
    rng_state: u64,
    seq_cursor: usize,
    last_fallback: usize,
}

impl Mixer {
    pub fn new(master_gain: f32, active_voice_count: usize) -> Self {
        let count = active_voice_count.clamp(1, MAX_VOICES);
        Self {
            voices: std::array::from_fn(|_| Voice::new()),
            next_voice: 0,
            master_gain,
            active_voice_count: count,
            fallback_strategy: FallbackStrategy::Random,
            pitch_jitter: 0.0,
            gain_jitter: 0.0,
            rng_state: 0xD1B5_4A32_D192_ED03,
            seq_cursor: 0,
            last_fallback: usize::MAX,
        }
    }

    pub fn configure_sound(
        &mut self,
        master_gain: f32,
        fallback_strategy: FallbackStrategy,
        pitch_jitter: f32,
        gain_jitter: f32,
    ) {
        self.master_gain = master_gain.max(0.0);
        self.fallback_strategy = fallback_strategy;
        self.pitch_jitter = pitch_jitter.clamp(0.0, 0.5);
        self.gain_jitter = gain_jitter.clamp(0.0, 0.5);
    }

    /// Silence all voices (used when swapping sound banks).
    pub fn reset_voices(&mut self) {
        for v in &mut self.voices {
            v.reset();
        }
    }

    /// Resolve a `Key` through `bank` and trigger the next voice (round-robin steal).
    #[inline]
    pub fn trigger_key(&mut self, key: Key, bank: &SoundBank) {
        let Some(slice) = bank.resolve(
            key,
            self.fallback_strategy,
            &mut self.rng_state,
            &mut self.seq_cursor,
            &mut self.last_fallback,
        ) else {
            return;
        };

        let pitch = if self.pitch_jitter > 0.0 {
            1.0 + rand_bipolar(&mut self.rng_state) * self.pitch_jitter
        } else {
            1.0
        };
        let gain = if self.gain_jitter > 0.0 {
            (1.0 + rand_bipolar(&mut self.rng_state) * self.gain_jitter).max(0.1)
        } else {
            1.0
        };

        let voice_idx = self.next_voice % self.active_voice_count;
        self.next_voice = (self.next_voice + 1) % self.active_voice_count;
        self.voices[voice_idx].trigger(slice, gain, pitch);
    }

    /// Direct slice trigger (useful for tests & microbenchmarks).
    #[inline]
    pub fn trigger_slice(&mut self, slice: SampleSlice) {
        let voice_idx = self.next_voice % self.active_voice_count;
        self.next_voice = (self.next_voice + 1) % self.active_voice_count;
        self.voices[voice_idx].trigger(slice, 1.0, 1.0);
    }

    /// Render mixed audio into `output`.
    pub fn render(&mut self, output: &mut [f32], bank: &SoundBank) {
        output.fill(0.0);

        if bank.is_empty() {
            return;
        }

        for voice in &mut self.voices[..self.active_voice_count] {
            voice.mix_into(output, bank);
        }

        let gain = self.master_gain * bank.pack_gain;
        for s in output.iter_mut() {
            *s = (*s * gain).clamp(-1.0, 1.0);
        }
    }
}
