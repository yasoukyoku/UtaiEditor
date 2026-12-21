// SPDX-License-Identifier: GPL-3.0-or-later
//! Links the programs and tests of the kit as the shipped programs are linked (docs/dev/building.md), so that the kit
//! starts on a clean Windows, which has no vcruntime140.dll.
fn main() {
    static_vcruntime::metabuild();
    println!("cargo:rerun-if-changed=build.rs");
}
