use crate::key::KeyEvent;
use crossbeam::queue::ArrayQueue;
use std::sync::atomic::AtomicBool;
use std::sync::LazyLock;

pub const QUEUE_CAP: usize = 64;

/// Lock-free SPSC queue from input thread to audio callback.
pub static INPUT_QUEUE: LazyLock<ArrayQueue<KeyEvent>> = LazyLock::new(|| ArrayQueue::new(QUEUE_CAP));

/// Whether the foreground window currently satisfies `[focus]` rules.
/// Written by `tafd-focus`, read on the input hot path with `Ordering::Relaxed`.
pub static FOCUSED: AtomicBool = AtomicBool::new(true);
