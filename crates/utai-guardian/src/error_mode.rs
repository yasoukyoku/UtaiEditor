// SPDX-License-Identifier: GPL-3.0-or-later
//! Keeps the crashes of every process in the job away from Windows Error Reporting (ADR-0027 item 6). A process inherits the
//! error mode that does this, but the web engines and other programs that are not ours can set another one.
use crate::{crash::Say, runtime::call_error};
use serde_json::json;
use std::collections::BTreeSet;
use utai_log::Level;
use utai_supervise::{ErrorModes, Job, MemberSkip, RepairedErrorMode, Result};

/// What the log has already. Each pass finds the same again as long as a process goes on changing its mode or refuses the
/// guardian, so a line is written only the first time.
#[derive(Default)]
pub struct Keeper {
    repaired: BTreeSet<Option<String>>,
    failed: BTreeSet<(&'static str, u32)>,
}

impl Keeper {
    /// `is_dumping`: a process that hangs is being dumped, so its clone can be in the job, and the failure of a member says
    /// nothing about a real process. Such a failure is left out, and one that is not that of a clone comes again in a later
    /// pass. A list that cannot be read is not the clone's doing.
    pub fn look(&mut self, job: &Job, is_dumping: bool, say: Say<'_>) {
        self.note(job.repair_error_modes(), is_dumping, say);
    }

    fn note(&mut self, pass: Result<ErrorModes>, is_dumping: bool, say: Say<'_>) {
        let (mut pass, no_list) = match pass {
            Ok(pass) => (pass, None),
            Err(error) => (ErrorModes::default(), Some((None, error))),
        };
        if is_dumping {
            pass.failed.clear();
        }
        for RepairedErrorMode { pid, image_name } in pass.repaired {
            if self.repaired.insert(image_name.clone()) {
                say(
                    Level::Info,
                    "proc.errorModeRepaired",
                    "A process had lost the flag that keeps its crashes away from Windows Error Reporting and got it back.",
                    json!({"imageName": image_name, "pid": pid}),
                    None,
                );
            }
        }
        let failed = pass.failed.into_iter();
        let failed = failed.map(|MemberSkip { pid, error }| (Some(pid), error));
        for (pid, error) in failed.chain(no_list) {
            if self.failed.insert((error.call, error.os_error)) {
                let error = call_error(error);
                say(
                    Level::Warn,
                    "proc.errorModeFailed",
                    "The error mode of a process could not be looked after.",
                    json!({"pid": pid, "error": error}),
                    Some(&error.code),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::cell::RefCell;
    use utai_supervise::Error;

    fn error(call: &'static str, os_error: u32) -> Error {
        Error {
            call,
            os_error,
            cleanup: vec![],
        }
    }

    #[test]
    fn each_image_and_each_kind_of_failure_is_written_once() {
        let lines = RefCell::new(Vec::new());
        let say: Say<'_> = &|level, evt, _, fields, code| {
            let line = json!({"lvl": level, "evt": evt, "f": fields, "code": code});
            lines.borrow_mut().push(line);
        };
        let mut keeper = Keeper::default();
        for turn in 0..3 {
            let repaired = [(1, Some("a.exe")), (2, Some("b.exe")), (3, Some("a.exe"))];
            let failed = [
                (4, "open", 5),
                (5, "open", 5),
                (6, "open", 6),
                (7, "set", 5),
            ];
            let pass = ErrorModes {
                repaired: repaired
                    .map(|(pid, name)| RepairedErrorMode {
                        pid: pid + turn * 10,
                        image_name: name.map(Into::into),
                    })
                    .into(),
                failed: failed
                    .map(|(pid, call, code)| MemberSkip {
                        pid: pid + turn * 10,
                        error: error(call, code),
                    })
                    .into(),
            };
            keeper.note(Ok(pass), false, say);
            keeper.note(Err(error("list", 5)), false, say);
        }
        let lines = lines.into_inner();
        let of = |evt: &str, field: fn(&Value) -> Value| -> Vec<Value> {
            let lines = lines.iter().filter(|line| line["evt"] == evt);
            lines.map(field).collect()
        };
        assert_eq!(
            of("proc.errorModeRepaired", |line| line["f"].clone()),
            [
                json!({"imageName": "a.exe", "pid": 1}),
                json!({"imageName": "b.exe", "pid": 2}),
            ]
        );
        assert_eq!(
            of("proc.errorModeFailed", |line| {
                let said = &line["f"]["error"]["params"];
                json!([line["f"]["pid"], said["call"], said["os_error"]])
            }),
            [
                json!([4, "open", 5]),
                json!([6, "open", 6]),
                json!([7, "set", 5]),
                json!([null, "list", 5]),
            ]
        );
        let failed = lines.last().unwrap();
        assert_eq!(
            (&failed["lvl"], &failed["code"]),
            (&json!("warn"), &json!("PROC_CALL_FAILED"))
        );
        assert_eq!(lines.len(), 6);
    }

    #[test]
    fn while_a_clone_can_be_in_the_job_no_member_failed() {
        let lines = RefCell::new(Vec::new());
        let say: Say<'_> =
            &|_, evt, _, fields, _| lines.borrow_mut().push((evt.to_owned(), fields));
        let pass = || ErrorModes {
            repaired: vec![RepairedErrorMode {
                pid: 1,
                image_name: Some("a.exe".into()),
            }],
            failed: vec![MemberSkip {
                pid: 2,
                error: error("open", 5),
            }],
        };
        let mut keeper = Keeper::default();
        keeper.note(Ok(pass()), true, say);
        // The clone cannot be why the list is missing.
        keeper.note(Err(error("list", 5)), true, say);
        // Not even remembered: once the dump is over, the failure is written.
        keeper.note(Ok(pass()), false, say);
        let lines = lines.into_inner().into_iter();
        let events: Vec<_> = lines
            .map(|(evt, fields)| (evt, fields["pid"].clone()))
            .collect();
        let expected = [
            ("proc.errorModeRepaired", json!(1)),
            ("proc.errorModeFailed", json!(null)),
            ("proc.errorModeFailed", json!(2)),
        ];
        assert_eq!(events, expected.map(|(evt, pid)| (evt.to_owned(), pid)));
    }
}
