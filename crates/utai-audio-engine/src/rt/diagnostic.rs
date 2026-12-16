// SPDX-License-Identifier: GPL-3.0-or-later
//! Diagnostic null failure injection; never compiled into production.
use super::Shared;
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};
use utai_audio_device::rt::{NullRealtime, RealtimeOutput, WaitResult};
pub struct FailingNull {
    pub inner: NullRealtime,
    pub shared: Arc<Shared>,
    pub remaining: Arc<AtomicU32>,
}
impl RealtimeOutput for FailingNull {
    fn enter_thread(&mut self) -> Result<(), u32> {
        self.inner.enter_thread()
    }
    fn leave_thread(&mut self) {
        self.inner.leave_thread();
    }
    fn wait(&mut self) -> WaitResult {
        let wake = self.inner.wait();
        if matches!(wake, WaitResult::Frames(_))
            && self.shared.transport.load(Ordering::SeqCst) & 1 != 0
            && self
                .remaining
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
                == Ok(1)
        {
            return WaitResult::Failed(0x88890004);
        }
        wake
    }
    fn write(&mut self, samples: &[f32]) -> Result<(), u32> {
        self.inner.write(samples)
    }
}
