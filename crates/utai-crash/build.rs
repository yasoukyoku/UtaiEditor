// SPDX-License-Identifier: GPL-3.0-or-later
//! Links the test programs of this package as the shipped programs are linked (docs/dev/building.md), so that the tests
//! meet the C runtime whose abort, pure call and invalid parameter end a shipped program. Cargo passes these options to
//! nothing but this package: a program that uses the crate is linked as its own build script says.
fn main() {
    static_vcruntime::metabuild();
    println!("cargo:rerun-if-changed=build.rs");
}
