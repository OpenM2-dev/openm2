//! The GPU one test at a time in a test binary. Mesa's software Vulkan
//! (lavapipe, which CI's Linux runners draw with) can crash when devices
//! are made and dropped on several threads at once, as the test harness's
//! threads do: `m2-render`'s drawing tests died there with SIGSEGV, and
//! later `m2-launcher`'s, which take their turn with this file too.

use std::sync::{Mutex, MutexGuard, PoisonError};

/// A test's turn on the GPU, held for the whole test. Take it before the
/// test's GPU and bind it first (`let (_turn, gpu) = gpu();`), so that the
/// GPU and all it made are dropped before the next test's turn.
pub type Turn = MutexGuard<'static, ()>;

/// Waits for the GPU's turn. A test that failed in its turn doesn't stop
/// the next.
pub fn take() -> Turn {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}
