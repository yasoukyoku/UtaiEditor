// SPDX-License-Identifier: GPL-3.0-or-later
//! The WebView2 environment of every window, made from the bundled runtime only. The loader starts no other runtime
//! when it gets an explicit folder: without one in that folder it fails with "file not found" (measured on 158).
use crate::pins::Engine;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    CoreWebView2EnvironmentOptions, CreateCoreWebView2EnvironmentCompletedHandler, take_pwstr,
    wait_with_pump,
};
use windows::Win32::Foundation::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::*;
use windows::core::{Error, HSTRING, Interface, PWSTR, Result};

/// The browser arguments of every window. Passing any replaces the default ones of wry, so its two features that draw
/// Edge's own interface over the page stay switched off here.
///
/// The engine has no business on the network, and the other two arguments keep it off: no name or address resolves, and
/// no proxy is asked. Without them a navigation that the shell blocks still sends its request, and the request that
/// follows a blocked popup goes past the shell to port 80 of this machine (both measured on 158). Files of the UI are
/// not affected, because the shell answers for its origin before any name is looked up.
///
/// The name must be `^NOTFOUND`. Chromium has no other name that fails on the spot: the older `~NOTFOUND` is taken for a
/// host and asked from the resolver of the machine, and the request goes wherever that answer points.
const BROWSER_ARGUMENTS: &str = "--disable-features=msWebOOUI,msPdfOOUI \
    --host-resolver-rules=\"MAP * ^NOTFOUND\" --no-proxy-server";

/// Must run on the main thread with COM initialised, outside every WebView2 event handler.
pub fn create(runtime: &Path, user_data: &Path) -> Result<ICoreWebView2Environment> {
    let options = CoreWebView2EnvironmentOptions::default();
    // SAFETY: the options object is not shared before the call below.
    unsafe {
        options.set_additional_browser_arguments(BROWSER_ARGUMENTS.into());
        // Crash dumps stay on this machine instead of going to Microsoft.
        options.set_is_custom_crash_reporting_enabled(true);
        options.set_exclusive_user_data_folder_access(true);
    }
    let (sender, receiver) = mpsc::channel();
    let completed = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
        move |code, environment| {
            let _ =
                sender.send(code.and_then(|()| environment.ok_or_else(|| Error::from(E_POINTER))));
            Ok(())
        },
    ));
    // SAFETY: the strings are null-terminated and live until the call returns; the handler owns what it uses.
    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            &HSTRING::from(runtime),
            &HSTRING::from(user_data),
            &ICoreWebView2EnvironmentOptions::from(options),
            &completed,
        )?;
    }
    wait_with_pump(receiver).map_err(|_| Error::from(E_FAIL))?
}

fn string(read: impl FnOnce(*mut PWSTR) -> Result<()>) -> Result<String> {
    let mut value = PWSTR::null();
    read(&mut value)?;
    Ok(take_pwstr(value))
}

/// What the engine behind a window says about itself.
pub fn describe(environment: &ICoreWebView2Environment, webview: &ICoreWebView2) -> Result<Engine> {
    // SAFETY: plain property reads on live objects of this thread.
    unsafe {
        let data: ICoreWebView2Environment7 = environment.cast()?;
        let crashes: ICoreWebView2Environment11 = environment.cast()?;
        let mut browser = 0;
        webview.BrowserProcessId(&mut browser)?;
        Ok(Engine {
            version: string(|p| environment.BrowserVersionString(p))?,
            user_data_folder: string(|p| data.UserDataFolder(p))?.into(),
            crash_folder: string(|p| crashes.FailureReportFolderPath(p))?.into(),
            modules: loaded_modules()?,
            browser_process: process_image(browser)?,
        })
    }
}

fn process_image(id: u32) -> Result<PathBuf> {
    let mut path = vec![0u16; 32768];
    let mut length = path.len() as u32;
    // SAFETY: the buffer outlives the call and its length is passed; the handle is closed on every path.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id)?;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(process);
        result?;
    }
    Ok(String::from_utf16_lossy(&path[..length as usize]).into())
}

/// The modules of the engine in this process. Its folder holds EBWebView and other parts under fixed names; the path of
/// a module that belongs to another copy of the engine shows where that copy lies.
fn loaded_modules() -> Result<Vec<PathBuf>> {
    const PARTS: [&str; 2] = ["embeddedbrowserwebview.dll", "msedge_elf.dll"];
    let mut modules = vec![HMODULE::default(); 2048];
    let mut bytes = 0;
    // SAFETY: the array outlives the call and its size in bytes is passed.
    unsafe {
        EnumProcessModules(
            GetCurrentProcess(),
            modules.as_mut_ptr(),
            size_of_val(modules.as_slice()) as u32,
            &mut bytes,
        )?;
    }
    modules.truncate(bytes as usize / size_of::<HMODULE>());
    let mut found = Vec::new();
    for module in modules {
        let mut path = vec![0u16; 32768];
        // SAFETY: the buffer outlives the call; the module handle comes from the list above.
        let length =
            unsafe { GetModuleFileNameExW(Some(GetCurrentProcess()), Some(module), &mut path) };
        let path = String::from_utf16_lossy(&path[..length as usize]);
        if PARTS.iter().any(|part| path.to_lowercase().ends_with(part)) {
            found.push(path.into());
        }
    }
    Ok(found)
}
