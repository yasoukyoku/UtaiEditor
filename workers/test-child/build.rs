// SPDX-License-Identifier: GPL-3.0-or-later
//! Links the programs and tests of this package as the shipped programs are linked (docs/dev/building.md): test-child
//! crashes in the same C runtime as they do, and it runs on a clean Windows, which has no vcruntime140.dll.
fn main() {
    static_vcruntime::metabuild();
    println!("cargo:rerun-if-changed=build.rs");
}
