use serde::{Deserialize, Serialize};

/// Total number of distinct `Key` variants (used for fixed O(1) lookup tables).
pub const KEY_COUNT: usize = 128;

/// Platform-neutral keyboard key identifier aligned with W3C / Klicky key names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum Key {
    Unknown = 0,

    // Letters
    KeyA = 1,
    KeyB = 2,
    KeyC = 3,
    KeyD = 4,
    KeyE = 5,
    KeyF = 6,
    KeyG = 7,
    KeyH = 8,
    KeyI = 9,
    KeyJ = 10,
    KeyK = 11,
    KeyL = 12,
    KeyM = 13,
    KeyN = 14,
    KeyO = 15,
    KeyP = 16,
    KeyQ = 17,
    KeyR = 18,
    KeyS = 19,
    KeyT = 20,
    KeyU = 21,
    KeyV = 22,
    KeyW = 23,
    KeyX = 24,
    KeyY = 25,
    KeyZ = 26,

    // Top-row digits
    Digit0 = 27,
    Digit1 = 28,
    Digit2 = 29,
    Digit3 = 30,
    Digit4 = 31,
    Digit5 = 32,
    Digit6 = 33,
    Digit7 = 34,
    Digit8 = 35,
    Digit9 = 36,

    // Core editing & whitespace
    Enter = 37,
    Space = 38,
    Backspace = 39,
    Tab = 40,
    Escape = 41,
    CapsLock = 42,

    // Modifiers
    ShiftLeft = 43,
    ShiftRight = 44,
    ControlLeft = 45,
    ControlRight = 46,
    AltLeft = 47,
    AltRight = 48,
    MetaLeft = 49,
    MetaRight = 50,

    // Punctuation
    Minus = 51,
    Equal = 52,
    BracketLeft = 53,
    BracketRight = 54,
    Backslash = 55,
    Semicolon = 56,
    Quote = 57,
    Backquote = 58,
    Comma = 59,
    Period = 60,
    Slash = 61,

    // Navigation
    ArrowUp = 62,
    ArrowDown = 63,
    ArrowLeft = 64,
    ArrowRight = 65,
    Home = 66,
    End = 67,
    PageUp = 68,
    PageDown = 69,
    Insert = 70,
    Delete = 71,

    // Function keys
    F1 = 72,
    F2 = 73,
    F3 = 74,
    F4 = 75,
    F5 = 76,
    F6 = 77,
    F7 = 78,
    F8 = 79,
    F9 = 80,
    F10 = 81,
    F11 = 82,
    F12 = 83,

    // Numpad
    Numpad0 = 84,
    Numpad1 = 85,
    Numpad2 = 86,
    Numpad3 = 87,
    Numpad4 = 88,
    Numpad5 = 89,
    Numpad6 = 90,
    Numpad7 = 91,
    Numpad8 = 92,
    Numpad9 = 93,
    NumpadEnter = 94,
    NumpadAdd = 95,
    NumpadSubtract = 96,
    NumpadMultiply = 97,
    NumpadDivide = 98,
    NumpadDecimal = 99,
    NumLock = 100,

    // System
    PrintScreen = 101,
    ScrollLock = 102,
    Pause = 103,
    ContextMenu = 104,
}

impl Key {
    #[inline]
    pub const fn as_index(self) -> usize {
        self as usize
    }

    /// Parse a W3C / Klicky / KeyEcho key name (case-insensitive, with common aliases).
    pub fn from_name(raw: &str) -> Option<Self> {
        let s = raw.trim();
        if s.is_empty() {
            return None;
        }
        // Normalize to lowercase ASCII for forgiving matching
        let lower = s.to_ascii_lowercase();
        let key = match lower.as_str() {
            "keya" | "a" => Self::KeyA,
            "keyb" | "b" => Self::KeyB,
            "keyc" | "c" => Self::KeyC,
            "keyd" | "d" => Self::KeyD,
            "keye" | "e" => Self::KeyE,
            "keyf" | "f" => Self::KeyF,
            "keyg" | "g" => Self::KeyG,
            "keyh" | "h" => Self::KeyH,
            "keyi" | "i" => Self::KeyI,
            "keyj" | "j" => Self::KeyJ,
            "keyk" | "k" => Self::KeyK,
            "keyl" | "l" => Self::KeyL,
            "keym" | "m" => Self::KeyM,
            "keyn" | "n" => Self::KeyN,
            "keyo" | "o" => Self::KeyO,
            "keyp" | "p" => Self::KeyP,
            "keyq" | "q" => Self::KeyQ,
            "keyr" | "r" => Self::KeyR,
            "keys" | "s" => Self::KeyS,
            "keyt" | "t" => Self::KeyT,
            "keyu" | "u" => Self::KeyU,
            "keyv" | "v" => Self::KeyV,
            "keyw" | "w" => Self::KeyW,
            "keyx" | "x" => Self::KeyX,
            "keyy" | "y" => Self::KeyY,
            "keyz" | "z" => Self::KeyZ,

            "digit0" | "num0" | "0" => Self::Digit0,
            "digit1" | "num1" | "1" => Self::Digit1,
            "digit2" | "num2" | "2" => Self::Digit2,
            "digit3" | "num3" | "3" => Self::Digit3,
            "digit4" | "num4" | "4" => Self::Digit4,
            "digit5" | "num5" | "5" => Self::Digit5,
            "digit6" | "num6" | "6" => Self::Digit6,
            "digit7" | "num7" | "7" => Self::Digit7,
            "digit8" | "num8" | "8" => Self::Digit8,
            "digit9" | "num9" | "9" => Self::Digit9,

            "enter" | "return" => Self::Enter,
            "space" | "spacebar" => Self::Space,
            "backspace" | "back" => Self::Backspace,
            "tab" => Self::Tab,
            "escape" | "esc" => Self::Escape,
            "capslock" | "caps_lock" => Self::CapsLock,

            "shiftleft" | "lshift" | "leftshift" | "shift" => Self::ShiftLeft,
            "shiftright" | "rshift" | "rightshift" => Self::ShiftRight,
            "controlleft" | "ctrlleft" | "lctrl" | "lcontrol" | "control" | "ctrl" => {
                Self::ControlLeft
            }
            "controlright" | "ctrlright" | "rctrl" | "rcontrol" => Self::ControlRight,
            "altleft" | "lalt" | "leftalt" | "alt" | "optionleft" => Self::AltLeft,
            "altright" | "ralt" | "rightalt" | "altgr" | "optionright" => Self::AltRight,
            "metaleft" | "superleft" | "winleft" | "lmeta" | "lwin" | "meta" | "super" => {
                Self::MetaLeft
            }
            "metaright" | "superright" | "winright" | "rmeta" | "rwin" => Self::MetaRight,

            "minus" | "hyphen" => Self::Minus,
            "equal" | "equals" => Self::Equal,
            "bracketleft" | "leftbracket" => Self::BracketLeft,
            "bracketright" | "rightbracket" => Self::BracketRight,
            "backslash" => Self::Backslash,
            "semicolon" => Self::Semicolon,
            "quote" | "apostrophe" => Self::Quote,
            "backquote" | "grave" => Self::Backquote,
            "comma" => Self::Comma,
            "period" | "dot" => Self::Period,
            "slash" => Self::Slash,

            "arrowup" | "uparrow" | "up" => Self::ArrowUp,
            "arrowdown" | "downarrow" | "down" => Self::ArrowDown,
            "arrowleft" | "leftarrow" | "left" => Self::ArrowLeft,
            "arrowright" | "rightarrow" | "right" => Self::ArrowRight,
            "home" => Self::Home,
            "end" => Self::End,
            "pageup" | "pgup" => Self::PageUp,
            "pagedown" | "pgdn" => Self::PageDown,
            "insert" | "ins" => Self::Insert,
            "delete" | "del" => Self::Delete,

            "f1" => Self::F1,
            "f2" => Self::F2,
            "f3" => Self::F3,
            "f4" => Self::F4,
            "f5" => Self::F5,
            "f6" => Self::F6,
            "f7" => Self::F7,
            "f8" => Self::F8,
            "f9" => Self::F9,
            "f10" => Self::F10,
            "f11" => Self::F11,
            "f12" => Self::F12,

            "numpad0" | "kp0" => Self::Numpad0,
            "numpad1" | "kp1" => Self::Numpad1,
            "numpad2" | "kp2" => Self::Numpad2,
            "numpad3" | "kp3" => Self::Numpad3,
            "numpad4" | "kp4" => Self::Numpad4,
            "numpad5" | "kp5" => Self::Numpad5,
            "numpad6" | "kp6" => Self::Numpad6,
            "numpad7" | "kp7" => Self::Numpad7,
            "numpad8" | "kp8" => Self::Numpad8,
            "numpad9" | "kp9" => Self::Numpad9,
            "numpadenter" | "kpenter" | "kpreturn" => Self::NumpadEnter,
            "numpadadd" | "kpplus" => Self::NumpadAdd,
            "numpadsubtract" | "kpminus" => Self::NumpadSubtract,
            "numpadmultiply" | "kpmultiply" => Self::NumpadMultiply,
            "numpaddivide" | "kpdivide" => Self::NumpadDivide,
            "numpaddecimal" | "kpdecimal" | "kpdelete" => Self::NumpadDecimal,
            "numlock" => Self::NumLock,

            "printscreen" | "prtsc" => Self::PrintScreen,
            "scrolllock" => Self::ScrollLock,
            "pause" => Self::Pause,
            "contextmenu" | "menu" => Self::ContextMenu,

            _ => return None,
        };
        Some(key)
    }
}

/// Event passed from `tafd-input` to `tafd-audio` over the lock-free queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: Key,
    pub pressed: bool,
}

impl KeyEvent {
    #[inline]
    pub const fn press(key: Key) -> Self {
        Self { key, pressed: true }
    }

    #[inline]
    pub const fn release(key: Key) -> Self {
        Self {
            key,
            pressed: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_name_parsing() {
        assert_eq!(Key::from_name("KeyA"), Some(Key::KeyA));
        assert_eq!(Key::from_name("enter"), Some(Key::Enter));
        assert_eq!(Key::from_name("Return"), Some(Key::Enter));
        assert_eq!(Key::from_name("Space"), Some(Key::Space));
        assert_eq!(Key::from_name("Backspace"), Some(Key::Backspace));
        assert_eq!(Key::from_name("ShiftLeft"), Some(Key::ShiftLeft));
        assert_eq!(Key::from_name("unknown_xyz"), None);
    }
}
