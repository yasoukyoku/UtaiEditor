// SPDX-License-Identifier: GPL-3.0-or-later
//! The records in the crash folder: what is known about each crash, beside its dump or alone with the reason why there is
//! none. The same for a process that hung. A record is written when the end of its process is known, or when the process
//! outlived its panic or the dump of its hang. Only a later start may add a dump to it that was finished too late.
use super::{
    files::Files,
    outside::Hang,
    reason::{absence, request_of_the_end},
    requests::{Failure, Outcome, Refusal, Request},
    turns::Turns,
};
use crate::runtime::error;
use serde_json::{Value, json};
use std::{
    io,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Instant, SystemTime},
};
use utai_crash_format::{DumpAbsence, Trigger, filetime};
use utai_errors::ErrorCode;
use utai_log::Level;
use utai_protocol::types::{self, DumpMetadata, DumpTrigger, EndClass, Role};
use utai_supervise::{exit_code_name, exit_code_text};

/// The crash folder.
pub struct Crashes {
    pub files: Files,
    /// Whether no other guardian used the folder when this one started.
    pub alone: bool,
    /// Held while crashes are let go and old ones removed.
    pub trimming: Mutex<()>,
    /// For those who write dumps into it.
    pub turns: Arc<Turns>,
}

/// How whoever does something in the crash folder writes into the log: level, event, message, fields and code.
pub type Say<'a> = &'a dyn Fn(Level, &str, &str, Value, Option<&str>);

/// The process of a crash.
pub struct Who {
    pub role: String,
    pub instance: String,
    pub pid: u32,
    /// `None`: only its dump is left of it, which does not tell.
    pub process_start_time: Option<String>,
}

/// How a process ended.
pub struct End {
    /// `None`: Windows did not tell it.
    pub exit_code: Option<u32>,
    /// `None` without an exit code: such an end has no class.
    pub class: Option<EndClass>,
    /// Whether the process could reach a dump server around its end.
    pub served: bool,
}

/// What a record tells about a dump: who wanted it, and what became of that.
pub struct Wanted<'a> {
    time: u64,
    trigger: DumpTrigger,
    exception_code: Option<u32>,
    panic_message: Option<&'a str>,
    outcome: &'a Outcome,
}

impl<'a> From<&'a Request> for Wanted<'a> {
    fn from(request: &'a Request) -> Self {
        let asked = &request.announcement;
        let (trigger, panic_message) = match asked.trigger {
            Trigger::CrashHandler => (DumpTrigger::CrashHandler, None),
            Trigger::PanicHook => (DumpTrigger::PanicHook, Some(request.text.as_str())),
        };
        Self {
            time: asked.request_time,
            trigger,
            exception_code: Some(asked.exception_code),
            panic_message,
            outcome: &request.outcome,
        }
    }
}

impl<'a> From<&'a Hang> for Wanted<'a> {
    fn from(hang: &'a Hang) -> Self {
        Self {
            time: hang.time,
            trigger: DumpTrigger::HangWatchdog,
            exception_code: None,
            panic_message: None,
            outcome: &hang.outcome,
        }
    }
}

/// What the requests of a process add to its end.
pub struct Ending {
    pub class: Option<EndClass>,
    pub dump_path: Option<PathBuf>,
    pub no_dump_reason: Option<DumpAbsence>,
}

impl Crashes {
    pub fn new(folder: PathBuf, alone: bool) -> Self {
        Self {
            files: Files::new(folder),
            alone,
            trimming: Mutex::default(),
            turns: Arc::default(),
        }
    }

    /// Writes a record for each request of a process that has ended, unless it has one, and for a crash without a request.
    /// `hangs` are the dumps from outside that have none yet, because the process ended before they were finished.
    pub fn ended(
        &self,
        who: &Who,
        mut end: End,
        requests: &[Request],
        hangs: &[Hang],
        log_tail: &[String],
        say: Say<'_>,
    ) -> Ending {
        // The callback runs only in a crash, whatever code the process then ends with. But another process can have sent a
        // request that did not pass the check. An end without a code has no class, also that of a process that crashed.
        if end.exit_code.is_some() && requests.iter().any(|request| {
            request.announcement.trigger == Trigger::CrashHandler
                && !matches!(request.outcome, Outcome::Refused(why) if why != Refusal::ProcessEnded)
        }) {
            end.class = Some(EndClass::NativeCrash);
        }
        let request = request_of_the_end(requests, end.exit_code);
        let no_dump_reason = absence(
            request.map(|request| &request.outcome),
            end.exit_code,
            end.served,
        );
        let asked = requests.iter().filter(|request| !request.recorded);
        for wanted in asked.map(Wanted::from).chain(hangs.iter().map(Into::into)) {
            self.record(who, Some(wanted), Some(&end), log_tail, say);
        }
        if request.is_none() && no_dump_reason.is_some() {
            self.record(who, None, Some(&end), log_tail, say);
        }
        self.let_go(who.pid, say);
        let last_dump = |trigger| {
            requests.iter().rev().find_map(|request| {
                let Outcome::Written { file, .. } = &request.outcome else {
                    return None;
                };
                (request.announcement.trigger == trigger).then(|| self.files.folder().join(file))
            })
        };
        Ending {
            dump_path: last_dump(Trigger::CrashHandler).or_else(|| last_dump(Trigger::PanicHook)),
            class: end.class,
            no_dump_reason,
        }
    }

    /// Writes one record. `end` is `None` for a process that lives on, or whose end nobody waits for.
    pub fn record(
        &self,
        who: &Who,
        wanted: Option<Wanted<'_>>,
        end: Option<&End>,
        log_tail: &[String],
        say: Say<'_>,
    ) {
        let exit_code = end.and_then(|end| end.exit_code);
        let wanted = wanted.as_ref();
        let outcome = wanted.map(|wanted| wanted.outcome);
        let absence = absence(outcome, exit_code, end.is_some_and(|end| end.served));
        let dump = match outcome {
            Some(Outcome::Written { file, bytes }) => Some((file, *bytes)),
            _ => None,
        };
        let metadata = DumpMetadata {
            role: Role(who.role.clone()),
            instance: Some(who.instance.clone()),
            pid: who.pid,
            process_start_time: who.process_start_time.clone(),
            exit_code: exit_code.map(exit_code_text),
            exit_code_name: exit_code.map(|code| exit_code_name(code).into()),
            end_class: end.and_then(|end| end.class.clone()),
            exception_code: wanted
                .and_then(|wanted| wanted.exception_code)
                .map(exit_code_text),
            trigger: wanted.map(|wanted| wanted.trigger.clone()),
            panic_message: wanted
                .and_then(|wanted| wanted.panic_message)
                .map(Into::into),
            log_tail: log_tail.into(),
            dump_file: dump.map(|(file, _)| file.clone()),
            dump_bytes: dump.map(|(_, bytes)| bytes),
            no_dump_reason: absence.map(in_the_contract),
            no_dump_detail: outcome.and_then(|outcome| match outcome {
                Outcome::Refused(why) => Some(why.name().into()),
                Outcome::Failed(failure) | Outcome::Interrupted(failure) => {
                    Some(failure.to_string())
                }
                Outcome::Accepted | Outcome::Written { .. } => None,
            }),
        };
        let written = serde_json::to_vec_pretty(&metadata)
            .map_err(Into::into)
            .and_then(|record| match dump {
                Some((file, _)) => self.files.record_beside(file, &record),
                None => {
                    let time =
                        wanted.map_or_else(|| filetime(SystemTime::now()), |wanted| wanted.time);
                    self.files
                        .record_alone(&who.instance, time, who.pid, &record)
                }
            });
        if let Err(cause) = written {
            self.record_failed(who, &cause, say);
        }
    }

    pub fn record_failed(&self, who: &Who, cause: &io::Error, say: Say<'_>) {
        let failure = Failure::new("write the record", cause);
        let error = error(
            ErrorCode::StorageCannotWrite,
            json!({"path": self.files.folder(), "os_error": failure.os_error}),
            format!("{failure}."),
        );
        say(
            Level::Error,
            "crash.recordFailed",
            "The record of a crash could not be written.",
            json!({"role": who.role, "instance": who.instance, "pid": who.pid, "error": error}),
            Some(&error.code),
        );
    }
}

/// Says that a dump has its name. `fields` tell whose it is and why there is one.
pub fn say_written(mut fields: Value, file: &str, bytes: u64, begun: Instant, say: Say<'_>) {
    fields["file"] = file.into();
    fields["dumpBytes"] = bytes.into();
    fields["ms"] = (begun.elapsed().as_millis() as u64).into();
    say(
        Level::Info,
        "crash.dumpWritten",
        "A dump was written.",
        fields,
        None,
    );
}

pub fn say_failed(role: &str, mut fields: Value, failure: &Failure, say: Say<'_>) {
    let error = error(
        ErrorCode::CrashDumpFailed,
        json!({"role": role, "call": failure.call, "os_error": failure.os_error}),
        format!("{failure}."),
    );
    fields["error"] = json!(error);
    say(
        Level::Error,
        "crash.dumpFailed",
        "A dump could not be written.",
        fields,
        Some(&error.code),
    );
}

fn in_the_contract(absence: DumpAbsence) -> types::DumpAbsence {
    match absence {
        DumpAbsence::NoChannel => types::DumpAbsence::NoChannel,
        DumpAbsence::NotRequested => types::DumpAbsence::NotRequested,
        DumpAbsence::Refused => types::DumpAbsence::Refused,
        DumpAbsence::Interrupted => types::DumpAbsence::Interrupted,
        DumpAbsence::WriteFailed => types::DumpAbsence::WriteFailed,
        DumpAbsence::NotStarted => types::DumpAbsence::NotStarted,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crash::tests::Folder;
    use std::fs;
    use utai_crash_format::{Announcement, PANIC_DUMP_CODE, TICKS_PER_MS, parse_stem, stem};

    /// Now, as exactly as a name has it. The record of an older crash would not stay.
    fn this_moment() -> u64 {
        filetime(SystemTime::now()) / TICKS_PER_MS * TICKS_PER_MS
    }

    fn who() -> Who {
        Who {
            role: "a role".into(),
            instance: "first".into(),
            pid: 7,
            process_start_time: Some("9".into()),
        }
    }

    fn request(trigger: Trigger, time: u64, outcome: Outcome) -> Request {
        let announcement = Announcement {
            trigger,
            pid: 7,
            thread_id: 8,
            process_start_time: 9,
            request_time: time,
            exception_code: PANIC_DUMP_CODE,
        };
        Request::new(announcement, "the text".into(), outcome)
    }

    fn end(code: u32, class: Option<EndClass>) -> End {
        End {
            exit_code: Some(code),
            class,
            served: true,
        }
    }

    /// The records by the names of their files, which is also in the order of the requests.
    fn records(crashes: &Crashes) -> Vec<(String, Value)> {
        let mut records: Vec<_> = fs::read_dir(crashes.files.folder())
            .into_iter()
            .flatten()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().unwrap() == "json")
            .map(|path| {
                let bytes = fs::read(&path).unwrap();
                // Nothing in it is outside the contract.
                let (_, ignored): (DumpMetadata, _) =
                    utai_protocol::runtime::decode("DumpMetadata", &bytes).unwrap();
                assert_eq!(ignored, 0);
                (
                    path.file_name().unwrap().to_str().unwrap().to_owned(),
                    serde_json::from_slice(&bytes).unwrap(),
                )
            })
            .collect();
        records.sort_by(|(one, _), (two, _)| one.cmp(two));
        records
    }

    #[test]
    fn each_request_of_an_ended_process_has_a_record_with_the_end() {
        let folder = Folder::new();
        let crashes = Crashes::new(folder.path.join("crash"), true);
        let time = this_moment();
        let (file, part) = crashes.files.create("first", time + 50_000, 7).unwrap();
        drop(file);
        let dump = crashes.files.publish(&part, "first", time + 50_000, 7);
        let dump = dump.unwrap();
        let mut old = request(
            Trigger::PanicHook,
            time,
            Outcome::Written {
                file: "old.dmp".into(),
                bytes: 1,
            },
        );
        old.recorded = true;
        let requests = [
            old,
            request(
                Trigger::PanicHook,
                time + 50_000,
                Outcome::Written {
                    file: dump.clone(),
                    bytes: 2,
                },
            ),
            request(
                Trigger::PanicHook,
                time + 100_000,
                Outcome::Refused(Refusal::PanicLimit),
            ),
        ];
        let tail = ["last line".to_owned()];
        let panicked = end(101, Some(EndClass::NativeCrash));
        let ending = crashes.ended(&who(), panicked, &requests, &[], &tail, &folder.say());
        assert_eq!(ending.class, Some(EndClass::NativeCrash));
        assert_eq!(ending.dump_path, Some(crashes.files.folder().join(&dump)));
        assert_eq!(ending.no_dump_reason, None);
        assert_eq!(folder.own_lines(), [json!(null); 0]);
        // The panic that ended it has its record, so the end has no other.
        let records = records(&crashes);
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].0, dump.replace(".dmp", ".json"));
        assert_eq!(
            records[0].1,
            json!({
                "role": "a role", "instance": "first", "pid": 7, "processStartTime": "9",
                "exitCode": "0x00000065", "exitCodeName": "RUST_PANIC_EXIT", "endClass": "nativeCrash",
                "exceptionCode": "0x20550020", "trigger": "panicHook", "panicMessage": "the text",
                "logTail": ["last line"], "dumpFile": dump, "dumpBytes": 2,
            })
        );
        assert_eq!(records[1].1["noDumpReason"], "refused");
        assert_eq!(records[1].1["noDumpDetail"], "panicLimit");
        assert_eq!(records[1].1["exitCode"], "0x00000065");
        let name = records[1].0.strip_suffix(".json").unwrap();
        assert_eq!(parse_stem(name).unwrap().filetime, time + 100_000);
    }

    #[test]
    fn a_crash_without_a_request_has_a_record_of_its_own_and_another_end_has_none() {
        let folder = Folder::new();
        let crashes = Crashes::new(folder.path.join("crash"), true);
        let before = filetime(SystemTime::now());
        for (code, class) in [
            (0, EndClass::SilentExit),
            (7, EndClass::ErrorExit),
            (1, EndClass::ErrorExit),
            (0xC000_0354, EndClass::ErrorExit),
        ] {
            let end = end(code, Some(class.clone()));
            let ending = crashes.ended(&who(), end, &[], &[], &[], &folder.say());
            assert_eq!(ending.class, Some(class));
            assert_eq!((ending.dump_path, ending.no_dump_reason), (None, None));
        }
        assert!(!crashes.files.folder().exists());
        let crash = end(0xC000_0409, Some(EndClass::NativeCrash));
        let ending = crashes.ended(&who(), crash, &[], &[], &[], &folder.say());
        assert_eq!(ending.no_dump_reason, Some(DumpAbsence::NotRequested));
        let records = records(&crashes);
        assert_eq!(records.len(), 1);
        let name = parse_stem(records[0].0.strip_suffix(".json").unwrap()).unwrap();
        assert_eq!((name.instance.as_str(), name.pid), ("first", 7));
        assert!(name.filetime + 10_000 > before && name.filetime <= filetime(SystemTime::now()));
        assert_eq!(
            records[0].1,
            json!({
                "role": "a role", "instance": "first", "pid": 7, "processStartTime": "9",
                "exitCode": "0xC0000409", "exitCodeName": "STATUS_STACK_BUFFER_OVERRUN", "endClass": "nativeCrash",
                "logTail": [], "noDumpReason": "notRequested",
            })
        );
    }

    #[test]
    fn a_hang_has_a_record_of_its_own_with_the_end_or_without_one() {
        let folder = Folder::new();
        let crashes = Crashes::new(folder.path.join("crash"), true);
        let time = this_moment();
        let (_, part) = crashes.files.create("first", time, 7).unwrap();
        let file = crashes.files.publish(&part, "first", time, 7).unwrap();
        let lives = Hang {
            time,
            outcome: Outcome::Written {
                file: file.clone(),
                bytes: 3,
            },
        };
        let wanted = Some((&lives).into());
        crashes.record(&who(), wanted, None, &["last".into()], &folder.say());
        let failure = Failure::new("test", &std::io::Error::from_raw_os_error(5));
        let ends = Hang {
            time: time + TICKS_PER_MS,
            outcome: Outcome::Interrupted(failure),
        };
        // Somebody ended it, which is no crash.
        let killed = end(1, Some(EndClass::ErrorExit));
        let ending = crashes.ended(&who(), killed, &[], &[ends], &[], &folder.say());
        assert_eq!(ending.class, Some(EndClass::ErrorExit));
        assert_eq!((ending.dump_path, ending.no_dump_reason), (None, None));
        let records = records(&crashes);
        let records: Vec<_> = records.iter().map(|(_, record)| record).collect();
        assert_eq!(
            records,
            [
                &json!({
                    "role": "a role", "instance": "first", "pid": 7, "processStartTime": "9",
                    "trigger": "hangWatchdog", "logTail": ["last"], "dumpFile": file, "dumpBytes": 3,
                }),
                &json!({
                    "role": "a role", "instance": "first", "pid": 7, "processStartTime": "9",
                    "exitCode": "0x00000001", "exitCodeName": "unknown", "endClass": "errorExit",
                    "trigger": "hangWatchdog", "logTail": [], "noDumpReason": "interrupted",
                    "noDumpDetail": "test failed: os error 5",
                }),
            ]
        );
        // Nothing of it has to stay any more.
        assert!(crashes.files.held().is_empty());
    }

    #[test]
    fn a_new_record_makes_an_old_one_go() {
        let folder = Folder::new();
        let crashes = Crashes::new(folder.path.join("crash"), true);
        fs::create_dir(crashes.files.folder()).unwrap();
        let old = crashes.files.folder().join(stem("old", 0, 7) + ".json");
        fs::write(&old, b"{}").unwrap();
        let crash = end(0xC000_0005, Some(EndClass::NativeCrash));
        crashes.ended(&who(), crash, &[], &[], &[], &folder.say());
        assert!(!old.exists());
        assert_eq!(records(&crashes).len(), 1);
        assert_eq!(folder.own_lines()[0]["evt"], "crash.folderTrimmed");
    }

    #[test]
    fn a_process_whose_callback_ran_crashed_whatever_its_code_says() {
        let folder = Folder::new();
        let crashes = Crashes::new(folder.path.join("crash"), true);
        let failure = Failure::new("test", &std::io::Error::from_raw_os_error(5));
        let refused = Outcome::Refused(Refusal::UnknownProcess);
        let time = this_moment();
        for (trigger, outcome, class) in [
            (
                Trigger::CrashHandler,
                Outcome::Failed(failure.clone()),
                Some(EndClass::NativeCrash),
            ),
            (
                Trigger::CrashHandler,
                Outcome::Accepted,
                Some(EndClass::NativeCrash),
            ),
            (
                Trigger::CrashHandler,
                Outcome::Refused(Refusal::ProcessEnded),
                Some(EndClass::NativeCrash),
            ),
            // Another process can have sent it.
            (Trigger::CrashHandler, refused, Some(EndClass::SilentExit)),
            (
                Trigger::PanicHook,
                Outcome::Failed(failure),
                Some(EndClass::SilentExit),
            ),
        ] {
            let request = request(trigger, time, outcome);
            let end = end(0, Some(EndClass::SilentExit));
            let ending = crashes.ended(&who(), end, &[request], &[], &[], &folder.say());
            assert_eq!(ending.class, class);
        }
        let records = records(&crashes);
        assert_eq!(records[0].1["noDumpReason"], "writeFailed");
        assert_eq!(records[0].1["noDumpDetail"], "test failed: os error 5");
        assert_eq!(records[1].1["noDumpReason"], "interrupted");
        assert_eq!(records[2].1["noDumpReason"], "interrupted");
        assert_eq!(records[2].1["noDumpDetail"], "processEnded");
    }

    #[test]
    fn an_end_without_a_code_has_no_class_also_after_a_crash() {
        let folder = Folder::new();
        let crashes = Crashes::new(folder.path.join("crash"), true);
        let request = request(Trigger::CrashHandler, this_moment(), Outcome::Accepted);
        // The guardian no longer waits for the process, or could not read its code.
        let end = End {
            exit_code: None,
            class: None,
            served: true,
        };
        let ending = crashes.ended(&who(), end, &[request], &[], &[], &folder.say());
        assert_eq!(ending.class, None);
        // Its record has neither.
        let records = records(&crashes);
        assert_eq!(records.len(), 1);
        for field in ["exitCode", "endClass"] {
            assert_eq!(records[0].1.get(field), None, "{field}");
        }
    }

    #[test]
    fn the_end_names_the_dump_of_the_crash_before_that_of_a_panic() {
        let folder = Folder::new();
        let crashes = Crashes::new(folder.path.join("crash"), true);
        let written = |trigger, time, file: &str| {
            let file = file.into();
            request(trigger, time, Outcome::Written { file, bytes: 1 })
        };
        // The second thread panicked while the first one had crashed.
        let time = this_moment();
        let requests = [
            written(Trigger::PanicHook, time, "old panic.dmp"),
            written(Trigger::CrashHandler, time + 1, "crash.dmp"),
            written(Trigger::PanicHook, time + 2, "new panic.dmp"),
        ];
        let crash = || end(0xC000_0005, Some(EndClass::NativeCrash));
        let place = crashes.files.folder();
        let ending = crashes.ended(&who(), crash(), &requests, &[], &[], &folder.say());
        assert_eq!(ending.dump_path, Some(place.join("crash.dmp")));
        assert_eq!(ending.no_dump_reason, None);
        // The crash asked for nothing, and the panics before it left their dumps.
        let panics = [&requests[0], &requests[2]].map(Clone::clone);
        let ending = crashes.ended(&who(), crash(), &panics, &[], &[], &folder.say());
        assert_eq!(ending.dump_path, Some(place.join("new panic.dmp")));
        assert_eq!(ending.no_dump_reason, Some(DumpAbsence::NotRequested));
    }

    #[test]
    fn a_record_that_cannot_be_written_is_an_error_and_the_end_is_known_all_the_same() {
        let folder = Folder::new();
        let place = folder.path.join("crash");
        fs::write(&place, b"in the way").unwrap();
        let crashes = Crashes::new(place.clone(), true);
        let crash = end(0xC000_0005, Some(EndClass::NativeCrash));
        let ending = crashes.ended(&who(), crash, &[], &[], &[], &folder.say());
        assert_eq!(ending.no_dump_reason, Some(DumpAbsence::NotRequested));
        let lines = folder.own_lines();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["evt"], "crash.recordFailed");
        assert_eq!(lines[0]["code"], "STORAGE_CANNOT_WRITE");
        let params = &lines[0]["f"]["error"]["params"];
        assert_eq!(params["path"], json!(place));
        assert_ne!(params["os_error"], 0);
    }

    #[test]
    fn a_reason_has_the_same_name_in_the_contract() {
        for absence in DumpAbsence::ALL {
            assert_eq!(json!(in_the_contract(absence)), absence.name());
        }
    }
}
