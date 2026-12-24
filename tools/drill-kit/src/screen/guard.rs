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
    core::PCWSTR,
    w,
};

/// What the firmware of a virtual machine of Hyper-V calls the machine.
const PRODUCT: &str = "Virtual Machine";

pub struct Permit(());

#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The caller named no machine.
    NoName,
    /// Hyper-V gave this Windows no name, so it is no guest.
    NotAGuest,
    OtherMachine,
    /// The name is right, but Windows did not start in a virtual machine of Hyper-V.
    OtherHardware,
    Unreadable(Failure),
}
impl Refusal {
    /// The names of the machines stay out of the output.
    pub fn reason(&self) -> String {
        match self {
            Self::NoName => "no machine is named".into(),
            Self::NotAGuest => "this is no virtual machine of Hyper-V".into(),
            Self::OtherMachine => "this machine has another name".into(),
            Self::OtherHardware => {
                format!("this machine has the name, but SystemProductName is not {PRODUCT:?}")
            }
            Self::Unreadable(failure) => failure.to_string(),
        }
    }
}

pub fn permit(wanted: &str) -> Result<Permit, Refusal> {
    let name = value(
        w!("SOFTWARE\\Microsoft\\Virtual Machine\\Guest\\Parameters"),
        w!("VirtualMachineName"),
    );
    let product = value(
        w!("HARDWARE\\DESCRIPTION\\System\\BIOS"),
        w!("SystemProductName"),
    );
    judge(wanted, name, product).map(Permit)
}

/// A value of the registry, or `None` where there is none.
type Row = Result<Option<String>, Failure>;

/// The name stays on the disk of the guest, also when that disk starts another machine. Windows writes the product anew at
/// each start, from the firmware of the machine that it runs on.
fn judge(wanted: &str, name: Row, product: Row) -> Result<(), Refusal> {
    if wanted.is_empty() {
        return Err(Refusal::NoName);
    }
    match name.map_err(Refusal::Unreadable)? {
        None => return Err(Refusal::NotAGuest),
        Some(name) if name != wanted => return Err(Refusal::OtherMachine),
        Some(_) => {}
    }
    match product.map_err(Refusal::Unreadable)? {
        Some(product) if product == PRODUCT => Ok(()),
        _ => Err(Refusal::OtherHardware),
    }
}

fn value(key: PCWSTR, name: PCWSTR) -> Row {
    let mut text = [0_u16; 256];
    let mut bytes = size_of_val(&text) as u32;
    // SAFETY: Terminated names, and a writable buffer with its size in bytes.
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key,
            name,
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            text.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    match code {
        ERROR_SUCCESS => Ok(Some(crate::text(&text))),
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

    fn is(text: &str) -> Row {
        Ok(Some(text.to_string()))
    }
    const DENIED: Failure = Failure {
        call: "RegGetValueW",
        number: 5,
    };

    #[test]
    fn only_the_named_guest_is_permitted() {
        assert_eq!(judge("test-10", is("test-10"), is(PRODUCT)), Ok(()));
        for (wanted, name, refusal) in [
            ("test-10", is("test-11"), Refusal::OtherMachine),
            ("test-10", is("test-1"), Refusal::OtherMachine),
            ("test-10", is("test-10-old"), Refusal::OtherMachine),
            ("test-10", is("old-test-10"), Refusal::OtherMachine),
            ("test-10", is("test-10 "), Refusal::OtherMachine),
            ("test-10", is("Test-10"), Refusal::OtherMachine),
            ("test-10", is(""), Refusal::OtherMachine),
            ("test-10", Ok(None), Refusal::NotAGuest),
            ("", is(""), Refusal::NoName),
            ("", Ok(None), Refusal::NoName),
            ("test-10", Err(DENIED), Refusal::Unreadable(DENIED)),
        ] {
            let row = format!("{wanted:?} in {name:?}");
            assert_eq!(judge(wanted, name, is(PRODUCT)), Err(refusal), "{row}");
        }
    }

    /// The disk of a test machine that starts a real one, or another kind of virtual machine.
    #[test]
    fn the_right_name_on_other_hardware_is_refused() {
        for (product, refusal) in [
            (is("Made-up Board"), Refusal::OtherHardware),
            (is("Virtual Machine 2"), Refusal::OtherHardware),
            (is("virtual machine"), Refusal::OtherHardware),
            (is(""), Refusal::OtherHardware),
            (Ok(None), Refusal::OtherHardware),
            (Err(DENIED), Refusal::Unreadable(DENIED)),
        ] {
            let row = format!("{product:?}");
            assert_eq!(
                judge("test-10", is("test-10"), product),
                Err(refusal),
                "{row}"
            );
        }
    }

    #[test]
    fn a_refusal_names_no_machine() {
        for (name, product) in [
            (is("somebody-s-machine"), is(PRODUCT)),
            (is("test-10"), is("somebody-s-board")),
        ] {
            let reason = judge("test-10", name, product).unwrap_err().reason();
            assert!(!reason.contains("test-10") && !reason.contains("somebody"));
        }
    }

    /// What it says is not compared, because the tests can run on a real machine and in a virtual one.
    #[test]
    fn the_product_can_be_read() {
        let key = w!("HARDWARE\\DESCRIPTION\\System\\BIOS");
        assert!(matches!(value(key, w!("SystemProductName")), Ok(Some(_))));
        assert_eq!(value(key, w!("NoSuchValue")), Ok(None));
    }
}
