// SPDX-License-Identifier: GPL-3.0-or-later
//! When Windows ends a process of ours at a sign-out, a restart or a shutdown (docs/dev/guardian.md).
//!
//! Windows ends the processes of a user from high levels to low, and promises no order between those of one level. A
//! process that sets no level has 0x280 and no flag, whatever its parent has set. The interface and the report window
//! set none, so that they go first, and the others are still there for the goodbye of the interface.
use serde_json::{Value, json};
use std::io;
use windows_sys::Win32::System::{
    Threading::{GetProcessShutdownParameters, SetProcessShutdownParameters},
    WindowsProgramming::SHUTDOWN_NORETRY,
};

/// The guardian, whose end takes every other process along. The flag spares the user a dialog of Windows if it does not
/// go. Chrome gives both to the process that holds the job around its browser.
pub const GUARDIAN: (u32, u32) = (0x27E, SHUTDOWN_NORETRY);
/// Core and audio, after the guardian: nobody is left then who would start them again.
pub const CORE_AND_AUDIO: (u32, u32) = (0x27D, 0);

/// What holds for this process, for the event `shutdown.level`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShutdownLevel {
    pub level: u32,
    pub flags: u32,
    /// Why Windows did not take what was asked for. The process runs on.
    pub os_error: Option<i32>,
}

impl ShutdownLevel {
    /// Gives this process its level and its flags.
    pub fn set((level, flags): (u32, u32)) -> Self {
        // SAFETY: The call has no conditions.
        let refused = error_of(unsafe { SetProcessShutdownParameters(level, flags) });
        let now = Self::now();
        Self {
            os_error: refused.or(now.os_error),
            ..now
        }
    }

    pub fn now() -> Self {
        let (mut level, mut flags) = (0, 0);
        // SAFETY: Both numbers live through the call.
        let read = unsafe { GetProcessShutdownParameters(&mut level, &mut flags) };
        Self {
            level,
            flags,
            os_error: error_of(read),
        }
    }

    /// The fields of the event, with the same names in every process.
    pub fn fields(&self) -> Value {
        json!({"level": crate::hex(self.level), "flags": self.flags, "osError": self.os_error})
    }
}

/// The error of a call that says with 0 that it failed.
fn error_of(answer: i32) -> Option<i32> {
    match answer {
        0 => io::Error::last_os_error().raw_os_error(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::support::within_deadline;
    use std::process::Command;

    const DEFAULT: ShutdownLevel = ShutdownLevel {
        level: 0x280,
        flags: 0,
        os_error: None,
    };

    /// One test, because the level is that of the whole process.
    #[test]
    fn a_child_has_the_default_whatever_its_parent_set() {
        const NAME: &str = "shutdown::tests::a_child_has_the_default_whatever_its_parent_set";
        const CHILD: &str = "UTAI_TEST_SHUTDOWN_CHILD";
        // Before this process has set any.
        assert_eq!(ShutdownLevel::now(), DEFAULT);
        if std::env::var_os(CHILD).is_some() {
            return;
        }
        for asked in [CORE_AND_AUDIO, GUARDIAN] {
            let set = ShutdownLevel::set(asked);
            assert_eq!((set.level, set.flags), asked);
            assert_eq!(set.os_error, None);
            assert_eq!(ShutdownLevel::now(), set);
        }
        let mut child = Command::new(std::env::current_exe().unwrap());
        child.args(["--exact", NAME]).env(CHILD, "1");
        let child = within_deadline(move || child.output().unwrap());
        let said = String::from_utf8_lossy(&child.stdout);
        assert!(child.status.success(), "{said}");
        assert!(said.contains("1 passed"), "{said}");

        // Measured, not documented: Windows takes every level, but not a flag that it does not know. Nothing changes
        // then.
        let refused = ShutdownLevel::set((CORE_AND_AUDIO.0, 2));
        let os_error = refused.os_error;
        assert!(os_error.is_some());
        let fields = json!({"level": "0x27E", "flags": 1, "osError": os_error});
        assert_eq!(refused.fields(), fields);
    }
}
