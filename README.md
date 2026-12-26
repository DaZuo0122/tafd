# TAFD — Typewriter Acoustic Feedback Daemon

TAFD is a cross-platform background daemon that gives your keyboard tactile mechanical or typewriter acoustics. It captures key presses through native OS APIs and mixes preloaded PCM slices inside a lock-free, real-time audio callback.

## Features

- **Low memory & CPU footprint** — Contiguous preloaded PCM `SoundBank`, zero heap allocation on the audio thread, and automatic audio stream pause when focus leaves target windows.
- **Configurable window focus filtering** — Run globally (`all`), restrict to specific apps (`allowlist`), or mute specific apps (`denylist`) by process name and/or window title.
- **Multi-format sound packs** — Supports both plain WAV directories and Klicky / KeyEcho single-file OGG slice packs (`sound.ogg` + `config.json`), with per-pack gain and semantic per-key overrides.
- **Organic playback** — Lock-free polyphonic voice-stealing mixer with optional subtle pitch/gain jitter and repeat suppression.
- **Live config hot-reload** — Switch sound packs, gain, or focus rules by editing `config.toml` without restarting.
- **Cross-platform** — Windows 10+ (Raw Input + `EVENT_SYSTEM_FOREGROUND`), Linux (evdev), and macOS.

## Crate Layout

| Crate | Responsibility |
|---|---|
| `tafd-core` | Shared config, platform-neutral `Key`, focus rules, `SoundBank`, and lock-free queue. |
| `tafd-audio` | `cpal` stream management, lock-free voice-stealer mixer, and WAV / Klicky OGG loaders. |
| `tafd-input` | Native input listeners (Windows Raw Input, Linux `evdev`, macOS stub). |
| `tafd-focus` | Event-driven foreground window focus monitor (`SetWinEventHook` on Windows, zero-overhead noop when `mode = "all"`). |
| `tafd-cli` | Binary entry point, CLI overrides, idle auto-pause, and config hot-reload. |

## Configuration

TAFD loads its configuration from the platform config directory (`%APPDATA%\tafd\tafd\config\config.toml` on Windows, `~/.config/tafd/config.toml` on Linux) or via `--config <FILE>`.

```toml
[runtime]
watch_config = true

[audio]
sample_rate = 0     # 0 = follow system output device
channels = 0        # 0 = follow system output device
buffer_size = 128
master_gain = 1.0
voice_count = 8

[input]
suppress_repeat = true
play_on_release = false

[focus]
mode = "allowlist"  # "all" | "allowlist" | "denylist"
processes = ["rio"]
title_contains = []
match_policy = "any"
idle_pause_ms = 2000

[sound]
active = "cherrymx_blue_pbt"
fallback_strategy = "random" # "random" | "sequential" | "hash"
pitch_jitter = 0.03
gain_jitter = 0.08

[sound.packs.typewriter]
path = "assets/sounds"
format = "auto"
gain = 1.0

[sound.packs.cherrymx_blue_pbt]
path = "assets/packs/cherrymx-blue-pbt"
format = "auto"
gain = 0.9
```

CLI overrides:

```bash
tafd --pack cherrymx_blue_pbt --gain 1.2
tafd --sound-pack ./assets/packs/eg-oreo --verbose
```

## Sound Packs & Credits

The 10 mechanical keyboard sound packs under `assets/packs/` (`cherrymx-*`, `eg-crystal-purple`, `eg-oreo`) are sourced from **[Klicky](https://github.com/Muneer320/klicky)** by Muneer Alam and Sauhard Gupta, distributed under the MIT License. See [assets/packs/LICENSE.md](assets/packs/LICENSE.md) for the full copyright notice and license terms.

## License

MIT License
