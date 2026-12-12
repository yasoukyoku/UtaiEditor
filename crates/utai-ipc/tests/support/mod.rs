// SPDX-License-Identifier: MIT OR Apache-2.0
use std::{sync::mpsc, time::Duration};

pub struct Watchdog(Option<mpsc::Sender<()>>);
impl Watchdog {
    pub fn new(name: &'static str, duration: Duration) -> Self {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            if let Err(mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(duration) {
                eprintln!("watchdog expired: {name}");
                std::process::exit(1);
            }
        });
        Self(Some(tx))
    }
}
impl Drop for Watchdog {
    fn drop(&mut self) {
        self.0.take();
    }
}
