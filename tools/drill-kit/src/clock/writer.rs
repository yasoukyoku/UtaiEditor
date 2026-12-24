// SPDX-License-Identifier: GPL-3.0-or-later
//! The writer of the clock record, `test-child clockWriter` (docs/dev/guardian.md). It takes the place of audio's clock
//! pipe and lives until somebody ends it, so it is born in a job that ends with the kit, however the kit ends.
use crate::{
    driver,
    launch::{self, Mode, Spec},
};
use std::{
    fs::File,
    io::{BufRead, BufReader, Write},
    mem,
    os::windows::io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    ptr,
    sync::mpsc,
    thread,
    time::Duration,
};
use utai_harness::{
    Deadline, Result,
    end::ManagedProcess,
    process::{command_line, filtered_environment},
};
use windows_sys::Win32::System::JobObjects::{
    CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject,
};

/// What the writer writes; the names are those of its `--kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// One record that stands still.
    Static {
        epoch: u32,
    },
    /// A playing record every 10 ms.
    Paced {
        epoch: u32,
    },
    /// The pattern at full speed.
    Sequence,
    /// Controls of the pattern: numbers before the payload, and a field of the record before.
    Early,
    Mixed,
}
impl Kind {
    fn arguments(self) -> (&'static str, Option<u32>) {
        match self {
            Self::Static { epoch } => ("static", Some(epoch)),
            Self::Paced { epoch } => ("paced", Some(epoch)),
            Self::Sequence => ("sequence", None),
            Self::Early => ("early", None),
            Self::Mixed => ("mixed", None),
        }
    }
}

/// The course of `paced`: frame 0 is at the counter `start`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Course {
    pub start: i64,
    pub frequency: i64,
    pub rate: i64,
}
fn course(line: &str) -> Option<Course> {
    let mut numbers = line.strip_prefix("paced ")?.split(' ').map(str::parse);
    let mut next = || numbers.next()?.ok().filter(|number| *number > 0);
    Some(Course {
        start: next()?,
        frequency: next()?,
        rate: next()?,
    })
}

/// The time for what the writer says at its start and about a section.
const LINE: Duration = Duration::from_secs(10);

pub struct Writer {
    // Dropped first, so that the process has ended before its job closes.
    process: ManagedProcess,
    _job: OwnedHandle,
    input: File,
    lines: mpsc::Receiver<String>,
    /// Only `paced` has one.
    pub course: Option<Course>,
}
impl Writer {
    /// Starts the writer for the clock pipe of a run and waits for its first record. It lives until `wait` is over at
    /// most. `folder` gets what it writes to its error stream.
    pub fn start(
        program: &Path,
        run: &str,
        kind: Kind,
        notify_ms: Option<u32>,
        folder: &Path,
        wait: &Deadline,
    ) -> Result<Self> {
        let (name, epoch) = kind.arguments();
        let mut args = vec!["clockWriter".into(), "--kind".into(), name.into()];
        args.extend(["--run".into(), run.into()]);
        for (flag, value) in [("--epoch", epoch), ("--notify-ms", notify_ms)] {
            if let Some(value) = value {
                args.extend([flag.into(), value.to_string().into()]);
            }
        }
        let job = job(wait)?;
        let (input_read, input) = driver::pipe(wait)?;
        let (output, output_write) = driver::pipe(wait)?;
        // Within a run no two writers have both the same kind and the same epoch.
        let of = epoch.map_or_else(String::new, |epoch| format!("-{epoch}"));
        let errors = File::create_new(folder.join(format!("writer-{name}{of}.stderr.log")))
            .map_err(|error| wait.os("CreateFileW clock writer", error))?;
        let started = launch::streams(
            &Spec {
                program,
                command_line: &command_line(program.as_os_str(), &args),
                environment: &filtered_environment(std::env::vars_os(), false),
                current_dir: folder,
                job: Some(job.as_handle()),
            },
            [
                input_read.as_handle(),
                output_write.as_handle(),
                errors.as_handle(),
            ],
            None,
            Mode::NoConsole,
            wait,
        )?;
        drop((input_read, output_write));
        let process = ManagedProcess::watch(started.process, wait)?;
        let (send, lines) = mpsc::channel();
        // It ends with the output of the writer.
        thread::Builder::new()
            .name("clock-writer-lines".into())
            .spawn(move || {
                let lines = BufReader::new(File::from(output)).lines();
                for line in lines.map_while(std::result::Result::ok) {
                    if send.send(line).is_err() {
                        break;
                    }
                }
            })
            .map_err(|error| wait.os("CreateThread clock writer", error))?;
        let mut writer = Self {
            process,
            _job: job,
            input: File::from(input),
            lines,
            course: None,
        };
        let mut line = writer.line(wait)?;
        if matches!(kind, Kind::Paced { .. }) {
            writer.course = course(&line);
            if writer.course.is_none() {
                return Err(wait.fail("the clock writer did not name its course"));
            }
            line = writer.line(wait)?;
        }
        if line != format!("ready {run}") {
            return Err(wait.fail("the clock writer did not become ready"));
        }
        Ok(writer)
    }
    fn line(&self, overall: &Deadline) -> Result<String> {
        let wait = overall.capped("clock writer", "its next line", LINE);
        self.lines
            .recv_timeout(wait.remaining())
            .map_err(|error| match error {
                mpsc::RecvTimeoutError::Timeout => wait.fail("the clock writer says nothing"),
                mpsc::RecvTimeoutError::Disconnected => wait.fail("the clock writer ended"),
            })
    }
    pub fn pid(&self) -> u32 {
        self.process.process().pid
    }
    /// Hands over a section by the value of a handle that the shell has made for the writer. It gives the Win32 number
    /// with which the writer refused it, if it did.
    pub fn map(&mut self, handle: &str, wait: &Deadline) -> Result<Option<u32>> {
        writeln!(self.input, "{handle}")
            .map_err(|error| wait.os("WriteFile clock writer", error))?;
        let line = self.line(wait)?;
        if line == "mapped" {
            return Ok(None);
        }
        line.strip_prefix("refused ")
            .and_then(|number| number.parse().ok())
            .map(Some)
            .ok_or_else(|| wait.fail("the clock writer neither mapped nor refused the section"))
    }
    /// Ends the writer through the handle of its start. One that has ended by itself is an error, because nobody knows
    /// what the pages read since then.
    pub fn end(self, wait: &Deadline) -> Result<()> {
        self.process.check()?;
        if let Some(code) = self.process.process().exit_code(wait)? {
            return Err(wait.fail(format!("the clock writer had ended by itself with {code}")));
        }
        self.process.end(wait).map(|_| ())
    }
}

/// A job whose processes end when its last handle closes. This process has the only one, so that is at its end at the
/// latest.
fn job(wait: &Deadline) -> Result<OwnedHandle> {
    // SAFETY: Null attributes make an unnamed job whose handle is not inheritable.
    let raw = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    if raw.is_null() {
        return Err(wait.os("CreateJobObjectW", std::io::Error::last_os_error()));
    }
    // SAFETY: The successful call transferred a newly owned handle.
    let job = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: A live job and a structure of the size that is given.
    if unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            mem::size_of_val(&limits) as u32,
        )
    } == 0
    {
        return Err(wait.os("SetInformationJobObject", std::io::Error::last_os_error()));
    }
    Ok(job)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_course_has_three_numbers_above_zero() {
        let wanted = Course {
            start: 1234,
            frequency: 10_000_000,
            rate: 48_000,
        };
        assert_eq!(course("paced 1234 10000000 48000"), Some(wanted));
        for wrong in [
            "paced 1234 10000000",
            "paced 1234 0 48000",
            "paced a b c",
            "ready 1",
        ] {
            assert_eq!(course(wrong), None, "{wrong}");
        }
    }
}
