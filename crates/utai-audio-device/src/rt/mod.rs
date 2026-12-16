// SPDX-License-Identifier: GPL-3.0-or-later
//! Output operations permitted on the real-time thread. Resource drops belong to control.
use crate::OutputFormat;
use std::{
    os::windows::io::{AsRawHandle, OwnedHandle},
    sync::{
        Arc,
        atomic::{AtomicU32, AtomicU64},
    },
};
pub mod endpoint;
#[derive(Default)]
pub struct DeviceStats {
    pub padding: AtomicU32,
    pub starvation: AtomicU64,
    pub mmcss: AtomicU32,
    pub mmcss_error: AtomicU32,
    pub mmcss_refusals: AtomicU64,
}
pub fn hresult_from_win32(code: u32) -> u32 {
    if code != 0 && code <= 0xffff {
        0x80070000 | code
    } else {
        code
    }
}
use windows_sys::Win32::{
    Foundation::{GetLastError, WAIT_OBJECT_0},
    System::{
        Performance::QueryPerformanceCounter,
        Threading::{INFINITE, SetWaitableTimer, WaitForMultipleObjects, WaitForSingleObject},
    },
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitResult {
    Frames(usize),
    Stopped,
    Failed(u32),
}
/// Implementations must not allocate, free, lock, log, panic or perform file/pipe I/O.
/// The caller returns the half to the control thread, including on failure.
pub trait RealtimeOutput: Send {
    fn enter_thread(&mut self) -> Result<(), u32>;
    /// Called even if enter_thread failed. Implementations must tolerate that:
    /// for example, do not uninitialize COM after failed COM initialization.
    fn leave_thread(&mut self);
    fn wait(&mut self) -> WaitResult;
    fn write(&mut self, interleaved: &[f32]) -> Result<(), u32>;
}
pub(crate) struct Resources {
    pub stop: OwnedHandle,
    pub timer: OwnedHandle,
    pub frequency: i64,
}
pub struct NullRealtime {
    resources: Arc<Resources>,
    format: OutputFormat,
    origin: i64,
    periods: u64,
}
impl NullRealtime {
    pub(crate) fn new(resources: Arc<Resources>, format: OutputFormat) -> Self {
        Self {
            resources,
            format,
            origin: 0,
            periods: 0,
        }
    }
}
impl RealtimeOutput for NullRealtime {
    fn enter_thread(&mut self) -> Result<(), u32> {
        // SAFETY: The output is a live integer; QPC exists on all supported Windows versions.
        if unsafe { QueryPerformanceCounter(&mut self.origin) } == 0 {
            return Err(last_error());
        }
        self.periods = 0;
        Ok(())
    }
    fn leave_thread(&mut self) {}
    fn wait(&mut self) -> WaitResult {
        // One rational absolute deadline per period avoids cumulative rounding and wake-up drift.
        self.periods = self.periods.saturating_add(1);
        let offset = (u128::from(self.periods)
            * self.format.period_frames as u128
            * self.resources.frequency as u128
            / u128::from(self.format.sample_rate))
        .min(i64::MAX as u128) as i64;
        let deadline = self.origin.saturating_add(offset);
        loop {
            // SAFETY: The stop event remains owned by control until this half is returned.
            if unsafe { WaitForSingleObject(self.resources.stop.as_raw_handle(), 0) }
                == WAIT_OBJECT_0
            {
                return WaitResult::Stopped;
            }
            let mut now = 0;
            // SAFETY: The output pointer is live.
            if unsafe { QueryPerformanceCounter(&mut now) } == 0 {
                return WaitResult::Failed(last_error());
            }
            if now >= deadline {
                return WaitResult::Frames(self.format.period_frames);
            }
            let ticks = deadline.saturating_sub(now);
            let units = (i128::from(ticks) * 10_000_000 / i128::from(self.resources.frequency))
                .max(1)
                .min(i128::from(i64::MAX)) as i64;
            let due = -units;
            // SAFETY: Timer and due time are live, with no callback or wake from suspend requested.
            if unsafe {
                SetWaitableTimer(
                    self.resources.timer.as_raw_handle(),
                    &due,
                    0,
                    None,
                    std::ptr::null(),
                    0,
                )
            } == 0
            {
                return WaitResult::Failed(last_error());
            }
            let handles = [
                self.resources.stop.as_raw_handle(),
                self.resources.timer.as_raw_handle(),
            ];
            // SAFETY: Both handles are live, owned by the control-side resource set.
            match unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) } {
                WAIT_OBJECT_0 => return WaitResult::Stopped,
                n if n == WAIT_OBJECT_0 + 1 => {}
                _ => return WaitResult::Failed(last_error()),
            }
        }
    }
    fn write(&mut self, _interleaved: &[f32]) -> Result<(), u32> {
        Ok(())
    }
}
fn last_error() -> u32 {
    // SAFETY: GetLastError has no pointer inputs and no allocation.
    unsafe { GetLastError() }
}
