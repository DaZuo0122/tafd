use clap::Parser;
use directories::ProjectDirs;
use log::info;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};
use tafd_audio::{load_sound_bank, load_wav_dir_default, AudioEngine, StreamFormat};
use tafd_core::{
    default_config_toml, Config, FocusMode, FocusRule, PackEntry, PackFormat, Result, SoundBank,
    TafdError, FOCUSED, MAX_VOICES,
};
use tafd_focus::create as create_focus_backend;
use tafd_input::create as create_input_backend;

#[derive(Parser, Debug)]
#[command(name = "tafd")]
#[command(about = "Typewriter Acoustic Feedback Daemon")]
struct Cli {
    /// Path to config file
    #[arg(short, long, value_name = "FILE")]
    config: Option<PathBuf>,

    /// Active pack name defined under [sound.packs.<NAME>] (or "none" to mute)
    #[arg(short, long, value_name = "NAME")]
    pack: Option<String>,

    /// Direct path to a sound pack directory (WAV directory or Klicky pack)
    #[arg(long, value_name = "DIR")]
    sound_pack: Option<PathBuf>,

    /// Preferred audio device name
    #[arg(long, value_name = "NAME")]
    device: Option<String>,

    /// Master volume multiplier (1.0 = 100%)
    #[arg(long, value_name = "MULTIPLIER")]
    #[arg(alias = "volume")]
    gain: Option<f32>,

    /// Disable repeat suppression
    #[arg(long)]
    no_repeat_suppress: bool,

    /// Disable config.toml hot-reload watching
    #[arg(long)]
    no_watch: bool,

    /// Enable verbose logging
    #[arg(short, long)]
    verbose: bool,
}

fn main() {
    if let Err(e) = run() {
        log::error!("Fatal error: {e}");
        eprintln!("Fatal error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();

    let mut builder = env_logger::Builder::from_default_env();
    if cli.verbose {
        builder.filter_level(log::LevelFilter::Debug);
    } else {
        builder.filter_level(log::LevelFilter::Info);
    }
    builder.init();

    info!("TAFD starting up");

    let config_path = resolve_config_path(&cli)?;
    let mut config = load_and_apply_cli(&config_path, &cli)?;
    let mut last_mtime = file_mtime(&config_path);

    // Resolve output stream format once so sound banks convert directly to device format.
    let stream_fmt = AudioEngine::resolve_format(&config.audio)?;
    info!(
        "Negotiated audio format: {} Hz, {} ch",
        stream_fmt.sample_rate, stream_fmt.channels
    );

    let initial_bank = Arc::new(resolve_initial_bank(&config, &cli, stream_fmt)?);
    let audio = AudioEngine::new(
        &config.audio,
        &config.sound,
        config.input.play_on_release,
        initial_bank,
    )?;
    info!("Audio engine started");

    // Setup shared shutdown signal
    let shutdown = Arc::new(AtomicBool::new(false));
    let shutdown_ctrlc = shutdown.clone();
    ctrlc::set_handler(move || {
        info!("Shutdown signal received");
        shutdown_ctrlc.store(true, Ordering::Relaxed);
    })
    .map_err(|e| TafdError::Io(std::io::Error::new(std::io::ErrorKind::Other, e)))?;

    // Start focus monitor thread (no thread overhead when mode == "all")
    let shared_rule = Arc::new(RwLock::new(FocusRule::from_config(&config.focus)));
    let mut focus_handle: Option<JoinHandle<()>> =
        maybe_spawn_focus_thread(config.focus.mode, shared_rule.clone(), shutdown.clone())?;

    // Start input thread
    let input_backend = create_input_backend(&config.input)?;
    let shutdown_input = shutdown.clone();
    let input_handle = std::thread::spawn(move || {
        if let Err(e) = input_backend.run(&shutdown_input) {
            log::error!("Input thread error: {e}");
        }
    });

    info!("TAFD running. Press Ctrl+C to exit.");

    let mut unfocused_since: Option<Instant> = None;

    while !shutdown.load(Ordering::Relaxed) {
        if audio.is_shutdown() {
            log::error!("Audio stream shut down unexpectedly");
            shutdown.store(true, Ordering::Relaxed);
            break;
        }

        // Reconcile any missed OS foreground transition (~50ns no-op when unchanged).
        if config.focus.mode != FocusMode::All {
            tafd_focus::sync_if_changed();
        }

        // Free any retired sound banks off the real-time audio thread.
        audio.drain_retired();

        // Idle auto-pause when focus leaves target windows.
        let idle_ms = config.focus.idle_pause_ms;
        if FOCUSED.load(Ordering::Relaxed) {
            unfocused_since = None;
            if audio.is_paused() {
                audio.resume();
            }
        } else if idle_ms > 0 {
            let since = unfocused_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= Duration::from_millis(idle_ms) && !audio.is_paused() {
                audio.pause();
            }
        }

        // Lightweight mtime-based config hot-reload.
        if config.runtime.watch_config && !cli.no_watch {
            let current_mtime = file_mtime(&config_path);
            if current_mtime != last_mtime {
                last_mtime = current_mtime;
                reload_config(
                    &config_path,
                    &cli,
                    &mut config,
                    &audio,
                    &shared_rule,
                    &mut focus_handle,
                    &shutdown,
                );
            }
        }

        std::thread::sleep(Duration::from_millis(100));
    }

    // Graceful shutdown
    shutdown.store(true, Ordering::Relaxed);
    tafd_focus::wake_focus_thread();
    #[cfg(windows)]
    tafd_input::win32::wake_input_thread();

    if let Some(h) = focus_handle {
        if h.join().is_err() {
            log::warn!("Focus thread panicked or failed to join");
        }
    }
    if input_handle.join().is_err() {
        log::warn!("Input thread panicked or failed to join");
    }

    info!("TAFD shut down gracefully");
    Ok(())
}

fn maybe_spawn_focus_thread(
    mode: FocusMode,
    rule: Arc<RwLock<FocusRule>>,
    shutdown: Arc<AtomicBool>,
) -> Result<Option<JoinHandle<()>>> {
    if mode == FocusMode::All {
        FOCUSED.store(true, Ordering::Relaxed);
        return Ok(None);
    }

    let backend = create_focus_backend(mode)?;
    let handle = std::thread::spawn(move || {
        if let Err(e) = backend.run(rule, &shutdown) {
            log::error!("Focus monitor thread error: {e}");
            FOCUSED.store(true, Ordering::Relaxed);
        }
    });
    Ok(Some(handle))
}

fn reload_config(
    config_path: &Path,
    cli: &Cli,
    current: &mut Config,
    audio: &AudioEngine,
    shared_rule: &Arc<RwLock<FocusRule>>,
    focus_handle: &mut Option<JoinHandle<()>>,
    shutdown: &Arc<AtomicBool>,
) {
    let next = match load_and_apply_cli(config_path, cli) {
        Ok(cfg) => cfg,
        Err(e) => {
            log::warn!("Config reload ignored (parse error): {e}");
            return;
        }
    };

    // 1. Live input flags
    if next.input != current.input {
        tafd_input::update_config(&next.input);
        info!("Reloaded [input] settings");
    }

    // 2. Live focus rules
    if next.focus != current.focus {
        if let Ok(mut guard) = shared_rule.write() {
            *guard = FocusRule::from_config(&next.focus);
        }
        if next.focus.mode == FocusMode::All {
            FOCUSED.store(true, Ordering::Relaxed);
            audio.resume();
        } else if focus_handle.is_none() {
            match maybe_spawn_focus_thread(next.focus.mode, shared_rule.clone(), shutdown.clone()) {
                Ok(h) => *focus_handle = h,
                Err(e) => log::warn!("Failed to start focus monitor on reload: {e}"),
            }
        }
        tafd_focus::notify_rule_updated();
        info!("Reloaded [focus] rules (mode={:?})", next.focus.mode);
    }

    // 3. Live sound bank swap if active pack or its entry changed
    let pack_changed =
        next.sound.active != current.sound.active || next.sound.active_pack() != current.sound.active_pack();
    if pack_changed && cli.sound_pack.is_none() {
        match resolve_initial_bank(&next, cli, audio.format()) {
            Ok(bank) => {
                audio.swap_sound_bank(Arc::new(bank));
                info!("Hot-swapped active sound pack -> '{}'", next.sound.active);
            }
            Err(e) => {
                log::warn!("Failed to load sound pack '{}' on reload: {e}", next.sound.active);
            }
        }
    }

    // 4. Live mix parameters
    audio.update_mix(&next.audio, &next.sound, next.input.play_on_release);

    *current = next;
}

fn resolve_config_path(cli: &Cli) -> Result<PathBuf> {
    if let Some(ref path) = cli.config {
        return Ok(path.clone());
    }
    let dirs = ProjectDirs::from("", "tafd", "tafd")
        .ok_or_else(|| TafdError::Config("Could not determine platform config directory".into()))?;
    let config_dir = dirs.config_dir();
    std::fs::create_dir_all(config_dir)?;
    let config_path = config_dir.join("config.toml");
    if !config_path.exists() {
        std::fs::write(&config_path, default_config_toml())?;
        info!("Wrote default config to {}", config_path.display());
    }
    Ok(config_path)
}

fn load_and_apply_cli(config_path: &Path, cli: &Cli) -> Result<Config> {
    let mut config = if config_path.exists() {
        let contents = std::fs::read_to_string(config_path).map_err(|e| {
            TafdError::Config(format!("Failed to read {}: {e}", config_path.display()))
        })?;
        toml::from_str::<Config>(&contents).map_err(|e| {
            TafdError::Config(format!("Failed to parse {}: {e}", config_path.display()))
        })?
    } else {
        Config::default()
    };

    if let Some(ref device) = cli.device {
        config.audio.preferred_device = Some(device.clone());
    }
    if let Some(gain) = cli.gain {
        config.audio.master_gain = gain;
    }
    if cli.no_repeat_suppress {
        config.input.suppress_repeat = false;
    }
    if let Some(ref pack_name) = cli.pack {
        config.sound.active = pack_name.clone();
    }
    config.audio.voice_count = config.audio.voice_count.clamp(1, MAX_VOICES);

    Ok(config)
}

fn resolve_initial_bank(config: &Config, cli: &Cli, fmt: StreamFormat) -> Result<SoundBank> {
    if let Some(ref dir) = cli.sound_pack {
        info!("Loading sound pack from CLI path: {}", dir.display());
        let entry = PackEntry {
            path: dir.clone(),
            format: PackFormat::Auto,
            gain: 1.0,
            key_overrides: Default::default(),
        };
        return load_sound_bank(&entry, fmt.sample_rate);
    }

    if config.sound.is_muted() {
        info!("Active sound pack is muted ('none')");
        return Ok(SoundBank::empty());
    }

    if let Some(entry) = config.sound.active_pack() {
        info!(
            "Loading configured sound pack '{}' from {}",
            config.sound.active,
            entry.path.display()
        );
        return load_sound_bank(entry, fmt.sample_rate);
    }

    if !config.sound.active.is_empty() {
        return Err(TafdError::Config(format!(
            "Active sound pack '{}' not found under [sound.packs]",
            config.sound.active
        )));
    }

    // Fallback to bundled `assets/sounds` beside executable
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("assets/sounds")))
        .filter(|p| p.is_dir());

    if let Some(dir) = bundled {
        info!("Using bundled sound pack: {}", dir.display());
        return load_wav_dir_default(&dir, fmt.sample_rate);
    }

    log::warn!("No active sound pack configured and no bundled assets found; starting muted");
    Ok(SoundBank::empty())
}

fn file_mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok().and_then(|m| m.modified().ok())
}
