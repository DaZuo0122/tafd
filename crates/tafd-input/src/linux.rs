use std::ffi::CString;
use std::fs;
use std::os::unix::io::RawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use tafd_core::{InputConfig, Key, KeyEvent, Result, TafdError, FOCUSED, INPUT_QUEUE};

const EV_KEY: u16 = 0x01;
const O_RDONLY: i32 = 0;
const O_NONBLOCK: i32 = 0x800;
const EPOLLIN: u32 = 0x001;
const EPOLL_CTL_ADD: i32 = 1;

static SUPPRESS_REPEAT: AtomicBool = AtomicBool::new(true);
static PLAY_ON_RELEASE: AtomicBool = AtomicBool::new(false);

pub fn update_input_config(config: &InputConfig) {
    SUPPRESS_REPEAT.store(config.suppress_repeat, Ordering::Relaxed);
    PLAY_ON_RELEASE.store(config.play_on_release, Ordering::Relaxed);
}

#[repr(C)]
struct input_event {
    time_sec: libc::c_long,
    time_usec: libc::c_long,
    type_: u16,
    code: u16,
    value: i32,
}

pub struct LinuxInput {
    suppress_repeat: bool,
    play_on_release: bool,
}

impl LinuxInput {
    pub fn new(config: &InputConfig) -> Result<Self> {
        Ok(Self {
            suppress_repeat: config.suppress_repeat,
            play_on_release: config.play_on_release,
        })
    }
}

impl super::InputBackend for LinuxInput {
    fn run(&self, shutdown: &AtomicBool) -> Result<()> {
        SUPPRESS_REPEAT.store(self.suppress_repeat, Ordering::Relaxed);
        PLAY_ON_RELEASE.store(self.play_on_release, Ordering::Relaxed);
        log::info!("Linux input backend starting (evdev)");

        let devices = discover_evdev_devices()?;
        if devices.is_empty() {
            return Err(TafdError::InputInit(
                "No input devices found in /dev/input".into(),
            ));
        }

        let epoll_fd = unsafe { libc::epoll_create1(libc::O_CLOEXEC) };
        if epoll_fd < 0 {
            return Err(TafdError::InputInit(format!(
                "epoll_create1 failed: {}",
                std::io::Error::last_os_error()
            )));
        }

        for fd in &devices {
            let mut ev = libc::epoll_event {
                events: EPOLLIN,
                u64: *fd as u64,
            };
            let ret = unsafe { libc::epoll_ctl(epoll_fd, EPOLL_CTL_ADD, *fd, &mut ev) };
            if ret < 0 {
                log::warn!(
                    "Failed to add fd {} to epoll: {}",
                    fd,
                    std::io::Error::last_os_error()
                );
            }
        }

        let mut events: [libc::epoll_event; 16] = unsafe { std::mem::zeroed() };

        while !shutdown.load(Ordering::Relaxed) {
            let nfds = unsafe {
                libc::epoll_wait(epoll_fd, events.as_mut_ptr(), events.len() as i32, 100)
            };

            if nfds < 0 {
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() != Some(libc::EINTR) {
                    log::error!("epoll_wait error: {err}");
                }
                continue;
            }

            for i in 0..nfds as usize {
                let fd = events[i].u64 as RawFd;
                if let Err(e) = read_device(fd) {
                    log::warn!("Error reading device fd {fd}: {e}");
                }
            }
        }

        unsafe {
            libc::close(epoll_fd);
            for fd in devices {
                libc::close(fd);
            }
        }

        log::info!("Linux input backend stopped");
        Ok(())
    }
}

fn discover_evdev_devices() -> Result<Vec<RawFd>> {
    let mut fds = Vec::new();
    let mut had_eacces = false;

    let entries = fs::read_dir("/dev/input")
        .map_err(|e| TafdError::InputInit(format!("Failed to read /dev/input: {e}")))?;

    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with("event") {
            continue;
        }

        let path = entry.path();
        let Ok(c_path) = CString::new(path.as_os_str().as_encoded_bytes()) else {
            continue;
        };

        let fd = unsafe { libc::open(c_path.as_ptr(), O_RDONLY | O_NONBLOCK) };
        if fd < 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EACCES) {
                had_eacces = true;
                log::warn!("Permission denied opening {}", path.display());
            } else {
                log::debug!("Failed to open {}: {err}", path.display());
            }
            continue;
        }

        fds.push(fd);
        log::info!("Opened input device: {}", path.display());
    }

    if fds.is_empty() && had_eacces {
        return Err(TafdError::InputPermission(
            "Add user to 'input' group or run `sudo setcap cap_evdev+ep ./tafd`.".into(),
        ));
    }

    Ok(fds)
}

fn read_device(fd: RawFd) -> std::io::Result<()> {
    let mut event: input_event = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<input_event>();

    loop {
        let n = unsafe { libc::read(fd, &mut event as *mut _ as *mut libc::c_void, size) };

        if n < 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EAGAIN)
                || err.raw_os_error() == Some(libc::EWOULDBLOCK)
            {
                return Ok(());
            }
            return Err(err);
        }

        if n as usize != size {
            return Ok(());
        }

        if event.type_ != EV_KEY {
            continue;
        }

        if !FOCUSED.load(Ordering::Relaxed) {
            continue;
        }

        let key = map_evdev_key(event.code);
        match event.value {
            1 => {
                if INPUT_QUEUE.push(KeyEvent::press(key)).is_err() {
                    log::trace!("Input queue full, dropping key event");
                }
            }
            2 => {
                if !SUPPRESS_REPEAT.load(Ordering::Relaxed) {
                    let _ = INPUT_QUEUE.push(KeyEvent::press(key));
                }
            }
            0 => {
                if PLAY_ON_RELEASE.load(Ordering::Relaxed) {
                    let _ = INPUT_QUEUE.push(KeyEvent::release(key));
                }
            }
            _ => {}
        }
    }
}

fn map_evdev_key(code: u16) -> Key {
    match code {
        1 => Key::Escape,
        2 => Key::Digit1,
        3 => Key::Digit2,
        4 => Key::Digit3,
        5 => Key::Digit4,
        6 => Key::Digit5,
        7 => Key::Digit6,
        8 => Key::Digit7,
        9 => Key::Digit8,
        10 => Key::Digit9,
        11 => Key::Digit0,
        12 => Key::Minus,
        13 => Key::Equal,
        14 => Key::Backspace,
        15 => Key::Tab,
        16 => Key::KeyQ,
        17 => Key::KeyW,
        18 => Key::KeyE,
        19 => Key::KeyR,
        20 => Key::KeyT,
        21 => Key::KeyY,
        22 => Key::KeyU,
        23 => Key::KeyI,
        24 => Key::KeyO,
        25 => Key::KeyP,
        26 => Key::BracketLeft,
        27 => Key::BracketRight,
        28 => Key::Enter,
        29 => Key::ControlLeft,
        30 => Key::KeyA,
        31 => Key::KeyS,
        32 => Key::KeyD,
        33 => Key::KeyF,
        34 => Key::KeyG,
        35 => Key::KeyH,
        36 => Key::KeyJ,
        37 => Key::KeyK,
        38 => Key::KeyL,
        39 => Key::Semicolon,
        40 => Key::Quote,
        41 => Key::Backquote,
        42 => Key::ShiftLeft,
        43 => Key::Backslash,
        44 => Key::KeyZ,
        45 => Key::KeyX,
        46 => Key::KeyC,
        47 => Key::KeyV,
        48 => Key::KeyB,
        49 => Key::KeyN,
        50 => Key::KeyM,
        51 => Key::Comma,
        52 => Key::Period,
        53 => Key::Slash,
        54 => Key::ShiftRight,
        55 => Key::NumpadMultiply,
        56 => Key::AltLeft,
        57 => Key::Space,
        58 => Key::CapsLock,
        59 => Key::F1,
        60 => Key::F2,
        61 => Key::F3,
        62 => Key::F4,
        63 => Key::F5,
        64 => Key::F6,
        65 => Key::F7,
        66 => Key::F8,
        67 => Key::F9,
        68 => Key::F10,
        69 => Key::NumLock,
        70 => Key::ScrollLock,
        71 => Key::Numpad7,
        72 => Key::Numpad8,
        73 => Key::Numpad9,
        74 => Key::NumpadSubtract,
        75 => Key::Numpad4,
        76 => Key::Numpad5,
        77 => Key::Numpad6,
        78 => Key::NumpadAdd,
        79 => Key::Numpad1,
        80 => Key::Numpad2,
        81 => Key::Numpad3,
        82 => Key::Numpad0,
        83 => Key::NumpadDecimal,
        87 => Key::F11,
        88 => Key::F12,
        96 => Key::NumpadEnter,
        97 => Key::ControlRight,
        98 => Key::NumpadDivide,
        99 => Key::PrintScreen,
        100 => Key::AltRight,
        102 => Key::Home,
        103 => Key::ArrowUp,
        104 => Key::PageUp,
        105 => Key::ArrowLeft,
        106 => Key::ArrowRight,
        107 => Key::End,
        108 => Key::ArrowDown,
        109 => Key::PageDown,
        110 => Key::Insert,
        111 => Key::Delete,
        119 => Key::Pause,
        125 => Key::MetaLeft,
        126 => Key::MetaRight,
        127 => Key::ContextMenu,
        _ => Key::Unknown,
    }
}
