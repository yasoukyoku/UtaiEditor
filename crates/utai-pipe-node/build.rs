// SPDX-License-Identifier: GPL-3.0-or-later
//! Links the C startup files and the VC runtime statically and the Universal CRT, a part of Windows, dynamically: a
//! clean Windows has no vcruntime140.dll, and a program that imports it does not start there (docs/dev/building.md).
fn main() {
    static_vcruntime::metabuild();
    println!("cargo:rerun-if-changed=build.rs");
}
