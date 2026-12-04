//! Progress and cancellation for long solves: the solver writes where it is, another thread
//! reads it (a progress strip) and may ask it to stop.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// Where an elastic-plastic solve is.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressState {
    /// 0-based index of the stage being solved, of `stages`.
    pub stage: usize,
    pub stages: usize,
    pub stage_name: String,
    /// Fraction of the current stage done, 0..1.
    pub fraction: f64,
    /// Increments converged so far (all stages) and increments cut.
    pub increments: u32,
    pub cuts: u32,
    /// Newton iteration of the increment being solved, and its residual relative to the
    /// tolerance (converged at 1 or below).
    pub iteration: u32,
    pub residual: f64,
}

/// Shared between the solving thread and whoever watches it.
#[derive(Debug, Default)]
pub struct Progress {
    stop: AtomicBool,
    state: Mutex<ProgressState>,
}

impl Progress {
    pub fn new() -> Self {
        Self::default()
    }
    /// Ask the solve to stop at its next Newton iteration.
    pub fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
    pub fn cancelled(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
    /// The latest state (the default when the lock was poisoned).
    pub fn get(&self) -> ProgressState {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }
    pub(crate) fn update(&self, f: impl FnOnce(&mut ProgressState)) {
        if let Ok(mut s) = self.state.lock() {
            f(&mut s);
        }
    }
}
