// SPDX-License-Identifier: GPL-3.0-or-later
//! `diag.inject`: the guardian crashes because a test asks it to (docs/dev/guardian.md).
//!
//! `main` sets the error mode that forbids error reports (ADR-0027) before anything else.
use crate::runtime::{Shared, io_error};
use serde_json::json;
use std::{arch::asm, hint::black_box, ptr, thread, time::Duration};
use utai_ipc::{Envelope, RpcError, SendError, SendWait, Sender, envelope};
use utai_log::Level;
use utai_protocol::{
    methods::DiagInjectMethod,
    types::{Armed, Fault},
};

/// How long the answer has to leave before the fault comes.
const ANSWER_LEAVES: Duration = Duration::from_millis(100);
/// FAST_FAIL_STACK_COOKIE_CHECK_FAILURE: native code found that its stack is damaged.
const STACK_CHECK_FAILED: u32 = 2;

/// Answers the request and arms the fault. The fault comes on a thread of its own, after the answer.
pub fn answer(sender: &Sender, message: &Envelope, shared: &Shared) -> Result<(), SendError> {
    let Envelope::Request { id, .. } = message else {
        return Ok(());
    };
    let armed = envelope::typed_params::<DiagInjectMethod>(message, "test")
        .map_err(|error| RpcError::protocol(-32602, error))
        .and_then(|request| {
            // Before the thread, because nothing of this process comes after the fault.
            shared.log(
                Level::Warn,
                "diag.injected",
                "A test asked the guardian to crash.",
                json!({"fault":request.fault}),
                None,
            );
            thread::Builder::new()
                .name("diag-inject".into())
                .spawn(move || {
                    thread::sleep(ANSWER_LEAVES);
                    crash(&request.fault);
                })
                .map_err(|error| RpcError::application(io_error("CreateThread", error)))
        });
    match armed {
        Ok(_) => sender.send_response::<DiagInjectMethod>(
            id.clone(),
            &Armed { armed: true },
            SendWait::NoWait,
        ),
        Err(error) => sender.send_error(id.clone(), error, SendWait::NoWait),
    }
}

fn crash(fault: &Fault) {
    match fault {
        // SAFETY: The write is the crash that the test wants. The address is aligned and not null, so that no check of
        // a debug build comes before Windows.
        Fault::AccessViolation => unsafe {
            ptr::write_volatile(black_box(8_usize) as *mut u32, 1);
        },
        // SAFETY: The end of the process is what the test wants. The interrupt ends it without running a handler.
        Fault::FastFail => unsafe {
            asm!("int 0x29", in("ecx") STACK_CHECK_FAILED, options(noreturn, nostack))
        },
    }
}
