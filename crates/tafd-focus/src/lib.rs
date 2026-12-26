pub mod backend;
pub mod noop;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(windows)]
pub mod win32;

pub use backend::{create, notify_rule_updated, sync_if_changed, wake_focus_thread, FocusBackend};
