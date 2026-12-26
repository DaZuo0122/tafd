use tafd_core::{rand_bipolar, FallbackStrategy, Key, SampleSlice, SoundBank, MAX_VOICES};

const I16_TO_F32: f32 = 1.0 / 32768.0;

/// A single playback voice reading mono `i16` PCM slices and expanding to output channels.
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

    /// Mix this mono voice into `output` (interleaved with `out_channels`).
    pub fn mix_into(&mut self, output: &mut [f32], out_channels: usize, bank: &SoundBank) -> bool {
        if !self.active {
            return false;
        }
        let channels = out_channels.max(1);
        let pcm = bank.pcm.as_ref();
        let slice_start = self.slice.offset;
        let slice_end = slice_start + self.slice.len;
        if slice_end > pcm.len() || self.slice.len == 0 {
            self.active = false;
            return false;
        }

        // Fuse i16->f32 normalization with per-voice gain once outside the hot loop.
        let scale = self.gain * I16_TO_F32;
        let out_frames = output.len() / channels;

        // Fast integer-step path when pitch rate == 1.0.
        if (self.step - 1.0).abs() < 1e-5 {
            let cur_frame = self.frame_pos as usize;
            let remaining = self.slice.len.saturating_sub(cur_frame);
            if remaining == 0 {
                self.active = false;
                return false;
            }
            let to_mix = remaining.min(out_frames);
            let src = &pcm[slice_start + cur_frame..slice_start + cur_frame + to_mix];

            match channels {
                1 => {
                    for (out, &s) in output[..to_mix].iter_mut().zip(src.iter()) {
                        *out += s as f32 * scale;
                    }
                }
                2 => {
                    for (pair, &s) in output[..to_mix * 2].chunks_exact_mut(2).zip(src.iter()) {
                        let v = s as f32 * scale;
                        pair[0] += v;
                        pair[1] += v;
                    }
                }
                ch => {
                    for (frame, &s) in output[..to_mix * ch].chunks_exact_mut(ch).zip(src.iter()) {
                        let v = s as f32 * scale;
                        for dst in frame.iter_mut() {
                            *dst += v;
                        }
                    }
                }
            }

            let next_frame = cur_frame + to_mix;
            self.frame_pos = next_frame as f32;
            if next_frame >= self.slice.len {
                self.active = false;
                return false;
            }
            return true;
        }

        // Linear-interpolated fractional pitch path for organic pitch jitter.
        let last_frame = self.slice.len - 1;
        let slice_pcm = &pcm[slice_start..slice_end];

        match channels {
            1 => {
                for out in output.iter_mut().take(out_frames) {
                    let fpos = self.frame_pos;
                    let idx0 = fpos as usize;
                    if idx0 >= self.slice.len {
                        self.active = false;
                        return false;
                    }
                    let idx1 = (idx0 + 1).min(last_frame);
                    let frac = fpos - idx0 as f32;
                    let s0 = slice_pcm[idx0] as f32;
                    let s1 = slice_pcm[idx1] as f32;
                    *out += (s0 + (s1 - s0) * frac) * scale;
                    self.frame_pos += self.step;
                }
            }
            2 => {
                for pair in output.chunks_exact_mut(2).take(out_frames) {
                    let fpos = self.frame_pos;
                    let idx0 = fpos as usize;
                    if idx0 >= self.slice.len {
                        self.active = false;
                        return false;
                    }
                    let idx1 = (idx0 + 1).min(last_frame);
                    let frac = fpos - idx0 as f32;
                    let s0 = slice_pcm[idx0] as f32;
                    let s1 = slice_pcm[idx1] as f32;
                    let v = (s0 + (s1 - s0) * frac) * scale;
                    pair[0] += v;
                    pair[1] += v;
                    self.frame_pos += self.step;
                }
            }
            ch => {
                for frame in output.chunks_exact_mut(ch).take(out_frames) {
                    let fpos = self.frame_pos;
                    let idx0 = fpos as usize;
                    if idx0 >= self.slice.len {
                        self.active = false;
                        return false;
                    }
                    let idx1 = (idx0 + 1).min(last_frame);
                    let frac = fpos - idx0 as f32;
                    let s0 = slice_pcm[idx0] as f32;
                    let s1 = slice_pcm[idx1] as f32;
                    let v = (s0 + (s1 - s0) * frac) * scale;
                    for dst in frame.iter_mut() {
                        *dst += v;
                    }
                    self.frame_pos += self.step;
                }
            }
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

    pub fn reset_voices(&mut self) {
        for v in &mut self.voices {
            v.reset();
        }
    }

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

    #[inline]
    pub fn trigger_slice(&mut self, slice: SampleSlice) {
        let voice_idx = self.next_voice % self.active_voice_count;
        self.next_voice = (self.next_voice + 1) % self.active_voice_count;
        self.voices[voice_idx].trigger(slice, 1.0, 1.0);
    }

    pub fn render(&mut self, output: &mut [f32], out_channels: usize, bank: &SoundBank) {
        output.fill(0.0);

        if bank.is_empty() {
            return;
        }

        for voice in &mut self.voices[..self.active_voice_count] {
            voice.mix_into(output, out_channels, bank);
        }

        let gain = self.master_gain * bank.pack_gain;
        for s in output.iter_mut() {
            *s = (*s * gain).clamp(-1.0, 1.0);
        }
    }
}
