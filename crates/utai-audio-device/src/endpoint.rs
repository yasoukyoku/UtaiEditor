// SPDX-License-Identifier: GPL-3.0-or-later
//! Control-thread WASAPI ownership, lazy construction and open-stream probes.
use crate::{
    Detail, OpenError, Opened, OutputControl, OutputFormat, hresult_text,
    rt::{
        self,
        endpoint::{ComCalls, EndpointRealtime, Resources},
    },
};
use std::{
    marker::PhantomData,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::Arc,
};
use wasapi::{
    AudioClient, AudioClientProperties, Device, DeviceEnumerator, Direction, Role, SampleType,
    StreamMode, WasapiError, WaveFormat,
};
use windows::{
    Win32::{
        Devices::Properties::{
            DEVPKEY_Device_DriverProvider, DEVPKEY_Device_DriverVersion,
            DEVPKEY_Device_EnumeratorName,
        },
        Foundation::{DEVPROPKEY, PROPERTYKEY},
        Media::Audio::{
            AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            AUDIO_EFFECT_STATE_ON, AudioCategory_Media, IAudioRenderClient, ISpatialAudioClient,
            PKEY_AudioEndpoint_FormFactor,
        },
        System::{
            Com::{
                CLSCTX_ALL, COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize, STGM_READ,
                StructuredStorage::{PROPVARIANT, PropVariantClear},
            },
            Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW},
            Variant::{VT_BOOL, VT_EMPTY, VT_LPWSTR, VT_UI4},
        },
        UI::Shell::PropertiesSystem::IPropertyStore,
    },
    core::{GUID, w},
};
use windows_sys::Win32::{
    Foundation::GetLastError,
    System::Threading::{CreateEventW, ResetEvent, SetEvent},
};
pub const MAX_CHANNELS: u16 = 8;
const INACTIVE: u32 = 0x88890004;
const OTHER_ERROR: u32 = 0x80004005;
const RAW_KEY: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x8943b373_388c_4395_b557_bc6dbaffafdb),
    pid: 2,
};
pub enum EndpointChoice {
    Default,
    Id(String),
}
pub struct MtaGuard {
    _thread: PhantomData<*const ()>,
}
impl MtaGuard {
    pub fn join() -> Result<Self, u32> {
        // SAFETY: Joins this thread; Drop balances either successful return value on this thread.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_err() {
            Err(hr.0 as u32)
        } else {
            Ok(Self {
                _thread: PhantomData,
            })
        }
    }
}
impl Drop for MtaGuard {
    fn drop(&mut self) {
        // SAFETY: This non-Send guard balances one successful join on its creating thread.
        unsafe { CoUninitialize() };
    }
}
pub struct EndpointOutput {
    choice: EndpointChoice,
    stats: Arc<rt::DeviceStats>,
    resources: Option<Arc<Resources>>,
    render: Option<IAudioRenderClient>,
    client: Option<AudioClient>,
    device: Option<Device>,
    enumerator: Option<DeviceEnumerator>,
    buffer_frames: u32,
}
impl EndpointOutput {
    pub fn new(choice: EndpointChoice, stats: Arc<rt::DeviceStats>) -> Self {
        Self {
            choice,
            stats,
            resources: None,
            render: None,
            client: None,
            device: None,
            enumerator: None,
            buffer_frames: 0,
        }
    }
}
fn wasapi_code(error: WasapiError) -> u32 {
    match error {
        WasapiError::Windows(e) => e.code().0 as u32,
        _ => OTHER_ERROR,
    }
}
fn error(step: &'static str, hresult: u32) -> OpenError {
    OpenError { step, hresult }
}
fn step<T>(name: &'static str, result: Result<T, WasapiError>) -> Result<T, OpenError> {
    result.map_err(|e| error(name, wasapi_code(e)))
}
fn win_step<T>(name: &'static str, result: windows::core::Result<T>) -> Result<T, OpenError> {
    result.map_err(|e| error(name, e.code().0 as u32))
}
fn last_error() -> u32 {
    // SAFETY: Reads this thread's last Win32 error.
    rt::hresult_from_win32(unsafe { GetLastError() })
}
fn category(client: &AudioClient) -> Detail {
    match client.set_properties(AudioClientProperties::new().set_category(AudioCategory_Media)) {
        Ok(()) => Detail::Text("Media".into()),
        Err(e) => unknown(wasapi_code(e)),
    }
}
impl OutputControl for EndpointOutput {
    type Realtime = EndpointRealtime;
    fn open(&mut self, _requested: OutputFormat) -> Result<Opened<Self::Realtime>, OpenError> {
        if self.client.is_some() {
            return Err(error("state", 0x80070057));
        }
        let enumerator = step("enumerator", DeviceEnumerator::new())?;
        let device = step(
            "endpoint",
            match &self.choice {
                EndpointChoice::Default => {
                    enumerator.get_default_device_for_role(Direction::Render, Role::Console)
                }
                EndpointChoice::Id(id) => enumerator.get_device(id),
            },
        )?;
        if device.get_direction() != Direction::Render {
            return Err(error("direction", 0x80070057));
        }
        if step("state", device.get_state())? != wasapi::DeviceState::Active {
            return Err(error("state", INACTIVE));
        }
        let mut client = step("activate", device.get_iaudioclient())?;
        let mut category = category(&client);
        let mix = step("mixFormat", client.get_mixformat())?;
        let rate = mix.get_samplespersec();
        let compatible = mix.get_subformat().ok() == Some(SampleType::Float)
            && mix.get_bitspersample() == 32
            && mix.get_validbitspersample() == 32
            && (1..=MAX_CHANNELS).contains(&mix.get_nchannels());
        let (default_period, minimum_period) = step("period", client.get_device_period())?;
        let mut format = if compatible {
            mix.clone()
        } else {
            WaveFormat::new(32, 32, SampleType::Float, rate as usize, 2, Some(3))
        };
        let mut fallback = if compatible {
            Detail::Flag(false)
        } else {
            Detail::Text("format".into())
        };
        let mut autoconvert = !compatible;
        if let Err(e) = client.initialize_client(
            &format,
            Direction::Render,
            StreamMode::EventsShared {
                autoconvert,
                buffer_duration_hns: 0,
            },
            None,
        ) {
            if autoconvert {
                return Err(error("initialize", wasapi_code(e)));
            }
            fallback = Detail::Text(format!("initialize {}", hresult_text(wasapi_code(e))));
            // Initialize may leave a failed client unusable: activate and tag a fresh one.
            client = step("initialize", device.get_iaudioclient())?;
            category = self::category(&client);
            format = WaveFormat::new(32, 32, SampleType::Float, rate as usize, 2, Some(3));
            autoconvert = true;
            step(
                "initialize",
                client.initialize_client(
                    &format,
                    Direction::Render,
                    StreamMode::EventsShared {
                        autoconvert,
                        buffer_duration_hns: 0,
                    },
                    None,
                ),
            )?;
        }
        let device_event = step("eventHandle", client.set_get_eventhandle())?;
        let buffer = step("bufferSize", client.get_buffer_size())?;
        // SAFETY: Client is initialized on this MTA thread; the returned service is owned here.
        let render = win_step("renderClient", unsafe {
            client.as_iaudioclient().GetService::<IAudioRenderClient>()
        })?;
        // SAFETY: Creates a new unnamed manual-reset event without inheritance.
        let raw = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if raw.is_null() {
            return Err(error("stopEvent", last_error()));
        }
        // SAFETY: Transfers the newly created event into its sole owner.
        let stop = unsafe { OwnedHandle::from_raw_handle(raw) };
        let period = ((i128::from(default_period) * i128::from(rate) + 5_000_000) / 10_000_000)
            .max(1) as usize;
        let actual = OutputFormat {
            sample_rate: rate,
            channels: format.get_nchannels(),
            period_frames: period,
        };
        let details = probes(
            &device,
            &client,
            &mix,
            &format,
            fallback,
            category,
            autoconvert,
            default_period,
            minimum_period,
        );
        let device_raw = device_event.as_handle().0;
        let resources = Arc::new(Resources {
            client: client.as_iaudioclient().clone(),
            render: render.clone(),
            _device_event: device_event,
            device_raw,
            stop,
        });
        let realtime = EndpointRealtime::new(
            ComCalls::new(resources.clone()),
            buffer,
            actual.channels,
            self.stats.clone(),
        );
        self.resources = Some(resources);
        self.render = Some(render);
        self.client = Some(client);
        self.device = Some(device);
        self.enumerator = Some(enumerator);
        self.buffer_frames = buffer;
        Ok(Opened {
            format: actual,
            realtime,
            channel_mask: format.get_dwchannelmask(),
            buffer_frames: buffer as usize,
            details,
        })
    }
    fn start(&mut self) -> Result<(), OpenError> {
        let client = self.client.as_ref().ok_or(error("state", 0x80070057))?;
        let resources = self.resources.as_ref().ok_or(error("state", 0x80070057))?;
        step("stop", client.stop_stream())?;
        step("reset", client.reset_stream())?;
        // SAFETY: Control owns the event and the device thread is joined.
        if unsafe { ResetEvent(resources.device_raw) } == 0 {
            return Err(error("events", last_error()));
        }
        // SAFETY: Control owns the event and the device thread is joined.
        if unsafe { ResetEvent(resources.stop.as_raw_handle()) } == 0 {
            return Err(error("events", last_error()));
        }
        let buffer = self.buffer_frames;
        // SAFETY: No outstanding render buffer; full-buffer prefill occurs after Reset.
        let _data = win_step("prefill", unsafe { resources.render.GetBuffer(buffer) })?;
        // SAFETY: Releases the acquired full buffer as silence; no pointer is accessed.
        win_step("prefill", unsafe {
            resources
                .render
                .ReleaseBuffer(buffer, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)
        })?;
        step("start", client.start_stream())
    }
    fn stop(&mut self) -> Result<(), u32> {
        if let Some(resources) = &self.resources {
            // SAFETY: The stop event remains owned here until after the thread is joined.
            if unsafe { SetEvent(resources.stop.as_raw_handle()) } == 0 {
                return Err(last_error());
            }
        }
        Ok(())
    }
    fn close(&mut self) {
        if let Some(client) = &self.client {
            let _ = client.stop_stream();
            let _ = client.reset_stream();
        }
        self.resources = None;
        self.render = None;
        self.client = None;
        self.device = None;
        self.enumerator = None;
        self.buffer_frames = 0;
    }
}
impl Drop for EndpointOutput {
    fn drop(&mut self) {
        self.close();
    }
}
fn unknown(code: u32) -> Detail {
    Detail::Text(format!("unknown (HRESULT {})", hresult_text(code)))
}
fn text_result(result: Result<String, WasapiError>) -> Detail {
    match result {
        Ok(s) => Detail::Text(s),
        Err(e) => unknown(wasapi_code(e)),
    }
}
fn format_text(f: &WaveFormat) -> Detail {
    let kind = match f.get_subformat() {
        Ok(SampleType::Float) => "float",
        Ok(SampleType::Int) => "pcm",
        _ => "other",
    };
    Detail::Text(format!(
        "{} Hz, {} ch, mask 0x{:08X}, {}/{} bit, {}",
        f.get_samplespersec(),
        f.get_nchannels(),
        f.get_dwchannelmask(),
        f.get_bitspersample(),
        f.get_validbitspersample(),
        kind
    ))
}
fn property_key(key: DEVPROPKEY) -> PROPERTYKEY {
    PROPERTYKEY {
        fmtid: key.fmtid,
        pid: key.pid,
    }
}
enum PropertyKind {
    Text,
    Number,
    Flag,
}
fn property(
    store: &windows::core::Result<IPropertyStore>,
    key: &PROPERTYKEY,
    kind: PropertyKind,
) -> Detail {
    let store = match store {
        Ok(s) => s,
        Err(e) => return unknown(e.code().0 as u32),
    };
    // SAFETY: Live store and key on the control MTA thread. Clear below releases the returned value.
    let mut value = match unsafe { store.GetValue(key) } {
        Ok(v) => v,
        Err(e) => return unknown(e.code().0 as u32),
    };
    let result = property_value(&value, kind);
    // SAFETY: GetValue initialized this PROPVARIANT, which has not been cleared before.
    let _ = unsafe { PropVariantClear(&mut value) };
    result
}
fn property_value(value: &PROPVARIANT, kind: PropertyKind) -> Detail {
    // SAFETY: GetValue initialized the tagged union; vt is always in its header.
    let v = unsafe { &value.Anonymous.Anonymous };
    if v.vt == VT_EMPTY {
        return Detail::Text("unknown (absent)".into());
    }
    match kind {
        PropertyKind::Text if v.vt == VT_LPWSTR => {
            // SAFETY: The tag identifies the string pointer member.
            let text = unsafe { v.Anonymous.pwszVal };
            if text.is_null() {
                return Detail::Text("unknown (absent)".into());
            }
            // SAFETY: Non-null VT_LPWSTR is NUL-terminated and valid until PropVariantClear.
            match unsafe { text.to_string() } {
                Ok(s) => Detail::Text(s),
                Err(_) => unknown(OTHER_ERROR),
            }
        }
        PropertyKind::Number if v.vt == VT_UI4 => {
            // SAFETY: The tag identifies the unsigned integer member.
            Detail::Number(i64::from(unsafe { v.Anonymous.ulVal }))
        }
        PropertyKind::Flag if v.vt == VT_BOOL => {
            // SAFETY: The tag identifies the VARIANT_BOOL member.
            Detail::Flag(unsafe { v.Anonymous.boolVal }.as_bool())
        }
        _ => Detail::Text(format!("unknown (type {})", v.vt.0)),
    }
}
fn form_factor(detail: Detail) -> Detail {
    if let Detail::Number(n) = detail {
        let name = match n {
            0 => "RemoteNetworkDevice",
            1 => "Speakers",
            2 => "LineLevel",
            3 => "Headphones",
            4 => "Microphone",
            5 => "Headset",
            6 => "Handset",
            7 => "UnknownDigitalPassthrough",
            8 => "SPDIF",
            9 => "DigitalAudioDisplayDevice",
            10 => "UnknownFormFactor",
            _ => return Detail::Text(format!("value {n}")),
        };
        Detail::Text(name.into())
    } else {
        detail
    }
}
fn windows_build() -> Detail {
    let mut build = [0_u16; 64];
    let mut bytes = std::mem::size_of_val(&build) as u32;
    // SAFETY: Fixed live writable buffer and its byte length; reads only the named registry value.
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(build.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if result.0 != 0 {
        return unknown(rt::hresult_from_win32(result.0));
    }
    let mut ubr = 0_u32;
    let mut bytes = 4;
    // SAFETY: Live DWORD output and length; reads only the named registry value.
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
            w!("UBR"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut ubr as *mut u32).cast()),
            Some(&mut bytes),
        )
    };
    if result.0 != 0 {
        return unknown(rt::hresult_from_win32(result.0));
    }
    let end = build.iter().position(|c| *c == 0).unwrap_or(build.len());
    Detail::Text(format!("{}.{ubr}", String::from_utf16_lossy(&build[..end])))
}
#[allow(clippy::too_many_arguments)]
fn probes(
    device: &Device,
    client: &AudioClient,
    mix: &WaveFormat,
    stream: &WaveFormat,
    fallback: Detail,
    category: Detail,
    autoconvert: bool,
    default_period: i64,
    minimum_period: i64,
) -> Vec<(&'static str, Detail)> {
    // SAFETY: Endpoint is live on this MTA thread; the returned read-only store stays local.
    let store = unsafe { device.as_immdevice().OpenPropertyStore(STGM_READ) };
    let bus = property(
        &store,
        &property_key(DEVPKEY_Device_EnumeratorName),
        PropertyKind::Text,
    );
    let bluetooth = match &bus {
        Detail::Text(s) if s.starts_with("unknown (") => Detail::Text(s.clone()),
        Detail::Text(s) => Detail::Flag(
            ["BTHENUM", "BTHHFENUM", "BTHLEDEVICE"]
                .iter()
                .any(|b| s.eq_ignore_ascii_case(b)),
        ),
        _ => Detail::Flag(false),
    };
    let effects = match client
        .get_audio_effects_manager()
        .and_then(|m| m.get_audio_effects())
    {
        Ok(effects) => {
            let effects = effects.unwrap_or_default();
            Detail::Text(format!(
                "{} effects, {} on",
                effects.len(),
                effects
                    .iter()
                    .filter(|e| e.state == AUDIO_EFFECT_STATE_ON)
                    .count()
            ))
        }
        Err(e) => unknown(wasapi_code(e)),
    };
    // SAFETY: Activation on the live endpoint in the MTA; no activation parameters.
    let spatial = unsafe {
        device
            .as_immdevice()
            .Activate::<ISpatialAudioClient>(CLSCTX_ALL, None)
    };
    let spatial = spatial.and_then(|s| {
        // SAFETY: Live spatial client on the control thread.
        unsafe { s.GetMaxDynamicObjectCount() }
    });
    let spatial = match spatial {
        Ok(n) => Detail::Number(i64::from(n)),
        Err(e) => unknown(e.code().0 as u32),
    };
    let latency = match client.get_stream_latency() {
        Ok(n) => Detail::Number(n),
        Err(e) => unknown(wasapi_code(e)),
    };
    let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
        | if autoconvert {
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
        } else {
            0
        };
    vec![
        ("endpointId", text_result(device.get_id())),
        ("friendlyName", text_result(device.get_friendlyname())),
        (
            "formFactor",
            form_factor(property(
                &store,
                &PKEY_AudioEndpoint_FormFactor,
                PropertyKind::Number,
            )),
        ),
        ("bus", bus),
        ("bluetooth", bluetooth),
        (
            "driverProvider",
            property(
                &store,
                &property_key(DEVPKEY_Device_DriverProvider),
                PropertyKind::Text,
            ),
        ),
        (
            "driverVersion",
            property(
                &store,
                &property_key(DEVPKEY_Device_DriverVersion),
                PropertyKind::Text,
            ),
        ),
        ("mixFormat", format_text(mix)),
        ("streamFormat", format_text(stream)),
        ("streamFlags", Detail::Text(format!("0x{flags:08X}"))),
        ("fallback", fallback),
        ("category", category),
        ("defaultPeriodHns", Detail::Number(default_period)),
        ("minimumPeriodHns", Detail::Number(minimum_period)),
        ("streamLatencyHns", latency),
        (
            "rawSupported",
            property(&store, &RAW_KEY, PropertyKind::Flag),
        ),
        ("effects", effects),
        ("spatialMaxDynamicObjects", spatial),
        (
            "backend",
            Detail::Text("wasapi 0.28.0, windows 0.62.2".into()),
        ),
        ("windowsBuild", windows_build()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT_0, PROPVARIANT_0_0};

    #[test]
    fn a_null_string_property_is_absent() {
        let value = PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_LPWSTR,
                    ..Default::default()
                }),
            },
        };
        assert!(matches!(property_value(&value, PropertyKind::Text),
            Detail::Text(s) if s == "unknown (absent)"));
    }
}
