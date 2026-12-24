// SPDX-License-Identifier: GPL-3.0-or-later
//! Loopback collection only. All acoustic decisions live in `sound`.
use crate::{Error, sound::Recording};
use serde_json::json;
use std::{
    fs::{self, File, OpenOptions},
    io::{BufWriter, Write},
    path::Path,
};
use utai_audio_wav::{Encoder, SampleFormat, Spec, WavWriter};

fn io_error(call: &'static str, error: std::io::Error) -> Error {
    Error::os(
        "recording files",
        call,
        error.raw_os_error().unwrap_or(0) as u32,
    )
}

/// Create a new output folder and retain both raw packet evidence and stereo WAV.
pub fn write(recording: &Recording, folder: &Path) -> Result<(), Error> {
    fs::create_dir(folder).map_err(|error| io_error("CreateDirectoryW", error))?;
    fs::write(folder.join("recording.json"), json!({"finished":recording.finished,"errors":recording.errors.iter().map(|error|json!({"call":error.call,"number":error.number,"detail":error.to_string()})).collect::<Vec<_>>()}).to_string()).map_err(|error| io_error("WriteFile recording metadata", error))?;
    let channels = usize::from(recording.channels);
    if channels == 0 || recording.rate == 0 {
        return Err(Error::data("recording files", "nonzero recording format"));
    }
    let frames: u64 = recording
        .packets
        .iter()
        .map(|packet| (packet.samples.len() / channels) as u64)
        .sum();
    let spec = Spec {
        sample_rate: recording.rate,
        channels: recording.channels.min(2),
        format: SampleFormat::Float32,
    };
    let mut wav = WavWriter::create(folder.join("loopback.wav"), spec, frames)
        .map_err(|error| io_error("CreateFileW WAV", error))?;
    let file: File = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(folder.join("packets.jsonl"))
        .map_err(|error| io_error("CreateFileW packets", error))?;
    let mut packets = BufWriter::new(file);
    for packet in &recording.packets {
        if !packet.samples.len().is_multiple_of(channels) {
            return Err(Error::data(
                "recording files",
                "complete interleaved frames",
            ));
        }
        let full_samples: std::borrow::Cow<'_, [f32]> = if packet.flags & crate::sound::SILENT != 0
        {
            std::borrow::Cow::Owned(vec![0.0; packet.samples.len()])
        } else {
            std::borrow::Cow::Borrowed(&packet.samples)
        };
        let samples: Vec<_> = full_samples
            .chunks_exact(channels)
            .flat_map(|frame| frame.iter().take(2).copied())
            .collect();
        wav.write_frames(&samples)
            .map_err(|error| io_error("WriteFile WAV", error))?;
        let level = full_samples
            .iter()
            .map(|sample| sample.abs())
            .fold(0.0_f32, f32::max);
        let line = json!({"arrivalQpc": packet.arrival_qpc.to_string(), "deviceHns": packet.device_hns.to_string(),
            "frames": packet.samples.len() / channels, "flags": packet.flags, "level": level,
            "samples": full_samples.as_ref(), "channels": recording.channels, "sampleRateHz": recording.rate,
            "qpcFrequency": recording.frequency, "endpointId": recording.endpoint_id,
            "remote": recording.remote, "finished": recording.finished, "errors":recording.errors.iter().map(|error|error.to_string()).collect::<Vec<_>>()});
        writeln!(packets, "{line}").map_err(|error| io_error("WriteFile packets", error))?;
    }
    wav.finish()
        .map_err(|error| io_error("finish WAV", error))?;
    packets
        .flush()
        .map_err(|error| io_error("flush packets", error))?;
    Ok(())
}

/// Keep collected evidence and append loop, Stop and Reset failures in call order.
pub fn finish_collection(
    mut recording: Recording,
    collected: Result<(), Error>,
    stopped: Result<(), Error>,
    reset: Result<(), Error>,
) -> Recording {
    recording.finished = collected.is_ok() && stopped.is_ok() && reset.is_ok();
    recording.errors.extend(
        [collected.err(), stopped.err(), reset.err()]
            .into_iter()
            .flatten(),
    );
    recording
}

#[cfg(windows)]
mod windows {
    use super::*;
    use crate::sound::Packet;
    use std::{
        marker::PhantomData,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
            mpsc,
        },
        thread,
        time::Duration,
    };
    use wasapi::{
        AudioClient, DeviceEnumerator, Direction, Role, SampleType, StreamMode, WasapiError,
        WaveFormat,
    };
    use windows_sys::Win32::{
        System::{
            Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
            Performance::QueryPerformanceFrequency,
        },
        UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION},
    };

    pub(crate) struct MtaGuard(PhantomData<*const ()>);
    impl MtaGuard {
        pub(crate) fn join() -> Result<Self, Error> {
            // SAFETY: Join this thread's MTA, balanced by this thread's guard.
            let result = unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32) };
            if result < 0 {
                Err(Error::os("recorder", "CoInitializeEx", result as u32))
            } else {
                Ok(Self(PhantomData))
            }
        }
    }
    impl Drop for MtaGuard {
        fn drop(&mut self) {
            // SAFETY: Balance the successful initialization on this same thread.
            unsafe { CoUninitialize() };
        }
    }
    fn wasapi<T>(call: &'static str, result: Result<T, WasapiError>) -> Result<T, Error> {
        result.map_err(|error| match error {
            WasapiError::Windows(error) | WasapiError::RegisterNotifications(error) => {
                Error::os("recorder", call, error.code().0 as u32)
            }
            _ => Error::data(
                call,
                "WASAPI wrapper accepted operation; no native status was supplied",
            ),
        })
    }
    fn counter() -> Result<u64, Error> {
        let mut value = 0;
        // SAFETY: A live writable scalar out pointer.
        if unsafe { windows_sys::Win32::System::Performance::QueryPerformanceCounter(&mut value) }
            == 0
        {
            // SAFETY: Read the error immediately after the failed call.
            return Err(Error::os("recorder", "QueryPerformanceCounter", unsafe {
                windows_sys::Win32::Foundation::GetLastError()
            }));
        }
        Ok(value as u64)
    }

    #[test]
    fn a_wrapper_failure_does_not_invent_a_native_status() {
        let error = wasapi::<()>(
            "IAudioClient Initialize",
            Err(WasapiError::UnsupportedFormat),
        )
        .unwrap_err();
        assert_eq!(error.step, "IAudioClient Initialize");
        assert_eq!(error.number, None);
        assert!(!error.to_string().contains("OS "));
    }

    pub struct Recorder {
        stop: Arc<AtomicBool>,
        result: mpsc::Receiver<Result<Recording, Error>>,
        thread: Option<thread::JoinHandle<()>>,
    }
    impl Recorder {
        /// Records what the default device plays.
        pub fn start() -> Result<Self, Error> {
            Self::with(default_device)
        }
        /// Records what a process and all processes below it play, on any device. Needs Windows 11 or build 20348.
        pub fn of_tree(pid: u32) -> Result<Self, Error> {
            Self::with(move || process_tree(pid))
        }
        fn with(
            open: impl FnOnce() -> Result<Source, Error> + Send + 'static,
        ) -> Result<Self, Error> {
            let stop = Arc::new(AtomicBool::new(false));
            let flag = stop.clone();
            let (ready, wait) = mpsc::channel();
            let (send, result) = mpsc::channel();
            let thread = thread::Builder::new()
                .name("loopback".into())
                .spawn(move || {
                    let captured = collect(open, &flag, &ready);
                    if let Err(error) = &captured {
                        let _ = ready.send(Err(error.clone()));
                    }
                    let _ = send.send(captured);
                })
                .map_err(|error| {
                    Error::os(
                        "recorder",
                        "CreateThread",
                        error.raw_os_error().unwrap_or(0) as u32,
                    )
                })?;
            let mut recorder = Self {
                stop,
                result,
                thread: Some(thread),
            };
            match wait.recv_timeout(Duration::from_secs(5)) {
                Ok(Ok(())) => Ok(recorder),
                Ok(Err(error)) => {
                    let _ = recorder.finish();
                    Err(error)
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let failure=match recorder.finish() {
                        Ok(recording)=>recording.errors.into_iter().next().unwrap_or_else(||Error::data("recorder ready","collector ended before first packet poll; use --output null without a device")),
                        Err(error)=>error,
                    };
                    Err(failure)
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let _ = recorder.finish();
                    Err(Error::timeout(
                        "recorder ready",
                        "first packet poll; use --output null without a device",
                        5000,
                    ))
                }
            }
        }
        pub fn finish(&mut self) -> Result<Recording, Error> {
            self.stop.store(true, Ordering::Release);
            let result = match self.result.recv_timeout(Duration::from_secs(2)) {
                Ok(result) => result,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Err(Error::timeout("recorder end", "collector completion", 2000));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let panicked = self
                        .thread
                        .take()
                        .is_some_and(|thread| thread.join().is_err());
                    return Err(Error::data(
                        "recorder end",
                        if panicked {
                            "collector panicked without sending a recording"
                        } else {
                            "collector ended without sending a recording"
                        },
                    ));
                }
            };
            if let Some(thread) = self.thread.take() {
                thread.join().map_err(|_| {
                    Error::data("recorder end", "collector thread returned without panic")
                })?;
            }
            result
        }
    }
    impl Drop for Recorder {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
        }
    }

    #[test]
    fn ended_collector_is_not_reported_as_a_timeout() {
        let (send, result) = mpsc::channel();
        drop(send);
        let mut recorder = Recorder {
            stop: Arc::new(AtomicBool::new(false)),
            result,
            thread: None,
        };
        let error = recorder.finish().unwrap_err();
        assert!(error.expected.contains("collector ended"));
        assert_eq!(error.limit_ms, 0);
    }

    /// What is recorded, not initialized yet.
    struct Source {
        client: AudioClient,
        format: WaveFormat,
        endpoint_id: String,
    }
    fn default_device() -> Result<Source, Error> {
        let enumerator = wasapi(
            "CoCreateInstance MMDeviceEnumerator",
            DeviceEnumerator::new(),
        )?;
        let device = wasapi(
            "GetDefaultAudioEndpoint Console",
            enumerator.get_default_device_for_role(Direction::Render, Role::Console),
        )?;
        let endpoint_id = wasapi("IMMDevice GetId", device.get_id())?;
        let client = wasapi("IMMDevice Activate IAudioClient", device.get_iaudioclient())?;
        let mix = wasapi("IAudioClient GetMixFormat", client.get_mixformat())?;
        let format = WaveFormat::new(
            32,
            32,
            SampleType::Float,
            mix.get_samplespersec() as usize,
            usize::from(mix.get_nchannels()),
            Some(mix.get_dwchannelmask()),
        );
        Ok(Source {
            client,
            format,
            endpoint_id,
        })
    }
    /// This source has no device and no format of its own, and no answer to the question for its buffer.
    fn process_tree(pid: u32) -> Result<Source, Error> {
        Ok(Source {
            client: wasapi(
                "ActivateAudioInterfaceAsync process loopback",
                AudioClient::new_application_loopback_client(pid, true),
            )?,
            format: WaveFormat::new(32, 32, SampleType::Float, 48_000, 2, None),
            endpoint_id: String::new(),
        })
    }

    fn collect(
        open: impl FnOnce() -> Result<Source, Error>,
        stop: &AtomicBool,
        ready: &mpsc::Sender<Result<(), Error>>,
    ) -> Result<Recording, Error> {
        let _mta = MtaGuard::join()?;
        // SAFETY: Read a scalar system metric without pointer inputs.
        let remote = unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0;
        let Source {
            mut client,
            format,
            endpoint_id,
        } = open()?;
        let channels = format.get_nchannels();
        wasapi(
            "IAudioClient Initialize loopback",
            client.initialize_client(
                &format,
                Direction::Capture,
                StreamMode::EventsShared {
                    autoconvert: true,
                    buffer_duration_hns: 0,
                },
                None,
            ),
        )?;
        let _event = wasapi("IAudioClient SetEventHandle", client.set_get_eventhandle())?;
        let capture = wasapi(
            "IAudioClient GetService IAudioCaptureClient",
            client.get_audiocaptureclient(),
        )?;
        let mut frequency = 0;
        // SAFETY: A valid writable scalar out pointer.
        if unsafe { QueryPerformanceFrequency(&mut frequency) } == 0 {
            // SAFETY: Read this thread's error directly after the failed call.
            return Err(Error::os("recorder", "QueryPerformanceFrequency", unsafe {
                windows_sys::Win32::Foundation::GetLastError()
            }));
        }
        let mut recording = Recording {
            frequency: frequency as u64,
            rate: format.get_samplespersec(),
            channels,
            endpoint_id,
            remote,
            finished: false,
            errors: Vec::new(),
            packets: Vec::new(),
        };
        let mut bytes = Vec::new();
        wasapi("IAudioClient Start", client.start_stream())?;
        let mut first = true;
        let collected = (|| {
            while !stop.load(Ordering::Acquire) {
                let available = wasapi(
                    "IAudioCaptureClient GetNextPacketSize",
                    capture.get_next_packet_size(),
                )?
                .unwrap_or(0);
                if first {
                    let _ = ready.send(Ok(()));
                    first = false;
                }
                if available == 0 {
                    thread::sleep(Duration::from_millis(1));
                    continue;
                }
                bytes.resize(available as usize * usize::from(channels) * 4, 0);
                let (count, info) = wasapi(
                    "IAudioCaptureClient GetBuffer ReleaseBuffer",
                    capture.read_from_device(&mut bytes),
                )?;
                let arrival_qpc = counter()?;
                let length = count as usize * usize::from(channels) * 4;
                let Some(data) = bytes.get(..length) else {
                    return Err(Error::data(
                        "recorder",
                        "a packet of the size that was told",
                    ));
                };
                let samples = data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|bytes| {
                        if info.flags.silent {
                            0.0
                        } else {
                            f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
                        }
                    })
                    .collect();
                recording.packets.push(Packet {
                    arrival_qpc,
                    device_hns: info.timestamp,
                    flags: info.flags.to_u32(),
                    samples,
                });
            }
            Ok(())
        })();
        let stopped = wasapi("IAudioClient Stop", client.stop_stream());
        let reset = wasapi("IAudioClient Reset", client.reset_stream());
        Ok(finish_collection(recording, collected, stopped, reset))
    }
}
#[cfg(windows)]
pub(crate) use windows::MtaGuard;
#[cfg(windows)]
pub use windows::Recorder;
