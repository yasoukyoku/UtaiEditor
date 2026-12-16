// SPDX-License-Identifier: GPL-3.0-or-later
//! Control-side output ownership. Device resources return here before release.
pub mod endpoint;
pub mod rt;
pub use endpoint::{EndpointChoice, EndpointOutput};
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
    pub channel_mask: u32,
    pub buffer_frames: usize,
    pub details: Vec<(&'static str, Detail)>,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Detail {
    Text(String),
    Number(i64),
    Flag(bool),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenError {
    pub step: &'static str,
    pub hresult: u32,
}
fn null_error(code: u32) -> OpenError {
    OpenError {
        step: "null",
        hresult: rt::hresult_from_win32(code),
    }
}
pub fn hresult_text(code: u32) -> String {
    format!("0x{code:08X}")
}
pub fn default_mask(channels: u16) -> u32 {
    match channels {
        1 => 0x4,
        2 => 0x3,
        4 => 0x33,
        6 => 0x3f,
        8 => 0x63f,
        _ => 0,
    }
}
/// Every method (open, start, stop and close) runs on the owning control thread.
/// Open creates a Send real-time half, which moves to the real-time thread and
/// is handed back to control when the loop ends. Close follows that return/join.
pub trait OutputControl {
    type Realtime: RealtimeOutput;
    fn open(&mut self, requested: OutputFormat) -> Result<Opened<Self::Realtime>, OpenError>;
    fn start(&mut self) -> Result<(), OpenError>;
    fn stop(&mut self) -> Result<(), u32>;
    fn close(&mut self);
}
#[derive(Default)]
pub struct NullOutput {
    resources: Option<Arc<rt::Resources>>,
}
fn owned(raw: HANDLE) -> Result<OwnedHandle, OpenError> {
    if raw.is_null() {
        return Err(null_error(
            io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32,
        ));
    }
    // SAFETY: This transfers a newly created, non-inheritable handle to its sole owner.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}
impl OutputControl for NullOutput {
    type Realtime = rt::NullRealtime;
    fn open(&mut self, format: OutputFormat) -> Result<Opened<Self::Realtime>, OpenError> {
        if self.resources.is_some()
            || format.sample_rate == 0
            || format.channels == 0
            || format.period_frames == 0
        {
            return Err(null_error(87));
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
            return Err(null_error(
                io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32,
            ));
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
            channel_mask: default_mask(format.channels),
            buffer_frames: format.period_frames,
            details: Vec::new(),
        })
    }
    fn start(&mut self) -> Result<(), OpenError> {
        let resources = self.resources.as_ref().ok_or_else(|| null_error(6))?;
        // SAFETY: Control retains the live event until after joining the real-time thread.
        if unsafe { ResetEvent(resources.stop.as_raw_handle()) } == 0 {
            return Err(null_error(
                io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32,
            ));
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
