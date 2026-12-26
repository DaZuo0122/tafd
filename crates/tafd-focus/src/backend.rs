use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};
use tafd_core::{FocusMode, FocusRule, Result};

/// Platform-agnostic foreground window focus monitor.
pub trait FocusBackend: Send {
    /// Block and update `tafd_core::FOCUSED` whenever the active window changes.
    fn run(&self, rule: Arc<RwLock<FocusRule>>, shutdown: &AtomicBool) -> Result<()>;
}

/// Create the platform focus monitor backend.
/// When `mode == FocusMode::All`, returns a zero-overhead `NoopFocus` backend.
pub fn create(mode: FocusMode) -> Result<Box<dyn FocusBackend>> {
    if mode == FocusMode::All {
        return Ok(Box::new(crate::noop::NoopFocus));
    }

    #[cfg(windows)]
    {
        Ok(Box::new(crate::win32::Win32Focus))
    }
    #[cfg(target_os = "linux")]
    {
        Ok(Box::new(crate::linux::LinuxFocus))
    }
    #[cfg(target_os = "macos")]
    {
        Ok(Box::new(crate::macos::MacosFocus))
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        Ok(Box::new(crate::noop::NoopFocus))
    }
}

/// Notify the running focus backend to re-evaluate the current foreground window.
pub fn notify_rule_updated() {
    #[cfg(windows)]
    crate::win32::notify_rule_updated();
}

/// Lightweight safety check to reconcile missed OS foreground events (no-op on non-Windows).
#[inline]
pub fn sync_if_changed() {
    #[cfg(windows)]
    crate::win32::sync_if_changed();
}

/// Wake the focus monitor thread for clean shutdown.
pub fn wake_focus_thread() {
    #[cfg(windows)]
    crate::win32::wake_focus_thread();
}
