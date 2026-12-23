// SPDX-License-Identifier: GPL-3.0-or-later
//! Links the C startup files and the VC runtime statically and the Universal CRT, a part of Windows, dynamically: a
//! clean Windows has no vcruntime140.dll, and a program that imports it does not start there (docs/dev/building.md).
//! And embeds the manifest of the report window, whose libraries are loaded at the first call into them
//! (docs/dev/report-window.md).
fn main() {
    static_vcruntime::metabuild();
    let folder =
        std::env::var("CARGO_MANIFEST_DIR").expect("cargo names the folder of the package");
    let window = [
        "user32.dll",
        "gdi32.dll",
        "comctl32.dll",
        "shell32.dll",
        "ole32.dll",
    ];
    let late = window.map(|library| format!("/DELAYLOAD:{library}"));
    let manifest = format!("/MANIFESTINPUT:{folder}/report.manifest");
    // 4199 says that a library is not used at all, which is so for one of them in the program of the unit tests.
    let rest = ["delayimp.lib", "/IGNORE:4199", "/MANIFEST:EMBED", &manifest];
    for argument in late.iter().map(String::as_str).chain(rest) {
        println!("cargo:rustc-link-arg-bins={argument}");
    }
    // The program loads each of them before the first call into one (src/report/window.rs).
    println!("cargo:rustc-env=REPORT_LIBRARIES={}", window.join(" "));
    println!("cargo:rerun-if-changed=report.manifest");
    println!("cargo:rerun-if-changed=build.rs");
}
