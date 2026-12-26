use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use tafd_core::{FocusRule, Result, FOCUSED};

/// Linux focus monitor.
/// Falls back cleanly to always-focused when no supported desktop IPC is active.
pub struct LinuxFocus;

impl crate::FocusBackend for LinuxFocus {
    fn run(&self, _rule: Arc<RwLock<FocusRule>>, shutdown: &AtomicBool) -> Result<()> {
        log::warn!(
            "Linux foreground window focus monitoring is not yet implemented for this session; falling back to active"
        );
        FOCUSED.store(true, Ordering::Relaxed);
        while !shutdown.load(Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        Ok(())
    }
}
