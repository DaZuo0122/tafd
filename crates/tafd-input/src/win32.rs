use std::cell::RefCell;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use tafd_core::{InputConfig, Key, KeyEvent, Result, TafdError, FOCUSED, INPUT_QUEUE, KEY_COUNT};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
    RIDEV_INPUTSINK, RID_INPUT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    PostThreadMessageW, RegisterClassW, UnregisterClassW, HWND_MESSAGE, RI_KEY_BREAK, RI_KEY_E0,
    WM_INPUT, WM_QUIT, WNDCLASSW,
};

static INPUT_THREAD_ID: AtomicU32 = AtomicU32::new(0);
static SUPPRESS_REPEAT: AtomicBool = AtomicBool::new(true);
static PLAY_ON_RELEASE: AtomicBool = AtomicBool::new(false);

thread_local! {
    static PRESSED_KEYS: RefCell<[bool; KEY_COUNT]> = const { RefCell::new([false; KEY_COUNT]) };
}

/// Update live input flags without restarting the Raw Input loop.
pub fn update_input_config(config: &InputConfig) {
    SUPPRESS_REPEAT.store(config.suppress_repeat, Ordering::Relaxed);
    PLAY_ON_RELEASE.store(config.play_on_release, Ordering::Relaxed);
}

/// Wake the input thread so it can observe shutdown.
pub fn wake_input_thread() {
    let tid = INPUT_THREAD_ID.load(Ordering::Relaxed);
    if tid != 0 {
        unsafe {
            let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

pub struct Win32Input {
    suppress_repeat: bool,
    play_on_release: bool,
}

impl Win32Input {
    pub fn new(config: &InputConfig) -> Result<Self> {
        Ok(Self {
            suppress_repeat: config.suppress_repeat,
            play_on_release: config.play_on_release,
        })
    }
}

impl super::InputBackend for Win32Input {
    fn run(&self, shutdown: &AtomicBool) -> Result<()> {
        SUPPRESS_REPEAT.store(self.suppress_repeat, Ordering::Relaxed);
        PLAY_ON_RELEASE.store(self.play_on_release, Ordering::Relaxed);

        let class_name: Vec<u16> = "TafdRawInputWindow\0".encode_utf16().collect();

        let (hinst, hwnd) = unsafe {
            let hmod = GetModuleHandleW(None)
                .map_err(|e| TafdError::InputInit(format!("GetModuleHandleW failed: {e}")))?;
            let hinst = HINSTANCE(hmod.0);

            let wc = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinst,
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };

            let atom = RegisterClassW(&wc);
            if atom == 0 {
                return Err(TafdError::InputInit("RegisterClassW failed".into()));
            }

            let hwnd = CreateWindowExW(
                Default::default(),
                PCWSTR(class_name.as_ptr()),
                PCWSTR(class_name.as_ptr()),
                Default::default(),
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                None,
                hinst,
                None,
            );
            if hwnd.0 == 0 {
                let _ = UnregisterClassW(PCWSTR(class_name.as_ptr()), hinst);
                return Err(TafdError::InputInit("CreateWindowExW failed".into()));
            }

            // Register passive background keyboard Raw Input (Generic Desktop / Keyboard)
            let rid = RAWINPUTDEVICE {
                usUsagePage: 0x01,
                usUsage: 0x06,
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: hwnd,
            };
            RegisterRawInputDevices(&[rid], size_of::<RAWINPUTDEVICE>() as u32).map_err(|e| {
                let _ = DestroyWindow(hwnd);
                let _ = UnregisterClassW(PCWSTR(class_name.as_ptr()), hinst);
                TafdError::InputInit(format!("RegisterRawInputDevices failed: {e}"))
            })?;

            (hinst, hwnd)
        };

        log::info!("Windows Raw Input keyboard listener installed");

        INPUT_THREAD_ID.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);

        let mut msg = Default::default();
        loop {
            if shutdown.load(Ordering::Relaxed) {
                break;
            }
            let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
            if ret.0 <= 0 {
                break;
            }
            unsafe {
                DispatchMessageW(&msg);
            }
        }

        INPUT_THREAD_ID.store(0, Ordering::Relaxed);
        unsafe {
            let _ = DestroyWindow(hwnd);
            let _ = UnregisterClassW(PCWSTR(class_name.as_ptr()), hinst);
        }
        log::info!("Windows Raw Input listener removed");
        Ok(())
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_INPUT {
        handle_raw_input(HRAWINPUT(lparam.0));
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn handle_raw_input(hraw: HRAWINPUT) {
    let mut raw = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    let res = GetRawInputData(
        hraw,
        RID_INPUT,
        Some(&mut raw as *mut RAWINPUT as *mut _),
        &mut size,
        size_of::<RAWINPUTHEADER>() as u32,
    );
    if res == u32::MAX {
        return;
    }

    let kb = raw.data.keyboard;
    let vkey = kb.VKey;
    if vkey == 0xFF {
        return;
    }

    let flags = kb.Flags as u32;
    let is_up = (flags & RI_KEY_BREAK) != 0;
    let is_e0 = (flags & RI_KEY_E0) != 0;
    let key = map_windows_key(vkey, kb.MakeCode, is_e0);
    let idx = key.as_index();

    let should_emit = PRESSED_KEYS.with(|cell| {
        let mut pressed = cell.borrow_mut();
        if is_up {
            pressed[idx] = false;
            PLAY_ON_RELEASE.load(Ordering::Relaxed)
        } else {
            let was_down = pressed[idx];
            pressed[idx] = true;
            !was_down || !SUPPRESS_REPEAT.load(Ordering::Relaxed)
        }
    });

    if should_emit && FOCUSED.load(Ordering::Relaxed) {
        let ev = if is_up {
            KeyEvent::release(key)
        } else {
            KeyEvent::press(key)
        };
        if INPUT_QUEUE.push(ev).is_err() {
            log::trace!("Input queue full, dropping key event");
        }
    }
}

fn map_windows_key(vkey: u16, make_code: u16, is_e0: bool) -> Key {
    match vkey {
        0x41 => Key::KeyA,
        0x42 => Key::KeyB,
        0x43 => Key::KeyC,
        0x44 => Key::KeyD,
        0x45 => Key::KeyE,
        0x46 => Key::KeyF,
        0x47 => Key::KeyG,
        0x48 => Key::KeyH,
        0x49 => Key::KeyI,
        0x4A => Key::KeyJ,
        0x4B => Key::KeyK,
        0x4C => Key::KeyL,
        0x4D => Key::KeyM,
        0x4E => Key::KeyN,
        0x4F => Key::KeyO,
        0x50 => Key::KeyP,
        0x51 => Key::KeyQ,
        0x52 => Key::KeyR,
        0x53 => Key::KeyS,
        0x54 => Key::KeyT,
        0x55 => Key::KeyU,
        0x56 => Key::KeyV,
        0x57 => Key::KeyW,
        0x58 => Key::KeyX,
        0x59 => Key::KeyY,
        0x5A => Key::KeyZ,

        0x30 => Key::Digit0,
        0x31 => Key::Digit1,
        0x32 => Key::Digit2,
        0x33 => Key::Digit3,
        0x34 => Key::Digit4,
        0x35 => Key::Digit5,
        0x36 => Key::Digit6,
        0x37 => Key::Digit7,
        0x38 => Key::Digit8,
        0x39 => Key::Digit9,

        0x0D => {
            if is_e0 {
                Key::NumpadEnter
            } else {
                Key::Enter
            }
        }
        0x20 => Key::Space,
        0x08 => Key::Backspace,
        0x09 => Key::Tab,
        0x1B => Key::Escape,
        0x14 => Key::CapsLock,

        0x10 => {
            if make_code == 0x36 {
                Key::ShiftRight
            } else {
                Key::ShiftLeft
            }
        }
        0xA0 => Key::ShiftLeft,
        0xA1 => Key::ShiftRight,
        0x11 => {
            if is_e0 {
                Key::ControlRight
            } else {
                Key::ControlLeft
            }
        }
        0xA2 => Key::ControlLeft,
        0xA3 => Key::ControlRight,
        0x12 => {
            if is_e0 {
                Key::AltRight
            } else {
                Key::AltLeft
            }
        }
        0xA4 => Key::AltLeft,
        0xA5 => Key::AltRight,
        0x5B => Key::MetaLeft,
        0x5C => Key::MetaRight,

        0xBD => Key::Minus,
        0xBB => Key::Equal,
        0xDB => Key::BracketLeft,
        0xDD => Key::BracketRight,
        0xDC => Key::Backslash,
        0xBA => Key::Semicolon,
        0xDE => Key::Quote,
        0xC0 => Key::Backquote,
        0xBC => Key::Comma,
        0xBE => Key::Period,
        0xBF => Key::Slash,

        0x26 => Key::ArrowUp,
        0x28 => Key::ArrowDown,
        0x25 => Key::ArrowLeft,
        0x27 => Key::ArrowRight,
        0x24 => Key::Home,
        0x23 => Key::End,
        0x21 => Key::PageUp,
        0x22 => Key::PageDown,
        0x2D => Key::Insert,
        0x2E => Key::Delete,

        0x70 => Key::F1,
        0x71 => Key::F2,
        0x72 => Key::F3,
        0x73 => Key::F4,
        0x74 => Key::F5,
        0x75 => Key::F6,
        0x76 => Key::F7,
        0x77 => Key::F8,
        0x78 => Key::F9,
        0x79 => Key::F10,
        0x7A => Key::F11,
        0x7B => Key::F12,

        0x60 => Key::Numpad0,
        0x61 => Key::Numpad1,
        0x62 => Key::Numpad2,
        0x63 => Key::Numpad3,
        0x64 => Key::Numpad4,
        0x65 => Key::Numpad5,
        0x66 => Key::Numpad6,
        0x67 => Key::Numpad7,
        0x68 => Key::Numpad8,
        0x69 => Key::Numpad9,
        0x6B => Key::NumpadAdd,
        0x6D => Key::NumpadSubtract,
        0x6A => Key::NumpadMultiply,
        0x6F => Key::NumpadDivide,
        0x6E => Key::NumpadDecimal,
        0x90 => Key::NumLock,

        0x2C => Key::PrintScreen,
        0x91 => Key::ScrollLock,
        0x13 => Key::Pause,
        0x5D => Key::ContextMenu,

        _ => Key::Unknown,
    }
}
