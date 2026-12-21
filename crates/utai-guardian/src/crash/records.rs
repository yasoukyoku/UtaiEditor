// SPDX-License-Identifier: GPL-3.0-or-later
//! The records in the crash folder: what is known about each crash, beside its dump or alone with the reason why there is
//! none. A record is written when the end of its process is known, or when the process outlived its panic. Only a later
//! start may add a dump to it that was finished too late.
use super::{
    files::Files,
    reason::{absence, request_of_the_end},
    requests::{Failure, Outcome, Refusal, Request},
};
use crate::runtime::error;
use serde_json::{Value, json};
use std::{io, path::PathBuf, sync::Mutex, time::SystemTime};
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
    pub class: Option<EndClass>,
    /// Whether the process could reach a dump server around its end.
    pub served: bool,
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
        }
    }

    /// Writes a record for each request of a process that has ended, unless it has one, and for a crash without a request.
    pub fn ended(
        &self,
        who: &Who,
        mut end: End,
        requests: &[Request],
        log_tail: &[String],
        say: Say<'_>,
    ) -> Ending {
        // The callback runs only in a crash, whatever code the process then ends with. But another process can have sent a
        // request that did not pass the check.
        if requests.iter().any(|request| {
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
        for request in requests.iter().filter(|request| !request.recorded) {
            self.record(who, Some(request), Some(&end), log_tail, say);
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
        request: Option<&Request>,
        end: Option<&End>,
        log_tail: &[String],
        say: Say<'_>,
    ) {
        let exit_code = end.and_then(|end| end.exit_code);
        let outcome = request.map(|request| &request.outcome);
        let absence = absence(outcome, exit_code, end.is_some_and(|end| end.served));
        let asked = request.map(|request| request.announcement);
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
            exception_code: asked.map(|asked| exit_code_text(asked.exception_code)),
            trigger: asked.map(|asked| match asked.trigger {
                Trigger::CrashHandler => DumpTrigger::CrashHandler,
                Trigger::PanicHook => DumpTrigger::PanicHook,
            }),
            panic_message: request
                .filter(|request| request.announcement.trigger == Trigger::PanicHook)
                .map(|request| request.text.clone()),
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
                    let time = asked
                        .map_or_else(|| filetime(SystemTime::now()), |asked| asked.request_time);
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
        let asked = request(Trigger::PanicHook, time + 50_000, Outcome::Accepted).announcement;
        let (file, part) = crashes.files.create("first", &asked).unwrap();
        drop(file);
        let dump = crashes.files.publish(&part, "first", &asked).unwrap();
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
        let ending = crashes.ended(&who(), end(101, None), &requests, &tail, &folder.say());
        assert_eq!(ending.class, None);
        assert_eq!(ending.dump_path, Some(crashes.files.folder().join(&dump)));
        assert_eq!(ending.no_dump_reason, None);
        assert_eq!(folder.own_lines(), [json!(null); 0]);
        let records = records(&crashes);
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].0, dump.replace(".dmp", ".json"));
        assert_eq!(
            records[0].1,
            json!({
                "role": "a role", "instance": "first", "pid": 7, "processStartTime": "9",
                "exitCode": "0x00000065", "exitCodeName": "unknown", "exceptionCode": "0x20550020",
                "trigger": "panicHook", "panicMessage": "the text", "logTail": ["last line"], "dumpFile": dump,
                "dumpBytes": 2,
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
        for (code, class) in [(0, Some(EndClass::SilentExit)), (7, None), (1, None)] {
            let end = end(code, class.clone());
            let ending = crashes.ended(&who(), end, &[], &[], &folder.say());
            assert_eq!(ending.class, class);
            assert_eq!((ending.dump_path, ending.no_dump_reason), (None, None));
        }
        assert!(!crashes.files.folder().exists());
        let crash = end(0xC000_0409, Some(EndClass::NativeCrash));
        let ending = crashes.ended(&who(), crash, &[], &[], &folder.say());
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
    fn a_new_record_makes_an_old_one_go() {
        let folder = Folder::new();
        let crashes = Crashes::new(folder.path.join("crash"), true);
        fs::create_dir(crashes.files.folder()).unwrap();
        let old = crashes.files.folder().join(stem("old", 0, 7) + ".json");
        fs::write(&old, b"{}").unwrap();
        let crash = end(0xC000_0005, Some(EndClass::NativeCrash));
        crashes.ended(&who(), crash, &[], &[], &folder.say());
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
            let ending = crashes.ended(&who(), end, &[request], &[], &folder.say());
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
        let ending = crashes.ended(&who(), crash(), &requests, &[], &folder.say());
        assert_eq!(ending.dump_path, Some(place.join("crash.dmp")));
        assert_eq!(ending.no_dump_reason, None);
        // The crash asked for nothing, and the panics before it left their dumps.
        let panics = [&requests[0], &requests[2]].map(Clone::clone);
        let ending = crashes.ended(&who(), crash(), &panics, &[], &folder.say());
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
        let ending = crashes.ended(&who(), crash, &[], &[], &folder.say());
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
