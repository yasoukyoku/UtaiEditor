// SPDX-License-Identifier: GPL-3.0-or-later
//! Raw, allocation-free calls used by the endpoint device thread.
use super::{DeviceStats, RealtimeOutput, WaitResult, hresult_from_win32};
use std::{
    os::windows::io::{AsRawHandle, OwnedHandle},
    sync::{Arc, atomic::Ordering},
};
use windows::{
    Win32::{
        Media::Audio::{IAudioClient, IAudioRenderClient},
        System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
    },
    core::Interface,
};
use windows_sys::Win32::{
    Foundation::{GetLastError, HANDLE, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{
        AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, WaitForMultipleObjects,
    },
};

pub const WAIT_SLICE_MS: u32 = 250;
pub const EMPTY_SLICES: u32 = 3;
const PRO_AUDIO: [u16; 10] = [80, 114, 111, 32, 65, 117, 100, 105, 111, 0];
const AUDIO: [u16; 6] = [65, 117, 100, 105, 111, 0];
pub struct Resources {
    pub(crate) client: IAudioClient,
    pub(crate) render: IAudioRenderClient,
    pub(crate) _device_event: wasapi::Handle,
    pub(crate) device_raw: HANDLE,
    pub(crate) stop: OwnedHandle,
}
// SAFETY: Control creates these objects in the MTA; the device thread joins the MTA.
// Control touches the client again only after joining the device thread and holds the last Arc.
unsafe impl Send for Resources {}
// SAFETY: The same MTA and join discipline prevents simultaneous client access.
unsafe impl Sync for Resources {}
pub enum Wake {
    Stop,
    Event,
    Timeout,
    Failed(u32),
}
/// Device calls whose acquired buffers are safe for the configured channel count.
///
/// # Safety
/// A successful `get_buffer(frames)` must return non-null memory writable for
/// `frames * channels * 4` bytes, where `channels` is the associated endpoint's
/// channel count. The memory must not overlap the input samples and must remain
/// valid until the matching `release_buffer`, without another acquisition.
pub unsafe trait DeviceCalls: Send {
    fn enter(&mut self, stats: &DeviceStats) -> Result<(), u32>;
    fn leave(&mut self);
    fn wait(&mut self, timeout_ms: u32) -> Wake;
    fn padding(&mut self) -> Result<u32, u32>;
    fn get_buffer(&mut self, frames: u32) -> Result<*mut u8, u32>;
    fn release_buffer(&mut self, frames: u32) -> Result<(), u32>;
}
pub struct ComCalls {
    resources: Arc<Resources>,
    task: HANDLE,
    joined: bool,
}
// SAFETY: Control constructs this with a null task, then moves it to the device thread.
// enter and leave use and clear the MMCSS handle on that thread only. Resources covers COM.
unsafe impl Send for ComCalls {}
impl ComCalls {
    pub fn new(resources: Arc<Resources>) -> Self {
        Self {
            resources,
            task: std::ptr::null_mut(),
            joined: false,
        }
    }
}
pub(crate) fn join_mmcss(
    stats: &DeviceStats,
    mut join: impl FnMut(&[u16]) -> Result<HANDLE, u32>,
) -> HANDLE {
    for (name, outcome) in [(&PRO_AUDIO[..], 1), (&AUDIO[..], 2)] {
        match join(name) {
            Ok(handle) => {
                stats.mmcss.store(outcome, Ordering::Release);
                return handle;
            }
            Err(error) => stats.mmcss_error.store(error, Ordering::Relaxed),
        }
    }
    stats.mmcss_refusals.fetch_add(1, Ordering::Relaxed);
    stats.mmcss.store(3, Ordering::Release);
    std::ptr::null_mut()
}
// SAFETY: WASAPI supplies the requested frames in the initialized stream layout
// and keeps each acquired buffer valid until its matching ReleaseBuffer call.
unsafe impl DeviceCalls for ComCalls {
    fn enter(&mut self, stats: &DeviceStats) -> Result<(), u32> {
        // SAFETY: This owned thread joins the MTA; leave balances both S_OK and S_FALSE.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_err() {
            return Err(hr.0 as u32);
        }
        self.joined = true;
        let mut index = 0;
        self.task = join_mmcss(stats, |name| {
            // SAFETY: Static NUL-terminated task name and a valid output integer.
            let handle = unsafe { AvSetMmThreadCharacteristicsW(name.as_ptr(), &mut index) };
            if handle.is_null() {
                // SAFETY: Retrieves this thread's last failed MMCSS call's error.
                Err(hresult_from_win32(unsafe { GetLastError() }))
            } else {
                Ok(handle)
            }
        });
        Ok(())
    }
    fn leave(&mut self) {
        if !self.task.is_null() {
            // SAFETY: The task was joined on this thread and has not yet been reverted.
            unsafe { AvRevertMmThreadCharacteristics(self.task) };
            self.task = std::ptr::null_mut();
        }
        if self.joined {
            // SAFETY: Balances successful CoInitializeEx on this thread, including S_FALSE.
            unsafe { CoUninitialize() };
            self.joined = false;
        }
    }
    fn wait(&mut self, timeout_ms: u32) -> Wake {
        let handles = [
            self.resources.stop.as_raw_handle(),
            self.resources.device_raw,
        ];
        // SAFETY: Both events remain owned by control until after this thread is joined.
        match unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, timeout_ms) } {
            WAIT_OBJECT_0 => Wake::Stop,
            n if n == WAIT_OBJECT_0 + 1 => Wake::Event,
            WAIT_TIMEOUT => Wake::Timeout,
            WAIT_FAILED => {
                // SAFETY: Retrieves this thread's failed wait error without allocation.
                Wake::Failed(hresult_from_win32(unsafe { GetLastError() }))
            }
            _ => Wake::Failed(0x80004005),
        }
    }
    fn padding(&mut self) -> Result<u32, u32> {
        let mut padding = 0;
        let client = &self.resources.client;
        // SAFETY: Live MTA interface and aligned output. Raw HRESULT avoids GetErrorInfo.
        let hr = unsafe {
            (Interface::vtable(client).GetCurrentPadding)(Interface::as_raw(client), &mut padding)
        };
        if hr.is_err() {
            Err(hr.0 as u32)
        } else {
            Ok(padding)
        }
    }
    fn get_buffer(&mut self, frames: u32) -> Result<*mut u8, u32> {
        let mut data = std::ptr::null_mut();
        let render = &self.resources.render;
        // SAFETY: Live MTA interface; caller releases a successful acquisition before another.
        let hr = unsafe {
            (Interface::vtable(render).GetBuffer)(Interface::as_raw(render), frames, &mut data)
        };
        if hr.is_err() {
            Err(hr.0 as u32)
        } else {
            Ok(data)
        }
    }
    fn release_buffer(&mut self, frames: u32) -> Result<(), u32> {
        let render = &self.resources.render;
        // SAFETY: Releases the buffer acquired by this thread, with the same frame count.
        let hr = unsafe {
            (Interface::vtable(render).ReleaseBuffer)(Interface::as_raw(render), frames, 0)
        };
        if hr.is_err() {
            Err(hr.0 as u32)
        } else {
            Ok(())
        }
    }
}
pub struct EndpointRealtime<C: DeviceCalls = ComCalls> {
    calls: C,
    buffer_frames: u32,
    channels: u16,
    stats: Arc<DeviceStats>,
}
impl<C: DeviceCalls> EndpointRealtime<C> {
    pub(crate) fn new(
        calls: C,
        buffer_frames: u32,
        channels: u16,
        stats: Arc<DeviceStats>,
    ) -> Self {
        Self {
            calls,
            buffer_frames,
            channels,
            stats,
        }
    }
}
impl<C: DeviceCalls> RealtimeOutput for EndpointRealtime<C> {
    fn enter_thread(&mut self) -> Result<(), u32> {
        self.calls.enter(&self.stats)
    }
    fn leave_thread(&mut self) {
        self.calls.leave();
    }
    fn wait(&mut self) -> WaitResult {
        let mut empty = 0;
        loop {
            match self.calls.wait(WAIT_SLICE_MS) {
                Wake::Stop => return WaitResult::Stopped,
                Wake::Failed(code) => return WaitResult::Failed(code),
                Wake::Timeout => {
                    empty += 1;
                    if let Err(code) = self.calls.padding() {
                        return WaitResult::Failed(code);
                    }
                    if empty >= EMPTY_SLICES {
                        return WaitResult::Failed(0x800705B4);
                    }
                }
                Wake::Event => {
                    empty = 0;
                    let padding = match self.calls.padding() {
                        Ok(p) => p,
                        Err(c) => return WaitResult::Failed(c),
                    };
                    self.stats.padding.store(padding, Ordering::Relaxed);
                    if padding == 0 {
                        self.stats.starvation.fetch_add(1, Ordering::Relaxed);
                    }
                    let frames = self.buffer_frames.saturating_sub(padding);
                    if frames != 0 {
                        return WaitResult::Frames(frames as usize);
                    }
                }
            }
        }
    }
    fn write(&mut self, samples: &[f32]) -> Result<(), u32> {
        if self.channels == 0 || !samples.len().is_multiple_of(usize::from(self.channels)) {
            return Err(0x80070057);
        }
        if samples.is_empty() {
            return Ok(());
        }
        let frames = u32::try_from(samples.len() / usize::from(self.channels))
            .map_err(|_| 0x80070057_u32)?;
        let data = self.calls.get_buffer(frames)?;
        // SAFETY: A successful GetBuffer supplies frames * channels * sizeof(f32) writable bytes.
        // Byte copying imposes no alignment on the device pointer; the buffers do not overlap.
        unsafe {
            core::ptr::copy_nonoverlapping(
                samples.as_ptr().cast::<u8>(),
                data,
                core::mem::size_of_val(samples),
            )
        };
        self.calls.release_buffer(frames)
    }
}
