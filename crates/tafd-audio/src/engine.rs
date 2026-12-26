use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, SampleRate, StreamConfig};
use crossbeam::queue::ArrayQueue;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tafd_core::{
    AudioConfig, FallbackStrategy, Result, SoundBank, SoundConfig, TafdError, INPUT_QUEUE,
    MAX_VOICES,
};

use crate::mixer::Mixer;

/// Negotiated audio stream format (used so loaders convert packs once to exact output format).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

enum AudioCommand {
    SwapBank(Arc<SoundBank>),
    UpdateMix {
        master_gain: f32,
        fallback_strategy: FallbackStrategy,
        pitch_jitter: f32,
        gain_jitter: f32,
    },
    SetPlayOnRelease(bool),
}

pub struct AudioEngine {
    stream: cpal::Stream,
    format: StreamFormat,
    shutdown: Arc<AtomicBool>,
    paused: AtomicBool,
    cmd_queue: Arc<ArrayQueue<AudioCommand>>,
    retire_queue: Arc<ArrayQueue<Arc<SoundBank>>>,
}

impl AudioEngine {
    /// Inspect the selected output device and return its negotiated `(sample_rate, channels)`.
    pub fn resolve_format(config: &AudioConfig) -> Result<StreamFormat> {
        let host = cpal::default_host();
        let device = Self::select_device(&host, config.preferred_device.as_deref())?;
        let (stream_config, _) = Self::negotiate_stream_config(&device, config)?;
        Ok(StreamFormat {
            sample_rate: stream_config.sample_rate.0,
            channels: stream_config.channels,
        })
    }

    pub fn new(
        audio_cfg: &AudioConfig,
        sound_cfg: &SoundConfig,
        play_on_release: bool,
        initial_bank: Arc<SoundBank>,
    ) -> Result<Self> {
        let host = cpal::default_host();
        let device = Self::select_device(&host, audio_cfg.preferred_device.as_deref())?;

        log::info!(
            "Using audio device: {}",
            device.name().unwrap_or_else(|_| "unknown".into())
        );

        let (stream_config, fallback_config) = Self::negotiate_stream_config(&device, audio_cfg)?;
        let format = StreamFormat {
            sample_rate: stream_config.sample_rate.0,
            channels: stream_config.channels,
        };

        let shutdown = Arc::new(AtomicBool::new(false));
        let cmd_queue = Arc::new(ArrayQueue::new(16));
        let retire_queue = Arc::new(ArrayQueue::new(16));

        let out_channels = format.channels as usize;
        let build_cb = |bank: Arc<SoundBank>,
                        cmd_q: Arc<ArrayQueue<AudioCommand>>,
                        ret_q: Arc<ArrayQueue<Arc<SoundBank>>>| {
            let mut active_bank = bank;
            let mut mixer = Mixer::new(
                audio_cfg.master_gain,
                audio_cfg.voice_count.clamp(1, MAX_VOICES),
            );
            mixer.configure_sound(
                audio_cfg.master_gain,
                sound_cfg.fallback_strategy,
                sound_cfg.pitch_jitter,
                sound_cfg.gain_jitter,
            );
            let mut on_release = play_on_release;

            move |data: &mut [f32], _info: &cpal::OutputCallbackInfo| {
                #[cfg(windows)]
                unsafe {
                    use windows::Win32::System::Threading::{
                        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
                    };
                    static PRIORITY_SET: AtomicBool = AtomicBool::new(false);
                    if !PRIORITY_SET.load(Ordering::Relaxed) {
                        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
                        PRIORITY_SET.store(true, Ordering::Relaxed);
                    }
                }

                // Drain control commands without locking or freeing on the RT audio thread.
                while let Some(cmd) = cmd_q.pop() {
                    match cmd {
                        AudioCommand::SwapBank(new_bank) => {
                            mixer.reset_voices();
                            let old = std::mem::replace(&mut active_bank, new_bank);
                            // Defer drop of previous bank to the watchdog thread.
                            let _ = ret_q.push(old);
                        }
                        AudioCommand::UpdateMix {
                            master_gain,
                            fallback_strategy,
                            pitch_jitter,
                            gain_jitter,
                        } => {
                            mixer.configure_sound(
                                master_gain,
                                fallback_strategy,
                                pitch_jitter,
                                gain_jitter,
                            );
                        }
                        AudioCommand::SetPlayOnRelease(enabled) => {
                            on_release = enabled;
                        }
                    }
                }

                while let Some(ev) = INPUT_QUEUE.pop() {
                    if ev.pressed || on_release {
                        mixer.trigger_key(ev.key, &active_bank);
                    }
                }

                mixer.render(data, out_channels, &active_bank);
            }
        };

        let err_shutdown_1 = shutdown.clone();
        let err_shutdown_2 = shutdown.clone();

        let cb1 = build_cb(initial_bank.clone(), cmd_queue.clone(), retire_queue.clone());
        let cb2 = build_cb(initial_bank, cmd_queue.clone(), retire_queue.clone());

        let stream = device
            .build_output_stream(
                &stream_config,
                cb1,
                move |err| {
                    log::error!("Audio stream error: {}", err);
                    err_shutdown_1.store(true, Ordering::Relaxed);
                },
                None,
            )
            .or_else(|e| {
                if let Some(ref fb_config) = fallback_config {
                    log::warn!(
                        "Requested buffer size rejected ({}), retrying with device default",
                        e
                    );
                    device.build_output_stream(
                        fb_config,
                        cb2,
                        move |err| {
                            log::error!("Audio stream error: {}", err);
                            err_shutdown_2.store(true, Ordering::Relaxed);
                        },
                        None,
                    )
                } else {
                    Err(e)
                }
            })
            .map_err(|e| TafdError::AudioEngine(e.to_string()))?;

        stream
            .play()
            .map_err(|e| TafdError::AudioEngine(e.to_string()))?;

        Ok(Self {
            stream,
            format,
            shutdown,
            paused: AtomicBool::new(false),
            cmd_queue,
            retire_queue,
        })
    }

    pub fn format(&self) -> StreamFormat {
        self.format
    }

    pub fn is_shutdown(&self) -> bool {
        self.shutdown.load(Ordering::Relaxed)
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    /// Pause the underlying OS audio stream when idle outside focused windows.
    pub fn pause(&self) {
        if !self.paused.swap(true, Ordering::AcqRel) {
            if let Err(e) = self.stream.pause() {
                log::warn!("Failed to pause audio stream: {e}");
                self.paused.store(false, Ordering::Release);
            } else {
                log::debug!("Audio stream paused (idle)");
            }
        }
    }

    /// Resume the underlying OS audio stream immediately when focus returns.
    pub fn resume(&self) {
        if self.paused.swap(false, Ordering::AcqRel) {
            if let Err(e) = self.stream.play() {
                log::warn!("Failed to resume audio stream: {e}");
                self.paused.store(true, Ordering::Release);
            } else {
                log::debug!("Audio stream resumed");
            }
        }
    }

    /// Atomically swap the active `SoundBank` without locking the real-time audio callback.
    pub fn swap_sound_bank(&self, bank: Arc<SoundBank>) {
        self.drain_retired();
        let _ = self.cmd_queue.push(AudioCommand::SwapBank(bank));
    }

    /// Update live mixing parameters without restarting the audio stream.
    pub fn update_mix(&self, audio_cfg: &AudioConfig, sound_cfg: &SoundConfig, play_on_release: bool) {
        let _ = self.cmd_queue.push(AudioCommand::UpdateMix {
            master_gain: audio_cfg.master_gain,
            fallback_strategy: sound_cfg.fallback_strategy,
            pitch_jitter: sound_cfg.pitch_jitter,
            gain_jitter: sound_cfg.gain_jitter,
        });
        let _ = self.cmd_queue.push(AudioCommand::SetPlayOnRelease(play_on_release));
    }

    /// Drop any retired `SoundBank`s on the non-RT watchdog thread.
    pub fn drain_retired(&self) {
        while let Some(_old) = self.retire_queue.pop() {}
    }

    fn negotiate_stream_config(
        device: &cpal::Device,
        config: &AudioConfig,
    ) -> Result<(StreamConfig, Option<StreamConfig>)> {
        let default_config = device
            .default_output_config()
            .map_err(|e| TafdError::AudioEngine(e.to_string()))?;

        let requested_sample_rate = config.sample_rate;
        let requested_buffer_size = config.buffer_size;

        let (sample_rate, buffer_size) = match device.supported_output_configs() {
            Ok(mut configs) => {
                let mut sample_rate_ok = requested_sample_rate == 0;
                let mut buffer_size_ok = requested_buffer_size == 0;

                for range in &mut configs {
                    if !sample_rate_ok && requested_sample_rate > 0 {
                        if range.min_sample_rate().0 <= requested_sample_rate
                            && requested_sample_rate <= range.max_sample_rate().0
                        {
                            sample_rate_ok = true;
                        }
                    }
                    if !buffer_size_ok && requested_buffer_size > 0 {
                        match range.buffer_size() {
                            cpal::SupportedBufferSize::Range { min, max } => {
                                if *min <= requested_buffer_size && requested_buffer_size <= *max {
                                    buffer_size_ok = true;
                                }
                            }
                            cpal::SupportedBufferSize::Unknown => {
                                buffer_size_ok = true;
                            }
                        }
                    }
                    if sample_rate_ok && buffer_size_ok {
                        break;
                    }
                }

                let sr = if requested_sample_rate > 0 {
                    if sample_rate_ok {
                        requested_sample_rate
                    } else {
                        let fallback = default_config.sample_rate().0;
                        log::warn!(
                            "Requested sample rate {} Hz unsupported; using {} Hz",
                            requested_sample_rate,
                            fallback
                        );
                        fallback
                    }
                } else {
                    default_config.sample_rate().0
                };

                let bs = if requested_buffer_size > 0 {
                    if buffer_size_ok {
                        BufferSize::Fixed(requested_buffer_size)
                    } else {
                        log::warn!(
                            "Requested buffer size {} unsupported; using device default",
                            requested_buffer_size
                        );
                        BufferSize::Default
                    }
                } else {
                    BufferSize::Default
                };

                (sr, bs)
            }
            Err(e) => {
                let fallback_sr = default_config.sample_rate().0;
                log::warn!(
                    "Failed to query supported output configs ({e}); using device defaults ({fallback_sr} Hz)"
                );
                (fallback_sr, BufferSize::Default)
            }
        };

        let channels = if config.channels > 0 {
            config.channels
        } else {
            default_config.channels()
        };

        let stream_config = StreamConfig {
            channels,
            sample_rate: SampleRate(sample_rate),
            buffer_size,
        };

        let fallback_config = if stream_config.buffer_size != BufferSize::Default {
            Some(StreamConfig {
                channels: stream_config.channels,
                sample_rate: stream_config.sample_rate,
                buffer_size: BufferSize::Default,
            })
        } else {
            None
        };

        Ok((stream_config, fallback_config))
    }

    fn select_device(host: &cpal::Host, preferred: Option<&str>) -> Result<cpal::Device> {
        if let Some(name) = preferred {
            let devices = host
                .output_devices()
                .map_err(|e| TafdError::AudioEngine(e.to_string()))?;
            let name_lower = name.to_lowercase();
            for dev in devices {
                if let Ok(dev_name) = dev.name() {
                    if dev_name.to_lowercase().contains(&name_lower) {
                        return Ok(dev);
                    }
                }
            }
            log::warn!(
                "Preferred device '{}' not found, falling back to default",
                name
            );
        }
        host.default_output_device()
            .ok_or_else(|| TafdError::DeviceNotFound("default output device".into()))
    }
}
