// SPDX-License-Identifier: GPL-3.0-or-later
//! Persistent raw UTF-8 page driver. Stamps belong to the program, not UIA.
use crate::launch::{self, Mode, Spec};
use serde_json::{Value, json};
use std::{
    fs::{File, OpenOptions},
    io::{BufRead, BufReader, Write},
    os::windows::{
        ffi::OsStringExt,
        io::{AsHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr,
    sync::mpsc,
    thread,
    time::Duration,
};
use utai_harness::{
    Deadline, Result,
    client::{self, Stamped},
    end::{self, ManagedProcess},
    process::{command_line, filtered_environment},
};
use windows_sys::Win32::System::{Pipes::CreatePipe, SystemInformation::GetSystemDirectoryW};
pub const SCRIPT: &str = include_str!("../driver/page-driver.ps1");
/// A driver that has not answered so long after the limit of a command is lost.
pub const ANSWER_MARGIN: Duration = Duration::from_secs(10);
pub struct Reply {
    pub writing_qpc: i64,
    pub arrival_qpc: i64,
    pub value: Value,
}
pub struct Driver {
    process: ManagedProcess,
    input: Option<File>,
    answers: mpsc::Receiver<(String, Option<i64>, Result<Stamped<Value>>)>,
    reader: Option<thread::JoinHandle<()>>,
    transcript: File,
    next: u64,
    lost: Option<String>,
    pub answer_margin: Duration,
}
/// PowerShell's File parameter cannot use short verbatim paths.
/// Long paths retain their spelling and are identified in the transcript.
pub fn script_folder(folder: &Path) -> PathBuf {
    let text = folder.as_os_str().to_string_lossy();
    let ordinary = if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        Some(format!(r"\\{unc}"))
    } else {
        text.strip_prefix(r"\\?\")
            .filter(|tail| {
                tail.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                    && tail.as_bytes().get(1) == Some(&b':')
                    && tail.as_bytes().get(2) == Some(&b'\\')
            })
            .map(str::to_string)
    };
    ordinary
        .filter(|path| path.encode_utf16().count() < 260)
        .map_or_else(|| folder.to_path_buf(), PathBuf::from)
}
/// The end to read from and the end to write to.
pub(crate) fn pipe(wait: &Deadline) -> Result<(OwnedHandle, OwnedHandle)> {
    let (mut read, mut write) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: Valid handle out pointers; null attributes keep both ends non-inheritable.
    if unsafe { CreatePipe(&mut read, &mut write, ptr::null(), 0) } == 0 {
        return Err(wait.os("CreatePipe", std::io::Error::last_os_error()));
    }
    // SAFETY: CreatePipe transferred ownership of its new read handle.
    let read = unsafe { OwnedHandle::from_raw_handle(read) };
    // SAFETY: CreatePipe transferred ownership of its new write handle.
    let write = unsafe { OwnedHandle::from_raw_handle(write) };
    Ok((read, write))
}
fn exclusive(folder: &Path, name: &str, wait: &Deadline) -> Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(folder.join(name))
        .map_err(|error| wait.os("CreateFileW driver evidence", error))
}
pub fn powershell(wait: &Deadline) -> Result<PathBuf> {
    let mut buffer = vec![0_u16; 32768];
    // SAFETY: A writable UTF-16 buffer with its capacity.
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) };
    if length == 0 || length as usize >= buffer.len() {
        return Err(wait.os("GetSystemDirectoryW", std::io::Error::last_os_error()));
    }
    Ok(
        PathBuf::from(std::ffi::OsString::from_wide(&buffer[..length as usize]))
            .join("WindowsPowerShell/v1.0/powershell.exe"),
    )
}
impl Driver {
    pub fn start(folder: &Path, desktop: Option<&str>, overall: &Deadline) -> Result<Self> {
        Self::start_script(folder, desktop, overall, SCRIPT)
    }
    /// Start a protocol fixture using the same launcher and watchdog as the real script.
    pub fn start_script(
        folder: &Path,
        desktop: Option<&str>,
        overall: &Deadline,
        script: &str,
    ) -> Result<Self> {
        exclusive(folder, "page-driver.ps1", overall)?
            .write_all(script.as_bytes())
            .map_err(|error| overall.os("WriteFile page driver", error))?;
        let program = powershell(overall)?;
        let script = script_folder(&folder.join("page-driver.ps1"));
        let folder = script_folder(folder);
        let args = vec![
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-ExecutionPolicy".into(),
            "Bypass".into(),
            "-File".into(),
            script.into_os_string(),
        ];
        let command = command_line(program.as_os_str(), &args);
        let environment = filtered_environment(std::env::vars_os(), false);
        let (input_read, input_write) = pipe(overall)?;
        let (output_read, output_write) = pipe(overall)?;
        let errors = exclusive(&folder, "driver.stderr.log", overall)?;
        let mut transcript = exclusive(&folder, "driver.transcript.jsonl", overall)?;
        writeln!(transcript, "{}", json!({"kind":"paths","longVerbatimDirectory":folder.to_string_lossy().starts_with(r"\\?\"),"longVerbatimScript":args.last().is_some_and(|arg|arg.to_string_lossy().starts_with(r"\\?\"))}))
            .map_err(|error| overall.os("WriteFile driver transcript", error))?;
        let spec = Spec {
            program: &program,
            command_line: &command,
            environment: &environment,
            current_dir: &folder,
            job: None,
        };
        let started = launch::streams(
            &spec,
            [
                input_read.as_handle(),
                output_write.as_handle(),
                errors.as_handle(),
            ],
            desktop,
            Mode::NoConsole,
            overall,
        )?;
        drop((input_read, output_write));
        let process = ManagedProcess::watch(started.process, overall)?;
        let (send, answers) = mpsc::channel();
        let wait = overall.clone();
        let reader = thread::Builder::new()
            .name("page-driver-reader".into())
            .spawn(move || {
                let mut reader = BufReader::new(File::from(output_read));
                loop {
                    let mut bytes = Vec::new();
                    let mut arrival = None;
                    let result = (|| {
                        let count = reader
                            .read_until(b'\n', &mut bytes)
                            .map_err(|error| wait.os("ReadFile page driver", error))?;
                        if count == 0 {
                            return Err(wait.fail("page driver stdout ended"));
                        }
                        let qpc = client::qpc(&wait)?;
                        arrival = Some(qpc);
                        let value = serde_json::from_slice(&bytes)
                            .map_err(|_| wait.fail("page driver answer is not UTF-8 JSON"))?;
                        Ok(Stamped { qpc, value })
                    })();
                    let ended = result.is_err();
                    if send
                        .send((
                            String::from_utf8_lossy(&bytes).into_owned(),
                            arrival,
                            result,
                        ))
                        .is_err()
                        || ended
                    {
                        break;
                    }
                }
            })
            .map_err(|error| overall.os("CreateThread page driver reader", error))?;
        Ok(Self {
            process,
            input: Some(File::from(input_write)),
            answers,
            reader: Some(reader),
            transcript,
            next: 1,
            lost: None,
            answer_margin: ANSWER_MARGIN,
        })
    }
    /// Whether a command went unanswered and the driver was given up.
    pub fn is_lost(&self) -> bool {
        self.lost.is_some()
    }
    fn log(&mut self, value: Value, wait: &Deadline) -> Result<()> {
        writeln!(self.transcript, "{value}")
            .map_err(|error| wait.os("WriteFile driver transcript", error))
    }
    fn lose(&mut self, reason: &str, wait: &Deadline) -> utai_harness::Error {
        self.lost = Some(reason.into());
        self.input.take();
        let cleanup = Deadline::after(
            "lost driver cleanup",
            "held driver exit",
            Duration::from_secs(2),
        );
        let ended = end::through_handle(self.process.process(), 1, &cleanup);
        let _ = self.log(json!({"kind":"lost","reason":reason,"endError":ended.err().map(|error|error.to_string())}), wait);
        wait.fail(format!(
            "page driver lost: {reason}; watchdog: {:?}",
            self.process.check()
        ))
    }
    pub fn raw(&mut self, line: &str, limit: Duration, overall: &Deadline) -> Result<Reply> {
        if let Some(reason) = &self.lost {
            return Err(overall.fail(format!("page driver lost: {reason}")));
        }
        let result = self.raw_inner(line, limit, overall);
        result
            .map_err(|error| overall.fail(format!("{error}; watchdog: {:?}", self.process.check())))
    }
    fn raw_inner(&mut self, line: &str, limit: Duration, overall: &Deadline) -> Result<Reply> {
        let wait = overall.capped(
            "page driver",
            "matching command answer",
            limit.saturating_add(self.answer_margin),
        );
        wait.check()?;
        let mut input = self
            .input
            .take()
            .ok_or_else(|| wait.fail("page driver stdin is closed"))?;
        let writing = line.to_string();
        let write_wait = wait.clone();
        let (sent, written) = mpsc::channel();
        thread::Builder::new()
            .name("page-driver-write".into())
            .spawn(move || {
                let result = (|| {
                    let stamp = client::qpc(&write_wait)?;
                    let result = input
                        .write_all(writing.as_bytes())
                        .and_then(|()| input.write_all(b"\n"))
                        .and_then(|()| input.flush())
                        .map_err(|error| write_wait.os("WriteFile page driver stdin", error));
                    Ok((stamp, result))
                })();
                let _ = sent.send((input, result));
            })
            .map_err(|error| wait.os("CreateThread page driver write", error))?;
        let (input, written) = match written.recv_timeout(wait.remaining()) {
            Ok(result) => result,
            Err(_) => {
                return Err(self.lose("stdin write exceeded command limit plus ten seconds", &wait));
            }
        };
        self.input = Some(input);
        let (writing_qpc, written) = written?;
        self.log(
            json!({"kind":"command","writingQpc":writing_qpc.to_string(),"line":line}),
            &wait,
        )?;
        written?;
        let (line, arrival, answer) = match self.answers.recv_timeout(wait.remaining()) {
            Ok(answer) => answer,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                return Err(self.lose("no answer within command limit plus ten seconds", &wait));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(self.lose("answer reader ended", &wait));
            }
        };
        self.log(json!({"kind":"answer","line":line,"arrivalQpc":arrival.map(|qpc|qpc.to_string()),"error":answer.as_ref().err().map(|error|error.to_string())}), &wait)?;
        let answer = match answer {
            Ok(answer) => answer,
            Err(error) => return Err(self.lose(&error.to_string(), &wait)),
        };
        Ok(Reply {
            writing_qpc,
            arrival_qpc: answer.qpc,
            value: answer.value,
        })
    }
    pub fn request(
        &mut self,
        command: &str,
        fields: Value,
        limit: Duration,
        overall: &Deadline,
    ) -> Result<Reply> {
        if command == "press" && limit < Duration::from_secs(10) {
            return Err(overall.fail("a page press requires a limit of at least ten seconds"));
        }
        if limit.is_zero() || limit > Duration::from_secs(240) {
            return Err(
                overall.fail("page command limit must be between one millisecond and 240 seconds")
            );
        }
        let mut message = fields
            .as_object()
            .cloned()
            .ok_or_else(|| overall.fail("page command fields must be an object"))?;
        let id = self.next;
        self.next = self
            .next
            .checked_add(1)
            .ok_or_else(|| overall.fail("page command id overflow"))?;
        message.insert("id".into(), json!(id));
        message.insert("command".into(), json!(command));
        message.insert("limitMs".into(), json!(limit.as_millis() as u64));
        let reply = self.raw(&Value::Object(message).to_string(), limit, overall)?;
        if reply.value["id"].as_u64() != Some(id) {
            return Err(self.lose("answered another command id", overall));
        }
        if !reply.value["ok"].is_boolean() {
            return Err(self.lose("omitted its result status", overall));
        }
        Ok(reply)
    }
    pub fn command(
        &mut self,
        command: &str,
        fields: Value,
        limit: Duration,
        overall: &Deadline,
    ) -> Result<Reply> {
        let reply = self.request(command, fields, limit, overall)?;
        if reply.value["ok"] != true {
            return Err(overall.fail(format!(
                "page driver {} at {}; HRESULT {}; watchdog: {:?}",
                reply.value["code"].as_str().unwrap_or("failed"),
                reply.value["step"].as_str().unwrap_or("unknown call"),
                reply.value["hresult"].as_i64().unwrap_or(0),
                self.process.check()
            )));
        }
        Ok(reply)
    }
    pub fn quit(&mut self, wait: &Deadline) -> Result<()> {
        self.command("quit", json!({}), Duration::from_secs(1), wait)?;
        self.input.take();
        let code = self.process.process().wait(wait)?;
        if code != 0 {
            return Err(wait.fail(format!("page driver exit {code}, expected 0")));
        }
        Ok(())
    }
    pub fn end_input(&mut self, wait: &Deadline) -> Result<u32> {
        self.input.take();
        self.process.process().wait(wait)
    }
}
impl Drop for Driver {
    fn drop(&mut self) {
        self.input.take();
        let wait = Deadline::after(
            "page driver cleanup",
            "held driver exit",
            Duration::from_secs(2),
        );
        let _ = end::through_handle(self.process.process(), 1, &wait);
        if self
            .reader
            .as_ref()
            .is_some_and(|reader| reader.is_finished())
            && let Some(reader) = self.reader.take()
        {
            let _ = reader.join();
        }
    }
}
