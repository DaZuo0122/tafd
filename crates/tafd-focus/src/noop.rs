use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use tafd_core::{FocusRule, Result, FOCUSED};

/// Zero-overhead focus backend when `focus.mode == "all"`.
pub struct NoopFocus;

impl crate::FocusBackend for NoopFocus {
    fn run(&self, _rule: Arc<RwLock<FocusRule>>, _shutdown: &AtomicBool) -> Result<()> {
        FOCUSED.store(true, Ordering::Relaxed);
        Ok(())
    }
}
