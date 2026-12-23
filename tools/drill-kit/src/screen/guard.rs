// SPDX-License-Identifier: GPL-3.0-or-later
//! Keys, a shown window and another input method are only for a test machine that the caller names. A `Permit` says that
//! this is that machine. Only `permit` makes one, and whatever touches the desktop asks for one, so a new command cannot
//! leave the question out.
use crate::Failure;
use std::ptr;
use windows_sys::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW},
    },
    w,
};

pub struct Permit(());

#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The caller named no machine.
    NoName,
    /// Hyper-V gave this Windows no name, so it is no guest.
    NotAGuest,
    OtherMachine,
    Unreadable(Failure),
}
impl Refusal {
    /// The names of the machines stay out of the output.
    pub fn reason(&self) -> String {
        match self {
            Self::NoName => "no machine is named".into(),
            Self::NotAGuest => "this is no virtual machine of Hyper-V".into(),
            Self::OtherMachine => "this machine has another name".into(),
            Self::Unreadable(failure) => failure.to_string(),
        }
    }
}

pub fn permit(wanted: &str) -> Result<Permit, Refusal> {
    judge(wanted, guest_name()).map(Permit)
}

fn judge(wanted: &str, name: Result<Option<String>, Failure>) -> Result<(), Refusal> {
    if wanted.is_empty() {
        return Err(Refusal::NoName);
    }
    match name {
        Ok(Some(name)) if name == wanted => Ok(()),
        Ok(Some(_)) => Err(Refusal::OtherMachine),
        Ok(None) => Err(Refusal::NotAGuest),
        Err(failure) => Err(Refusal::Unreadable(failure)),
    }
}

/// The name that the host gave this virtual machine, or `None` where there is none.
fn guest_name() -> Result<Option<String>, Failure> {
    let mut name = [0_u16; 256];
    let mut bytes = size_of_val(&name) as u32;
    // SAFETY: Terminated names, and a writable buffer with its size in bytes.
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Virtual Machine\\Guest\\Parameters"),
            w!("VirtualMachineName"),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            name.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    match code {
        ERROR_SUCCESS => Ok(Some(crate::text(&name))),
        ERROR_FILE_NOT_FOUND => Ok(None),
        number => Err(Failure {
            call: "RegGetValueW",
            number,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_named_guest_is_permitted() {
        let guest = |name: &str| Ok(Some(name.to_string()));
        assert_eq!(judge("test-10", guest("test-10")), Ok(()));
        for (wanted, name, refusal) in [
            ("test-10", guest("test-11"), Refusal::OtherMachine),
            ("test-10", guest("test-1"), Refusal::OtherMachine),
            ("test-10", guest("test-10-old"), Refusal::OtherMachine),
            ("test-10", guest("old-test-10"), Refusal::OtherMachine),
            ("test-10", guest("test-10 "), Refusal::OtherMachine),
            ("test-10", guest("Test-10"), Refusal::OtherMachine),
            ("test-10", guest(""), Refusal::OtherMachine),
            ("test-10", Ok(None), Refusal::NotAGuest),
            ("", guest(""), Refusal::NoName),
            ("", Ok(None), Refusal::NoName),
        ] {
            let row = format!("{wanted:?} in {name:?}");
            assert_eq!(judge(wanted, name), Err(refusal), "{row}");
        }
        let denied = Failure {
            call: "RegGetValueW",
            number: 5,
        };
        assert_eq!(
            judge("test-10", Err(denied)),
            Err(Refusal::Unreadable(denied))
        );
    }

    #[test]
    fn a_refusal_names_no_machine() {
        let refusal = judge("test-10", Ok(Some("somebody-s-machine".into()))).unwrap_err();
        let reason = refusal.reason();
        assert!(!reason.contains("test-10") && !reason.contains("somebody"));
    }
}
