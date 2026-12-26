//! Fair microbenchmark comparing the old mixer vs the new contiguous SoundBank mixer.
//! Usage: cargo run --example bench_mixer --release -p tafd-audio

use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;
use tafd_audio::mixer::Mixer as NewMixer;
use tafd_core::{f32_to_i16, SampleSlice, SoundBank, KEY_COUNT, MAX_VOICES};

const BUFFER_SIZE: usize = 128;
const SAMPLE_RATE: usize = 48_000;
const SAMPLE_FRAMES: usize = SAMPLE_RATE * 2;
const RENDER_ITERS: u64 = 500_000;
const TRIGGER_ITERS: u64 = 10_000_000;

fn make_sound_bank(count: usize) -> SoundBank {
    let mut pcm = Vec::with_capacity(count * SAMPLE_FRAMES);
    let mut slices = Vec::with_capacity(count);
    for i in 0..count {
        let offset = pcm.len();
        for n in 0..SAMPLE_FRAMES {
            pcm.push(f32_to_i16(
                ((n as f32 + i as f32) * 440.0 / SAMPLE_RATE as f32).sin() * 0.5,
            ));
        }
        slices.push(SampleSlice::new(offset, SAMPLE_FRAMES));
    }
    SoundBank {
        pcm: Arc::from(pcm.into_boxed_slice()),
        key_lut: [None; KEY_COUNT],
        fallback_pool: slices,
        pack_gain: 1.0,
    }
}

#[derive(Debug, Clone)]
struct OldSample {
    data: Arc<Vec<f32>>,
}

impl OldSample {
    fn new(data: Vec<f32>) -> Self {
        Self {
            data: Arc::new(data),
        }
    }
}

struct OldVoice {
    sample: Option<Arc<OldSample>>,
    frame_pos: usize,
    active: bool,
    gain: f32,
}

impl OldVoice {
    const fn new() -> Self {
        Self {
            sample: None,
            frame_pos: 0,
            active: false,
            gain: 1.0,
        }
    }

    fn trigger(&mut self, sample: Arc<OldSample>, gain: f32) {
        self.sample = Some(sample);
        self.frame_pos = 0;
        self.gain = gain;
        self.active = true;
    }

    fn mix_into(&mut self, output: &mut [f32]) -> bool {
        if !self.active {
            return false;
        }
        let Some(ref sample) = self.sample else {
            self.active = false;
            return false;
        };
        let data = &sample.data;
        let len = data.len();
        let gain = self.gain;
        for frame in output.iter_mut() {
            if self.frame_pos >= len {
                self.active = false;
                return false;
            }
            *frame += data[self.frame_pos] * gain;
            self.frame_pos += 1;
        }
        true
    }
}

struct OldMixer {
    voices: [OldVoice; MAX_VOICES],
    next_voice: usize,
    master_gain: f32,
    active_voice_count: usize,
}

impl OldMixer {
    fn new(master_gain: f32, active_voice_count: usize) -> Self {
        let count = active_voice_count.clamp(1, MAX_VOICES);
        Self {
            voices: std::array::from_fn(|_| OldVoice::new()),
            next_voice: 0,
            master_gain,
            active_voice_count: count,
        }
    }

    fn trigger(&mut self, sample: Arc<OldSample>) {
        let idx = self.next_voice % self.active_voice_count;
        self.next_voice = (self.next_voice + 1) % self.active_voice_count;
        self.voices[idx].trigger(sample, 1.0);
    }

    fn render(&mut self, output: &mut [f32]) {
        output.fill(0.0);
        for voice in &mut self.voices[..self.active_voice_count] {
            voice.mix_into(output);
        }
        let gain = self.master_gain;
        for s in output.iter_mut() {
            *s = (*s * gain).clamp(-1.0, 1.0);
        }
    }
}

fn main() {
    let old_data: Vec<f32> = (0..SAMPLE_FRAMES)
        .map(|n| (n as f32 * 440.0 / SAMPLE_RATE as f32).sin() * 0.5)
        .collect();
    let old_sample = Arc::new(OldSample::new(old_data));
    let bank = make_sound_bank(8);

    let mut old_mixer = OldMixer::new(0.8, 8);
    let mut new_mixer = NewMixer::new(0.8, 8);
    let mut output = vec![0f32; BUFFER_SIZE];

    let t0 = Instant::now();
    for _ in 0..TRIGGER_ITERS {
        black_box(&mut old_mixer).trigger(black_box(old_sample.clone()));
    }
    println!(
        "OLD trigger: {:.2} ns",
        t0.elapsed().as_nanos() as f64 / TRIGGER_ITERS as f64
    );

    let slice0 = bank.fallback_pool[0];
    let t1 = Instant::now();
    for _ in 0..TRIGGER_ITERS {
        black_box(&mut new_mixer).trigger_slice(black_box(slice0));
    }
    println!(
        "NEW trigger: {:.2} ns",
        t1.elapsed().as_nanos() as f64 / TRIGGER_ITERS as f64
    );

    let t2 = Instant::now();
    for i in 0..RENDER_ITERS {
        if i % 100 == 0 {
            old_mixer.trigger(old_sample.clone());
        }
        old_mixer.render(black_box(&mut output));
    }
    println!(
        "OLD 8v render: {:.1} ns",
        t2.elapsed().as_nanos() as f64 / RENDER_ITERS as f64
    );

    let mut stereo_out = vec![0f32; BUFFER_SIZE * 2];
    let t3 = Instant::now();
    for i in 0..RENDER_ITERS {
        if i % 100 == 0 {
            new_mixer.trigger_slice(bank.fallback_pool[(i as usize) % bank.fallback_pool.len()]);
        }
        new_mixer.render(black_box(&mut output), 1, black_box(&bank));
    }
    println!(
        "NEW 8v mono i16->f32 render:   {:.1} ns",
        t3.elapsed().as_nanos() as f64 / RENDER_ITERS as f64
    );

    let t4 = Instant::now();
    for i in 0..RENDER_ITERS {
        if i % 100 == 0 {
            new_mixer.trigger_slice(bank.fallback_pool[(i as usize) % bank.fallback_pool.len()]);
        }
        new_mixer.render(black_box(&mut stereo_out), 2, black_box(&bank));
    }
    println!(
        "NEW 8v stereo i16->f32 render: {:.1} ns",
        t4.elapsed().as_nanos() as f64 / RENDER_ITERS as f64
    );
}
