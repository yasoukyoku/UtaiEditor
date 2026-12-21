// SPDX-License-Identifier: GPL-3.0-or-later
//! All process-ending operations live here, including the watchdog and test cleanup.
use crate::{Deadline, Error, Result, client::Client, process::Process};
use std::{
    os::windows::io::AsRawHandle,
    sync::{Arc, Mutex, PoisonError, mpsc},
    thread,
    time::Duration,
};
use utai_protocol::{methods::DiagKillMethod, types::DiagKill};
use windows_sys::Win32::System::Threading::TerminateProcess;

#[derive(Debug)]
pub struct SurvivorReport {
    pub held: Vec<crate::members::MemberIdentity>,
    pub survivors: Vec<crate::members::MemberIdentity>,
}
pub fn guardian_and_members(
    app: &mut crate::run::App,
    members: &crate::members::HeldMembers,
    overall: &Deadline,
) -> Result<SurvivorReport> {
    members.check_expected_alive(overall)?;
    let exit = overall.capped(
        "end guardian",
        "held guardian process exit",
        Duration::from_secs(5),
    );
    app.end(&exit)?;
    let wait = crate::members::HeldMembers::after_guardian_deadline(overall);
    let survivors = members
        .wait_ended(&wait)?
        .iter()
        .map(|m| m.identity())
        .collect();
    Ok(SurvivorReport {
        held: members.members.iter().map(|m| m.identity()).collect(),
        survivors,
    })
}

pub fn through_handle(process: &Process, exit_code: u32, wait: &Deadline) -> Result<u32> {
    if let Some(code) = process.exit_code(wait)? {
        return Ok(code);
    }
    // SAFETY: This is the exact owned process handle returned by the launcher.
    if unsafe { TerminateProcess(process.handle.as_raw_handle(), exit_code) } == 0 {
        let error = std::io::Error::last_os_error();
        // A concurrent natural exit is benign, but a live process's refusal is an error.
        if process.exit_code(wait)?.is_none() {
            return Err(wait.os("TerminateProcess", error));
        }
    }
    process.wait(wait)
}
/// Without a code the guardian uses DIAG_KILL_DEFAULT_EXIT_CODE.
pub fn by_guardian(
    client: &mut Client,
    pid: u32,
    start: &str,
    code: Option<u32>,
    wait: &Deadline,
) -> Result<()> {
    client.call::<DiagKillMethod>(
        &DiagKill {
            pid,
            process_start_time: start.into(),
            exit_code: code.map(|code| code.to_string()),
        },
        wait,
    )?;
    Ok(())
}

/// Owns cleanup even during unwinding; cleanup failures are returned or saved, never panicked.
#[derive(Debug)]
pub struct ManagedProcess {
    process: Process,
    done: Option<mpsc::Sender<()>>,
    watcher: Option<thread::JoinHandle<()>>,
    failure: Arc<Mutex<Option<Error>>>,
}
impl ManagedProcess {
    pub fn watch(process: Process, overall: &Deadline) -> Result<Self> {
        let (done, receive) = mpsc::channel();
        let failure = Arc::new(Mutex::new(None));
        let watched = process.clone();
        let failed = failure.clone();
        let deadline = overall.clone();
        let watcher = thread::Builder::new()
            .name("harness-watchdog".into())
            .spawn(move || {
                if receive.recv_timeout(deadline.remaining())
                    == Err(mpsc::RecvTimeoutError::Timeout)
                {
                    let cleanup = Deadline::after(
                        "watchdog cleanup",
                        "guardian exit",
                        Duration::from_secs(5),
                    );
                    let error = match through_handle(&watched, 1, &cleanup) {
                        Ok(_) => deadline.fail("overall deadline reached; ended the held process"),
                        Err(error) => error,
                    };
                    *failed.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
                }
            });
        match watcher {
            Ok(watcher) => Ok(Self {
                process,
                done: Some(done),
                watcher: Some(watcher),
                failure,
            }),
            Err(error) => {
                let cleanup =
                    Deadline::after("start cleanup", "guardian exit", Duration::from_secs(5));
                through_handle(&process, 1, &cleanup)?;
                Err(overall.os("spawn watchdog thread", error))
            }
        }
    }
    pub fn process(&self) -> &Process {
        &self.process
    }
    pub fn check(&self) -> Result<()> {
        match self
            .failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
    pub fn end(&self, wait: &Deadline) -> Result<u32> {
        let code = through_handle(&self.process, 1, wait)?;
        self.check()?;
        Ok(code)
    }
}
impl Drop for ManagedProcess {
    fn drop(&mut self) {
        if let Some(done) = self.done.take() {
            let _ = done.send(());
        }
        if let Some(watcher) = self.watcher.take() {
            let _ = watcher.join();
        }
        let cleanup = Deadline::after("cleanup", "held process exit", Duration::from_secs(5));
        if let Err(error) = through_handle(&self.process, 1, &cleanup) {
            *self.failure.lock().unwrap_or_else(PoisonError::into_inner) = Some(error.clone());
            eprintln!("{error}");
        }
    }
}
