use std::sync::atomic::{AtomicBool, Ordering};
use tafd_core::{InputConfig, Result};

pub fn update_input_config(_config: &InputConfig) {}

pub struct MacosInput {
    _suppress_repeat: bool,
    _play_on_release: bool,
}

impl MacosInput {
    pub fn new(config: &InputConfig) -> Result<Self> {
        Ok(Self {
            _suppress_repeat: config.suppress_repeat,
            _play_on_release: config.play_on_release,
        })
    }
}

impl super::InputBackend for MacosInput {
    fn run(&self, shutdown: &AtomicBool) -> Result<()> {
        log::info!("macOS input backend starting (CGEventTap stub)");
        while !shutdown.load(Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        Ok(())
    }
}
