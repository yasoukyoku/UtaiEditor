// SPDX-License-Identifier: GPL-3.0-or-later
//! What must hold before a key can reach an input method. Everything here only reads.
use crate::{
    End, Failure, Verdict,
    methods::{self, Language, Profile},
};
use serde_json::{Value, json};
use std::ptr;
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    Security::{
        GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL,
        TOKEN_QUERY, TokenIntegrityLevel,
    },
    System::{
        RemoteDesktop::{
            ProcessIdToSessionId, WTS_SESSIONSTATE_LOCK, WTS_SESSIONSTATE_UNLOCK, WTSActive,
            WTSFreeMemory, WTSGetActiveConsoleSessionId, WTSINFOEXW, WTSQuerySessionInformationW,
            WTSSessionInfoEx,
        },
        StationsAndDesktops::{
            CloseDesktop, DESKTOP_READOBJECTS, GetThreadDesktop, GetUserObjectInformationW, HDESK,
            OpenInputDesktop, UOI_NAME,
        },
        Threading::{
            GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, OpenProcess,
            OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
        },
    },
};

#[derive(Clone, Copy, Debug)]
pub struct Session {
    pub own: u32,
    pub console: u32,
    pub state: i32,
    pub flags: u32,
}

/// What was read, each part with the failure if it could not be.
#[derive(Clone, Debug)]
pub struct Seen {
    session: Result<Session, Failure>,
    /// The desktop that gets the input, and that of this thread.
    desktops: Result<[String; 2], Failure>,
    methods: Result<Vec<Profile>, Failure>,
    /// The integrity level of this program, and that of the process that the caller named.
    own: Result<u32, Failure>,
    target: Option<Result<u32, Failure>>,
}

/// One line of the output. `good` is `None` when the fact is not known.
#[derive(Clone, Debug)]
pub struct Fact {
    pub good: Option<bool>,
    line: Value,
}
impl Fact {
    pub fn new(name: &str, good: Option<bool>, mut line: Value) -> Self {
        line["fact"] = name.into();
        line["good"] = good.into();
        Self { good, line }
    }
    pub fn unknown(name: &str, failure: &Failure) -> Self {
        Self::new(name, None, json!({"error": failure.to_string()}))
    }
    pub fn line(&self) -> Value {
        self.line.clone()
    }
}

pub fn run(pid: Option<u32>, print: &mut dyn FnMut(Value)) -> End {
    let facts = judge(&see(pid), &[Language::Ja, Language::Zh]);
    for fact in &facts {
        print(fact.line());
    }
    verdict(&facts)
}

pub fn verdict(facts: &[Fact]) -> End {
    if facts.iter().any(|fact| fact.good == Some(false)) {
        (Verdict::Finding, "a fact is not as it must be".into())
    } else if facts.iter().any(|fact| fact.good.is_none()) {
        (Verdict::CouldNotJudge, "a fact could not be read".into())
    } else {
        (Verdict::Pass, "every fact is as it must be".into())
    }
}

/// Whether somebody works in the session, and whether it is locked.
pub fn of_session(session: &Result<Session, Failure>) -> [Fact; 2] {
    let session = match session {
        Ok(session) => session,
        Err(failure) => return ["session", "lock"].map(|name| Fact::unknown(name, failure)),
    };
    let active = session.state == WTSActive;
    let locked = match session.flags {
        WTS_SESSIONSTATE_LOCK => Some(true),
        WTS_SESSIONSTATE_UNLOCK => Some(false),
        _ => None,
    };
    [
        Fact::new(
            "session",
            Some(active),
            json!({"own": session.own, "console": session.console, "active": active}),
        ),
        Fact::new(
            "lock",
            locked.map(|locked| !locked),
            json!({"locked": locked}),
        ),
    ]
}

pub fn judge(seen: &Seen, languages: &[Language]) -> Vec<Fact> {
    let mut facts = Vec::from(of_session(&seen.session));
    facts.push(match &seen.desktops {
        Ok([input, own]) => Fact::new(
            "desktop",
            Some(input == "Default" && own == "Default"),
            json!({"input": input, "own": own}),
        ),
        Err(failure) => Fact::unknown("desktop", failure),
    });
    for language in languages {
        let mut fact = match &seen.methods {
            Ok(methods) => {
                let listed = methods.iter().find(|listed| listed.is(*language));
                let enabled = listed.is_some_and(|listed| listed.enabled);
                Fact::new(
                    "inputMethod",
                    Some(enabled),
                    json!({"listed": listed.is_some(), "enabled": enabled}),
                )
            }
            Err(failure) => Fact::unknown("inputMethod", failure),
        };
        fact.line["language"] = language.name().into();
        facts.push(fact);
    }
    // Windows drops a key for a window of a higher level without a word, so a named process must have ours.
    let level = |level: u32| format!("0x{level:04X}");
    facts.push(match (&seen.own, &seen.target) {
        (Err(failure), _) | (_, Some(Err(failure))) => Fact::unknown("integrity", failure),
        (Ok(own), None) => Fact::new("integrity", Some(true), json!({"own": level(*own)})),
        (Ok(own), Some(Ok(target))) => Fact::new(
            "integrity",
            Some(own == target),
            json!({"own": level(*own), "target": level(*target)}),
        ),
    });
    facts
}

pub fn see(pid: Option<u32>) -> Seen {
    Seen {
        session: session(),
        desktops: desktops(),
        methods: methods::Methods::new().and_then(|methods| methods.list()),
        // SAFETY: The handle of the own process needs no closing.
        own: integrity(unsafe { GetCurrentProcess() }),
        target: pid.map(|pid| {
            // SAFETY: Opens a process for queries only; the handle is closed below.
            let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
            if process.is_null() {
                return Err(Failure::last("OpenProcess"));
            }
            let level = integrity(process);
            // SAFETY: The handle opened above.
            unsafe { CloseHandle(process) };
            level
        }),
    }
}

pub fn session() -> Result<Session, Failure> {
    let mut own = 0;
    // SAFETY: The id of this process and a writable number.
    if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut own) } == 0 {
        return Err(Failure::last("ProcessIdToSessionId"));
    }
    let mut data = ptr::null_mut();
    let mut bytes = 0;
    // SAFETY: Asks the own server; the answer is freed below.
    let asked = unsafe {
        WTSQuerySessionInformationW(
            ptr::null_mut(),
            own,
            WTSSessionInfoEx,
            &mut data,
            &mut bytes,
        )
    };
    if asked == 0 {
        return Err(Failure::last("WTSQuerySessionInformationW"));
    }
    // SAFETY: The answer to this question is a WTSINFOEXW, and only level 1 of it exists.
    let level = unsafe { (*data.cast::<WTSINFOEXW>()).Data.WTSInfoExLevel1 };
    // SAFETY: The answer from above, which is not used any more.
    unsafe { WTSFreeMemory(data.cast()) };
    Ok(Session {
        own,
        // SAFETY: Takes nothing.
        console: unsafe { WTSGetActiveConsoleSessionId() },
        state: level.SessionState,
        flags: level.SessionFlags as u32,
    })
}

fn desktops() -> Result<[String; 2], Failure> {
    // SAFETY: Opens the desktop only to read its name; it is closed below. Without the right to it, as for the desktop of
    // a locked session, the call fails.
    let input = unsafe { OpenInputDesktop(0, 0, DESKTOP_READOBJECTS) };
    if input.is_null() {
        return Err(Failure::last("OpenInputDesktop"));
    }
    let name = desktop_name(input);
    // SAFETY: The handle opened above.
    unsafe { CloseDesktop(input) };
    // SAFETY: The desktop of this thread, borrowed.
    let own = desktop_name(unsafe { GetThreadDesktop(GetCurrentThreadId()) });
    Ok([name?, own?])
}

fn desktop_name(desktop: HDESK) -> Result<String, Failure> {
    let mut name = [0_u16; 256];
    // SAFETY: A live desktop and a writable buffer with its size in bytes.
    let read = unsafe {
        GetUserObjectInformationW(
            desktop,
            UOI_NAME,
            name.as_mut_ptr().cast(),
            size_of_val(&name) as u32,
            ptr::null_mut(),
        )
    };
    if read == 0 {
        return Err(Failure::last("GetUserObjectInformationW"));
    }
    Ok(crate::text(&name))
}

fn integrity(process: HANDLE) -> Result<u32, Failure> {
    let mut token = ptr::null_mut();
    // SAFETY: A live process handle; the token is closed below.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return Err(Failure::last("OpenProcessToken"));
    }
    // A label with its one-part SID needs far less, and eight-byte parts align it.
    let mut label = [0_u64; 16];
    let mut bytes = 0;
    // SAFETY: A live token and a writable buffer with its size.
    let read = unsafe {
        GetTokenInformation(
            token,
            TokenIntegrityLevel,
            label.as_mut_ptr().cast(),
            size_of_val(&label) as u32,
            &mut bytes,
        )
    };
    let failure = Failure::last("GetTokenInformation");
    // SAFETY: The handle opened above.
    unsafe { CloseHandle(token) };
    if read == 0 {
        return Err(failure);
    }
    // SAFETY: The buffer holds the label and the SID that it points to; the last part of that SID is the level.
    Ok(unsafe {
        let sid = (*label.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        let parts = *GetSidSubAuthorityCount(sid);
        *GetSidSubAuthority(sid, u32::from(parts) - 1)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::RemoteDesktop::{WTS_SESSIONSTATE_UNKNOWN, WTSDisconnected};

    fn good() -> Seen {
        Seen {
            session: Ok(Session {
                own: 1,
                console: 1,
                state: WTSActive,
                flags: WTS_SESSIONSTATE_UNLOCK,
            }),
            desktops: Ok(["Default".into(), "Default".into()]),
            methods: Ok([Language::Ja, Language::Zh].map(Profile::enabled).into()),
            own: Ok(0x2000),
            target: Some(Ok(0x2000)),
        }
    }
    fn answers(seen: &Seen) -> Vec<(String, Option<bool>)> {
        judge(seen, &[Language::Ja, Language::Zh])
            .iter()
            .map(|fact| (fact.line["fact"].as_str().unwrap().into(), fact.good))
            .collect()
    }

    #[test]
    fn good_facts_pass() {
        let facts = judge(&good(), &[Language::Ja, Language::Zh]);
        assert_eq!(facts.len(), 6);
        assert_eq!(verdict(&facts).0, Verdict::Pass);
    }

    #[test]
    fn each_bad_fact_alone_is_found() {
        type Change = fn(&mut Seen);
        let changes: [(usize, Change); 11] = [
            (0, |seen| {
                seen.session.as_mut().unwrap().state = WTSDisconnected;
            }),
            (1, |seen| {
                seen.session.as_mut().unwrap().flags = WTS_SESSIONSTATE_LOCK;
            }),
            (2, |seen| {
                seen.desktops.as_mut().unwrap()[0] = "Winlogon".into();
            }),
            (2, |seen| {
                seen.desktops.as_mut().unwrap()[1] = "utai-drill-1".into();
            }),
            (3, |seen| {
                seen.methods.as_mut().unwrap().remove(0);
            }),
            (3, |seen| seen.methods.as_mut().unwrap()[0].enabled = false),
            (3, |seen| {
                seen.methods.as_mut().unwrap()[0] = Profile::foreign(Language::Ja);
            }),
            (4, |seen| {
                seen.methods.as_mut().unwrap().remove(1);
            }),
            (4, |seen| seen.methods.as_mut().unwrap()[1].enabled = false),
            (5, |seen| seen.target = Some(Ok(0x3000))),
            (5, |seen| seen.own = Ok(0x3000)),
        ];
        for (index, (place, change)) in changes.into_iter().enumerate() {
            let mut seen = good();
            change(&mut seen);
            let mut expected = answers(&good());
            expected[place].1 = Some(false);
            assert_eq!(answers(&seen), expected, "change {index}");
            let facts = judge(&seen, &[Language::Ja, Language::Zh]);
            assert_eq!(verdict(&facts).0, Verdict::Finding, "change {index}");
        }
    }

    #[test]
    fn a_fact_that_cannot_be_read_is_never_a_pass() {
        let failure = Failure {
            call: "call",
            number: 5,
        };
        type Change = fn(&mut Seen, Failure);
        let changes: [(&[usize], Change); 6] = [
            (&[0, 1], |seen, failure| seen.session = Err(failure)),
            (&[1], |seen, _| {
                seen.session.as_mut().unwrap().flags = WTS_SESSIONSTATE_UNKNOWN;
            }),
            (&[2], |seen, failure| seen.desktops = Err(failure)),
            (&[3, 4], |seen, failure| seen.methods = Err(failure)),
            (&[5], |seen, failure| seen.own = Err(failure)),
            (&[5], |seen, failure| seen.target = Some(Err(failure))),
        ];
        for (index, (places, change)) in changes.into_iter().enumerate() {
            let mut seen = good();
            change(&mut seen, failure);
            let mut expected = answers(&good());
            for place in places {
                expected[*place].1 = None;
            }
            assert_eq!(answers(&seen), expected, "change {index}");
            let facts = judge(&seen, &[Language::Ja, Language::Zh]);
            assert_eq!(verdict(&facts).0, Verdict::CouldNotJudge, "change {index}");
        }
    }
}
