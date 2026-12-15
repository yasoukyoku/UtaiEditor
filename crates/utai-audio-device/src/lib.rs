// SPDX-License-Identifier: GPL-3.0-or-later
//! Control-side output ownership. Device resources return here before release.
pub mod rt;
pub use rt::{RealtimeOutput, WaitResult};
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
    sync::Arc,
};
use windows_sys::Win32::{
    Foundation::HANDLE,
    System::{Performance::QueryPerformanceFrequency, Threading::*},
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputFormat {
    pub sample_rate: u32,
    pub channels: u16,
    pub period_frames: usize,
}
pub struct Opened<R> {
    pub format: OutputFormat,
    pub realtime: R,
}
/// Every method (open, start, stop and close) runs on the owning control thread.
/// Open creates a Send real-time half, which moves to the real-time thread and
/// is handed back to control when the loop ends. Close follows that return/join.
pub trait OutputControl {
    type Realtime: RealtimeOutput;
    fn open(&mut self, requested: OutputFormat) -> Result<Opened<Self::Realtime>, u32>;
    fn start(&mut self) -> Result<(), u32>;
    fn stop(&mut self) -> Result<(), u32>;
    fn close(&mut self);
}
#[derive(Default)]
pub struct NullOutput {
    resources: Option<Arc<rt::Resources>>,
}
fn owned(raw: HANDLE) -> Result<OwnedHandle, u32> {
    if raw.is_null() {
        return Err(io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32);
    }
    // SAFETY: This transfers a newly created, non-inheritable handle to its sole owner.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}
impl OutputControl for NullOutput {
    type Realtime = rt::NullRealtime;
    fn open(&mut self, format: OutputFormat) -> Result<Opened<Self::Realtime>, u32> {
        if self.resources.is_some()
            || format.sample_rate == 0
            || format.channels == 0
            || format.period_frames == 0
        {
            return Err(87);
        }
        // SAFETY: Unnamed, non-inheritable handles with no pointer inputs.
        let stop = owned(unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) })?;
        // SAFETY: Null attributes and name; supported Windows versions supply high-resolution timers.
        let timer = owned(unsafe {
            CreateWaitableTimerExW(
                ptr::null(),
                ptr::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            )
        })?;
        let mut frequency = 0;
        // SAFETY: The output pointer refers to a live aligned integer.
        if unsafe { QueryPerformanceFrequency(&mut frequency) } == 0 {
            return Err(io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32);
        }
        let resources = Arc::new(rt::Resources {
            stop,
            timer,
            frequency,
        });
        self.resources = Some(resources.clone());
        Ok(Opened {
            format,
            realtime: rt::NullRealtime::new(resources, format),
        })
    }
    fn start(&mut self) -> Result<(), u32> {
        let resources = self.resources.as_ref().ok_or(6_u32)?;
        // SAFETY: Control retains the live event until after joining the real-time thread.
        if unsafe { ResetEvent(resources.stop.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32);
        }
        Ok(())
    }
    fn stop(&mut self) -> Result<(), u32> {
        if let Some(resources) = &self.resources {
            // SAFETY: Control owns a reference to this live event.
            if unsafe { SetEvent(resources.stop.as_raw_handle()) } == 0 {
                return Err(io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32);
            }
        }
        Ok(())
    }
    fn close(&mut self) {
        self.resources = None;
    }
}
#[cfg(test)]
mod tests;
