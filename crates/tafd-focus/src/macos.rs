use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use tafd_core::{FocusRule, Result, FOCUSED};

/// macOS focus monitor stub (future: NSWorkspaceDidActivateApplicationNotification).
pub struct MacosFocus;

impl crate::FocusBackend for MacosFocus {
    fn run(&self, _rule: Arc<RwLock<FocusRule>>, shutdown: &AtomicBool) -> Result<()> {
        log::warn!("macOS focus monitor is currently a stub; falling back to active");
        FOCUSED.store(true, Ordering::Relaxed);
        while !shutdown.load(Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        Ok(())
    }
}
