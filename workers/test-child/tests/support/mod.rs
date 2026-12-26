// SPDX-License-Identifier: GPL-3.0-or-later
use std::{
    process::{Child, Command, ExitStatus},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

/// Only a test that hangs gets there. The watchdog of a child comes after it.
pub const HANG: Duration = Duration::from_secs(90);

pub struct Guard {
    pub child: Arc<Mutex<Child>>,
    done: Option<mpsc::Sender<()>>,
    watchdog: Option<thread::JoinHandle<()>>,
    failed: Arc<AtomicBool>,
}
fn end(child: &mut Child) -> Result<(), String> {
    if child
        .try_wait()
        .map_err(|e| format!("GetExitCodeProcess cleanup: {e}"))?
        .is_none()
    {
        child
            .kill()
            .map_err(|e| format!("TerminateProcess cleanup: {e}"))?;
    }
    let deadline = Instant::now() + HANG;
    while child
        .try_wait()
        .map_err(|e| format!("GetExitCodeProcess after cleanup: {e}"))?
        .is_none()
    {
        if Instant::now() >= deadline {
            return Err("process cleanup deadline".into());
        }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}
fn cleanup_result(result: Result<(), String>) {
    if let Err(error) = result {
        if thread::panicking() {
            eprintln!("{error}");
        } else {
            panic!("{error}");
        }
    }
}
impl Guard {
    pub fn spawn(command: &mut Command) -> Self {
        let child = Arc::new(Mutex::new(
            command.spawn().expect("CreateProcessW test-child"),
        ));
        let failed = Arc::new(AtomicBool::new(false));
        let timeout_child = child.clone();
        let timeout_failed = failed.clone();
        let (done, rx) = mpsc::channel();
        let watchdog = thread::spawn(move || {
            if rx.recv_timeout(HANG + HANG / 2) == Err(mpsc::RecvTimeoutError::Timeout) {
                timeout_failed.store(true, Ordering::Release);
                if let Err(error) =
                    end(&mut timeout_child.lock().unwrap_or_else(PoisonError::into_inner))
                {
                    eprintln!("{error}");
                }
            }
        });
        Self {
            child,
            done: Some(done),
            watchdog: Some(watchdog),
            failed,
        }
    }
    pub fn check(&self) {
        assert!(
            !self.failed.load(Ordering::Acquire),
            "test-child watchdog fired"
        );
    }
    /// The end of the process, which the watchdog brings about after its limit.
    #[allow(dead_code)] // Not every test program uses it.
    pub fn wait(&self) -> ExitStatus {
        loop {
            self.check();
            if let Some(status) = self.child.lock().unwrap().try_wait().unwrap() {
                self.check();
                return status;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        cleanup_result(end(&mut self
            .child
            .lock()
            .unwrap_or_else(PoisonError::into_inner)));
        self.done.take();
        if let Some(watchdog) = self.watchdog.take() {
            let _ = watchdog.join();
        }
        if self.failed.load(Ordering::Acquire) && !thread::panicking() {
            panic!("test-child watchdog fired");
        }
    }
}
