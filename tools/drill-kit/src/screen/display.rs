// SPDX-License-Identifier: GPL-3.0-or-later
//! Whether a person at a real screen of one graphics card would see the window. A remote session is composed in another
//! way and can use the same card, so the card alone says too little. Everything here only reads.
use crate::{
    Failure,
    facts::{self, Fact, Session},
};
use serde_json::{Value, json};
use std::{
    mem,
    os::windows::io::{FromRawHandle, OwnedHandle},
    ptr, thread,
    time::{Duration, Instant},
};
use utai_drill_kit::{
    engine,
    processes::{self, Identity},
};
use windows_sys::{
    Win32::{
        Devices::Display::{
            DISPLAYCONFIG_ADAPTER_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_ADAPTER_NAME,
            DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EXTERNAL,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_USB_TUNNEL,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DVI, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HD15,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
            DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS,
            QueryDisplayConfig,
        },
        Foundation::{ERROR_BAD_LENGTH, ERROR_INSUFFICIENT_BUFFER, INVALID_HANDLE_VALUE},
        Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFOEXW},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW,
                TH32CS_SNAPMODULE,
            },
            Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW},
            RemoteDesktop::{
                WTS_CURRENT_SESSION, WTS_INFO_CLASS, WTSClientProtocolType, WTSFreeMemory,
                WTSIsRemoteSession, WTSQuerySessionInformationW,
            },
        },
        UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION},
    },
    w,
};

/// The numbers of a graphics card on its bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Card {
    vendor: u16,
    device: u16,
}
impl Card {
    /// Reads `VENDOR:DEVICE`, both as four hexadecimal digits.
    pub fn parse(text: &str) -> Option<Self> {
        let (vendor, device) = text.split_once(':')?;
        Some(Self {
            vendor: hexadecimal(vendor)?,
            device: hexadecimal(device)?,
        })
    }
    /// The card in the path of a device, or `None` for one that is on no such bus, as in a virtual machine.
    fn of_device(path: &str) -> Option<Self> {
        let after = |name: &str| hexadecimal(path.split_once(name)?.1.get(..4)?);
        Some(Self {
            vendor: after("VEN_")?,
            device: after("DEV_")?,
        })
    }
}
fn hexadecimal(digits: &str) -> Option<u16> {
    let good = digits.len() == 4 && digits.bytes().all(|it| it.is_ascii_hexdigit());
    good.then(|| u16::from_str_radix(digits, 16).ok()).flatten()
}

/// The way from the desktop to one screen.
#[derive(Clone, Copy, Debug)]
struct Output {
    technology: i32,
    card: Option<Card>,
}
impl Output {
    /// Whether it is a cable to a screen, or a screen that is built in.
    fn is_wired(&self) -> bool {
        matches!(
            self.technology,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI
                | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EXTERNAL
                | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
                | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_USB_TUNNEL
                | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DVI
                | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HD15
                | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS
                | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
        )
    }
}

/// What was read, each part with the failure if it could not be.
#[derive(Clone, Debug)]
pub struct Seen {
    session: Result<Session, Failure>,
    /// The session whose picture goes to the screens of the machine.
    glass: Result<u32, Failure>,
    /// What Windows and the parts of Windows that draw say of a remote session.
    remote: Result<u16, Failure>,
    metric: i32,
    /// Zero for the machine's own screen.
    protocol: Result<u16, Failure>,
    /// More than one, if several screens show the same.
    outputs: Result<Vec<Output>, Failure>,
    /// The files that the engine's process for graphics has loaded, once the application runs.
    modules: Option<Result<Vec<String>, String>>,
}

pub fn see(monitor: HMONITOR, shell: Option<Identity>) -> Seen {
    Seen {
        session: facts::session(),
        glass: glass(),
        remote: ask(WTSIsRemoteSession),
        // SAFETY: Plain query.
        metric: unsafe { GetSystemMetrics(SM_REMOTESESSION) },
        protocol: ask(WTSClientProtocolType),
        outputs: outputs(monitor),
        modules: shell.map(graphics_modules),
    }
}

pub fn judge(seen: &Seen, card: Card) -> Vec<Fact> {
    let mut facts = Vec::from(facts::of_session(&seen.session));
    facts.push(match (&seen.session, &seen.glass) {
        (Err(failure), _) | (_, Err(failure)) => Fact::unknown("console", failure),
        (Ok(session), Ok(glass)) => Fact::new(
            "console",
            Some(session.own == session.console && session.own == *glass),
            json!({"own": session.own, "console": session.console, "glass": glass}),
        ),
    });
    let zero = |name, number: &Result<u16, Failure>| match number {
        Ok(number) => Fact::new(name, Some(*number == 0), json!({"number": number})),
        Err(failure) => Fact::unknown(name, failure),
    };
    facts.push(zero("remoteSession", &seen.remote));
    facts.push(Fact::new(
        "remoteMetric",
        Some(seen.metric == 0),
        json!({"number": seen.metric}),
    ));
    facts.push(zero("protocol", &seen.protocol));
    match &seen.outputs {
        Ok(outputs) => {
            let all = |good: fn(&Output, Card) -> bool| {
                Some(!outputs.is_empty() && outputs.iter().all(|output| good(output, card)))
            };
            let technologies: Vec<_> = outputs.iter().map(|output| output.technology).collect();
            facts.push(Fact::new(
                "output",
                all(|output, _| output.is_wired()),
                json!({"technologies": technologies}),
            ));
            facts.push(Fact::new(
                "card",
                all(|output, card| output.card == Some(card)),
                json!({}),
            ));
        }
        Err(failure) => {
            facts.extend(["output", "card"].map(|name| Fact::unknown(name, failure)));
        }
    }
    facts.extend(seen.modules.as_ref().map(|modules| match modules {
        Ok(modules) => driver(modules),
        Err(reason) => Fact::new("driver", None, json!({"error": reason})),
    }));
    facts
}

/// Windows loads the drivers of graphics cards from its store of drivers, and the one that computes everything itself
/// from the folder of the system. All files of NVIDIA's begin alike.
fn driver(modules: &[String]) -> Fact {
    let drivers: Vec<String> = modules
        .iter()
        .map(|path| path.to_ascii_lowercase())
        .filter(|path| path.contains("\\driverstore\\") || path.ends_with("\\d3d10warp.dll"))
        .filter_map(|path| Some(path.rsplit_once('\\')?.1.to_string()))
        .collect();
    let good = !drivers.is_empty() && drivers.iter().all(|file| file.starts_with("nv"));
    Fact::new("driver", Some(good), json!({"files": drivers}))
}

/// The first fact that does not hold, or that is not known.
pub fn refusal(facts: &[Fact]) -> Option<String> {
    let bad = facts.iter().find(|fact| fact.good != Some(true))?;
    let line: Value = bad.line();
    Some(format!("this is no local screen of the card: {line}"))
}

/// The session that the values in the registry name, which the window manager itself reads.
fn glass() -> Result<u32, Failure> {
    let mut session = 0_u32;
    let mut bytes = 4;
    // SAFETY: Terminated names, and a writable number with its size.
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SYSTEM\\CurrentControlSet\\Control\\Terminal Server"),
            w!("GlassSessionId"),
            RRF_RT_REG_DWORD,
            ptr::null_mut(),
            ptr::from_mut(&mut session).cast(),
            &mut bytes,
        )
    };
    checked("RegGetValueW GlassSessionId", code).map(|()| session)
}

fn checked(call: &'static str, number: u32) -> Result<(), Failure> {
    if number == 0 {
        Ok(())
    } else {
        Err(Failure { call, number })
    }
}

/// A small number of the own session.
fn ask(question: WTS_INFO_CLASS) -> Result<u16, Failure> {
    let mut data = ptr::null_mut();
    let mut bytes = 0;
    // SAFETY: Asks the own server; the answer is freed below.
    let asked = unsafe {
        WTSQuerySessionInformationW(
            ptr::null_mut(),
            WTS_CURRENT_SESSION,
            question,
            &mut data,
            &mut bytes,
        )
    };
    if asked == 0 {
        return Err(Failure::last("WTSQuerySessionInformationW"));
    }
    // SAFETY: The answer has this many bytes and is not used after it is freed.
    let answer = unsafe {
        let answer = std::slice::from_raw_parts(data.cast::<u8>(), bytes as usize).to_vec();
        WTSFreeMemory(data.cast());
        answer
    };
    match answer[..] {
        [low] => Ok(low.into()),
        [low, high] => Ok(u16::from_le_bytes([low, high])),
        _ => Err(Failure {
            call: "WTSQuerySessionInformationW size",
            number: bytes,
        }),
    }
}

fn outputs(monitor: HMONITOR) -> Result<Vec<Output>, Failure> {
    let mut screen = MONITORINFOEXW::default();
    screen.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: A writable record whose size says that it has the name too.
    if unsafe { GetMonitorInfoW(monitor, ptr::from_mut(&mut screen).cast()) } == 0 {
        return Err(Failure::last("GetMonitorInfoW"));
    }
    let (mut paths, mut modes) = (Vec::new(), Vec::new());
    loop {
        let (mut path_count, mut mode_count) = (0, 0);
        // SAFETY: Writable numbers.
        let code = unsafe {
            GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
        };
        checked("GetDisplayConfigBufferSizes", code)?;
        paths.resize(path_count as usize, Default::default());
        modes.resize(mode_count as usize, Default::default());
        // SAFETY: Writable arrays with their lengths.
        let code = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                ptr::null_mut(),
            )
        };
        // A screen came between the two calls.
        if code == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        checked("QueryDisplayConfig", code)?;
        paths.truncate(path_count as usize);
        break;
    }
    let mut outputs = Vec::new();
    for path in &paths {
        let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                adapterId: path.sourceInfo.adapterId,
                id: path.sourceInfo.id,
            },
            ..Default::default()
        };
        // SAFETY: A complete question with its size; the answer goes into the same record.
        let code = unsafe { DisplayConfigGetDeviceInfo(&mut source.header) };
        checked("DisplayConfigGetDeviceInfo source", code as u32)?;
        if crate::text(&source.viewGdiDeviceName) != crate::text(&screen.szDevice) {
            continue;
        }
        let mut adapter = DISPLAYCONFIG_ADAPTER_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADAPTER_NAME,
                size: size_of::<DISPLAYCONFIG_ADAPTER_NAME>() as u32,
                adapterId: path.targetInfo.adapterId,
                id: 0,
            },
            ..Default::default()
        };
        // SAFETY: As above.
        let code = unsafe { DisplayConfigGetDeviceInfo(&mut adapter.header) };
        checked("DisplayConfigGetDeviceInfo adapter", code as u32)?;
        outputs.push(Output {
            technology: path.targetInfo.outputTechnology,
            card: Card::of_device(&crate::text(&adapter.adapterDevicePath)),
        });
    }
    Ok(outputs)
}

/// The files that the engine's process for graphics has loaded.
fn graphics_modules(shell: Identity) -> Result<Vec<String>, String> {
    let listed = processes::snapshot().map_err(|error| error.to_string())?;
    let kinds =
        processes::tree(&listed, shell)
            .into_iter()
            .filter_map(|Identity { pid, start }| {
                // A process that has just ended is not the one.
                Some((pid, engine::process_type(pid, start).ok()??))
            });
    let pid = for_graphics(kinds).ok_or("the engine has no process for graphics")?;
    modules(pid).map_err(|failure| failure.to_string())
}

fn for_graphics(mut kinds: impl Iterator<Item = (u32, String)>) -> Option<u32> {
    let (pid, _) = kinds.find(|(_, kind)| kind == "gpu-process")?;
    Some(pid)
}

/// Windows cannot list the modules of a process while it loads or frees one, and wants to be asked again then.
fn until_listed<T>(
    limit: Duration,
    mut ask: impl FnMut() -> Result<T, Failure>,
) -> Result<T, Failure> {
    let until = Instant::now() + limit;
    loop {
        match ask() {
            Err(failure) if failure.number == ERROR_BAD_LENGTH && Instant::now() < until => {
                thread::sleep(Duration::from_millis(10));
            }
            answer => return answer,
        }
    }
}

fn modules(pid: u32) -> Result<Vec<String>, Failure> {
    let list = until_listed(Duration::from_secs(5), || {
        // SAFETY: Asks for a list of the modules of a process, which is closed below.
        let list = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid) };
        if list == INVALID_HANDLE_VALUE {
            return Err(Failure::last("CreateToolhelp32Snapshot"));
        }
        Ok(list)
    })?;
    // SAFETY: The new handle from above.
    let _owned = unsafe { OwnedHandle::from_raw_handle(list) };
    let mut module = MODULEENTRY32W {
        dwSize: mem::size_of::<MODULEENTRY32W>() as u32,
        ..Default::default()
    };
    let mut paths = Vec::new();
    // SAFETY: A live list and a writable record with its size.
    let mut more = unsafe { Module32FirstW(list, &mut module) };
    while more != 0 {
        paths.push(crate::text(&module.szExePath));
        // SAFETY: As above.
        more = unsafe { Module32NextW(list, &mut module) };
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::{
        Devices::Display::{
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_VIRTUAL,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_WIRED,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_MIRACAST, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_OTHER,
        },
        Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint},
        System::RemoteDesktop::{
            WTS_SESSIONSTATE_LOCK, WTS_SESSIONSTATE_UNKNOWN, WTS_SESSIONSTATE_UNLOCK, WTSActive,
            WTSDisconnected,
        },
    };

    const CARD: Card = Card {
        vendor: 0x10DE,
        device: 0x1234,
    };
    const NVIDIA: &str =
        r"\Windows\System32\DriverStore\FileRepository\nv_dispi.inf_amd64_0123\nvldumdx.dll";
    const FAILURE: Failure = Failure {
        call: "call",
        number: 5,
    };

    fn good() -> Seen {
        Seen {
            session: Ok(Session {
                own: 1,
                console: 1,
                state: WTSActive,
                flags: WTS_SESSIONSTATE_UNLOCK,
            }),
            glass: Ok(1),
            remote: Ok(0),
            metric: 0,
            protocol: Ok(0),
            outputs: Ok(vec![output(DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI)]),
            modules: Some(Ok(vec![
                r"\Windows\System32\d3d11.dll".into(),
                NVIDIA.into(),
            ])),
        }
    }
    fn output(technology: i32) -> Output {
        Output {
            technology,
            card: Some(CARD),
        }
    }
    fn answers(seen: &Seen) -> Vec<(String, Option<bool>)> {
        judge(seen, CARD)
            .iter()
            .map(|fact| (fact.line()["fact"].as_str().unwrap().into(), fact.good))
            .collect()
    }

    #[test]
    fn a_local_screen_of_the_card_is_not_refused() {
        let mut seen = good();
        assert_eq!(answers(&seen).len(), 9);
        assert_eq!(refusal(&judge(&seen, CARD)), None);
        // Before the application runs, nothing is said about its driver.
        seen.modules = None;
        assert_eq!(answers(&seen).len(), 8);
        assert_eq!(refusal(&judge(&seen, CARD)), None);
        for technology in [0, 4, 5, 6, 10, 11, 18, i32::MIN] {
            seen.outputs = Ok(vec![output(technology)]);
            assert_eq!(refusal(&judge(&seen, CARD)), None, "{technology}");
        }
    }

    /// Each row alone refuses, whatever the others say.
    #[test]
    fn each_bad_fact_alone_refuses() {
        type Change = fn(&mut Seen);
        fn session(seen: &mut Seen) -> &mut Session {
            seen.session.as_mut().unwrap()
        }
        let rows: [(&str, Change); 21] = [
            ("session", |seen| session(seen).state = WTSDisconnected),
            ("lock", |seen| session(seen).flags = WTS_SESSIONSTATE_LOCK),
            ("console", |seen| session(seen).console = 2),
            ("console", |seen| session(seen).own = 2),
            ("console", |seen| seen.glass = Ok(2)),
            ("remoteSession", |seen| seen.remote = Ok(1)),
            ("remoteMetric", |seen| seen.metric = 1),
            ("protocol", |seen| seen.protocol = Ok(2)),
            ("output", |seen| {
                seen.outputs = Ok(vec![output(DISPLAYCONFIG_OUTPUT_TECHNOLOGY_OTHER)]);
            }),
            ("output", |seen| {
                seen.outputs = Ok(vec![output(DISPLAYCONFIG_OUTPUT_TECHNOLOGY_MIRACAST)]);
            }),
            ("output", |seen| {
                seen.outputs = Ok(vec![output(DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_WIRED)]);
            }),
            ("output", |seen| {
                let virtual_one = output(DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_VIRTUAL);
                seen.outputs.as_mut().unwrap().push(virtual_one);
            }),
            ("card", |seen| {
                seen.outputs.as_mut().unwrap()[0].card = None;
            }),
            ("card", |seen| {
                let other = Card::parse("10DE:1235");
                seen.outputs.as_mut().unwrap()[0].card = other;
            }),
            ("card", |seen| {
                let other = Card::parse("1002:1234");
                seen.outputs.as_mut().unwrap()[0].card = other;
            }),
            ("driver", |seen| seen.modules = Some(Ok(Vec::new()))),
            ("driver", |seen| {
                seen.modules.as_mut().unwrap().as_mut().unwrap().pop();
            }),
            ("driver", |seen| {
                let other = NVIDIA.replace("nvldumdx", "other");
                seen.modules.as_mut().unwrap().as_mut().unwrap().push(other);
            }),
            ("driver", |seen| {
                let software = r"\WINDOWS\SYSTEM32\D3D10Warp.dll".into();
                let modules = seen.modules.as_mut().unwrap().as_mut().unwrap();
                modules.push(software);
            }),
            // Not from the store of drivers, so perhaps of another program.
            ("driver", |seen| {
                let elsewhere = r"\Windows\System32\nvapi64.dll".into();
                seen.modules = Some(Ok(vec![elsewhere]));
            }),
            ("output", |seen| {
                let outputs = seen.outputs.as_mut().unwrap();
                outputs[0].technology = DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_VIRTUAL;
            }),
        ];
        for (index, (name, change)) in rows.into_iter().enumerate() {
            let mut seen = good();
            change(&mut seen);
            let mut expected = answers(&good());
            for (row, good) in &mut expected {
                if row == name {
                    *good = Some(false);
                }
            }
            assert_eq!(answers(&seen), expected, "row {index}");
            let reason = refusal(&judge(&seen, CARD)).unwrap();
            assert!(reason.contains(name), "row {index}: {reason}");
        }
        // No screen at all shows the window.
        let mut seen = good();
        seen.outputs = Ok(Vec::new());
        assert!(refusal(&judge(&seen, CARD)).is_some());
    }

    #[test]
    fn a_fact_that_cannot_be_read_refuses_too() {
        type Change = fn(&mut Seen);
        let rows: [(&[&str], Change); 7] = [
            (&["session", "lock", "console"], |seen| {
                seen.session = Err(FAILURE)
            }),
            (&["lock"], |seen| {
                seen.session.as_mut().unwrap().flags = WTS_SESSIONSTATE_UNKNOWN;
            }),
            (&["console"], |seen| seen.glass = Err(FAILURE)),
            (&["remoteSession"], |seen| seen.remote = Err(FAILURE)),
            (&["protocol"], |seen| seen.protocol = Err(FAILURE)),
            (&["output", "card"], |seen| seen.outputs = Err(FAILURE)),
            (&["driver"], |seen| {
                seen.modules = Some(Err("no process".into()));
            }),
        ];
        for (names, change) in rows {
            let mut seen = good();
            change(&mut seen);
            let mut expected = answers(&good());
            for (row, good) in &mut expected {
                if names.contains(&row.as_str()) {
                    *good = None;
                }
            }
            assert_eq!(answers(&seen), expected, "{names:?}");
            assert!(refusal(&judge(&seen, CARD)).is_some(), "{names:?}");
        }
    }

    #[test]
    fn a_card_has_two_numbers_of_four_digits() {
        assert_eq!(Card::parse("10de:1234"), Some(CARD));
        for wrong in [
            "",
            "10de",
            "10de:",
            ":1234",
            "10de:123",
            "10de:12345",
            "0x10de:1234",
            "+0de:1234",
            "10de:1234:1",
            "10de 1234",
        ] {
            assert_eq!(Card::parse(wrong), None, "{wrong}");
        }
        let path = r"\\?\PCI#VEN_10DE&DEV_1234&SUBSYS_00000000&REV_A1#4&0#{0}";
        assert_eq!(Card::of_device(path), Some(CARD));
        assert_eq!(Card::of_device(r"\\?\VMBUS#{0}#{1}"), None);
        assert_eq!(Card::of_device(r"\\?\PCI#VEN_10DE&DEV_12"), None);
    }

    #[test]
    fn the_modules_are_asked_for_again_only_while_they_change() {
        let failure = |number| Failure {
            call: "list",
            number,
        };
        // The errors before the answer, what comes of them, and after how many questions.
        for (errors, expected) in [
            (vec![ERROR_BAD_LENGTH; 3], (Ok(()), 4)),
            (vec![ERROR_BAD_LENGTH, 5], (Err(failure(5)), 2)),
        ] {
            let (mut errors, mut asked) = (errors.into_iter(), 0);
            let answer = until_listed(Duration::from_secs(60), || {
                asked += 1;
                errors.next().map_or(Ok(()), |number| Err(failure(number)))
            });
            assert_eq!((answer, asked), expected);
        }
        let busy = || Err::<(), _>(failure(ERROR_BAD_LENGTH));
        let answer = until_listed(Duration::from_millis(50), busy);
        assert_eq!(answer, busy());
    }

    #[test]
    fn the_driver_is_that_of_the_process_for_graphics() {
        let of = |kinds: &[&str]| for_graphics((1..).zip(kinds.iter().map(|it| it.to_string())));
        assert_eq!(of(&["utility", "renderer", "gpu-process"]), Some(3));
        assert_eq!(of(&["utility", "renderer"]), None);
    }

    /// What it says is not compared: this can be a remote session, a virtual machine or a real screen.
    #[test]
    fn this_machine_can_be_read() {
        // SAFETY: Plain query.
        let primary = unsafe { MonitorFromPoint(Default::default(), MONITOR_DEFAULTTOPRIMARY) };
        let seen = see(primary, None);
        let session = seen.session.as_ref().unwrap();
        assert!(seen.glass.is_ok() && seen.protocol.is_ok(), "{seen:?}");
        if session.state == WTSDisconnected {
            // Windows does not answer everything while nobody is connected. The session itself refuses then.
            assert_eq!(judge(&seen, CARD)[0].good, Some(false), "{seen:?}");
        } else {
            assert!(seen.remote.is_ok(), "{seen:?}");
            // A machine of the CI need not have a screen.
            if cfg!(feature = "machine") {
                assert!(!seen.outputs.as_ref().unwrap().is_empty(), "{seen:?}");
            }
        }
        assert_eq!(judge(&seen, CARD).len(), 8);

        // This process is no engine, but its own modules can be read as those of one.
        let own = modules(std::process::id()).unwrap();
        let has = |name: &str| own.iter().any(|path| path.to_lowercase().ends_with(name));
        assert!(has("\\kernel32.dll") && has("\\user32.dll"), "{own:?}");
    }
}
