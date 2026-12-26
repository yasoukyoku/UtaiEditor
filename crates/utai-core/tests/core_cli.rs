// SPDX-License-Identifier: GPL-3.0-or-later
mod support;
use support::*;

#[test]
fn missing_environment_exits_with_the_configuration_code() {
    let watchdog = Watchdog::new();
    let core = watchdog.spawn(&mut clean_command(env!("CARGO_BIN_EXE_utai-core")));
    assert_eq!(core.wait().code(), Some(1));
}
