// SPDX-License-Identifier: GPL-3.0-or-later
//! The WebView2 environment of every window, made from the bundled runtime only. The loader starts no other runtime
//! when it gets an explicit folder: without one in that folder it fails with "file not found" (measured on 158).
use crate::pins::{Engine, inside};
use std::fs::OpenOptions;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    CoreWebView2EnvironmentOptions, CreateCoreWebView2EnvironmentCompletedHandler, take_pwstr,
    wait_with_pump,
};
use windows::Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation};
use windows::Win32::Foundation::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::CommandLineToArgvW;
use windows::core::{Error, HRESULT, HSTRING, Interface, Owned, PWSTR, Result};

/// The browser arguments of every window. Passing any replaces the default ones of wry, so its two features that draw
/// Edge's own interface over the page stay switched off here.
///
/// Without `--disable-renderer-backgrounding` the engine gives the renderer of a window that is not on the screen idle
/// priority. Our windows are hidden until their page has loaded, so on a busy machine a page would wait for its turn.
///
/// The engine has no business on the network, and the last two arguments keep it off: no name or address resolves, and
/// no proxy is asked. Without them a navigation that the shell blocks still sends its request, and the request that
/// follows a blocked popup goes past the shell to port 80 of this machine (both measured on 158). Files of the UI are
/// not affected, because the shell answers for its origin before any name is looked up.
///
/// The name must be `^NOTFOUND`. Chromium has no other name that fails on the spot: the older `~NOTFOUND` is taken for a
/// host and asked from the resolver of the machine, and the request goes wherever that answer points.
///
/// After the start, pins.rs compares these switches with the command line of the browser process.
pub const BROWSER_ARGUMENTS: &str = "--disable-features=msWebOOUI,msPdfOOUI \
    --disable-renderer-backgrounding --host-resolver-rules=\"MAP * ^NOTFOUND\" --no-proxy-server";

/// Sets the variables of the loader for the data folder and the browser arguments to what `create` passes.
///
/// The loader looks at the runtime folder, the data folder and the arguments each on its own: at the variable first, and
/// only without one at the policies of the machine and of the user. What it finds takes the place of what the call
/// passes, or stands behind it for the arguments. So with a variable for each of the three, their policies have no effect
/// (measured on Windows 10 and Windows 11 with 158). The guardian sets the one for the runtime folder; the other two are
/// set here, so that the arguments have one source.
///
/// Every process that the shell starts inherits them. These are the processes of the engine; the shell starts no other.
///
/// Must run after `pins::check_environment`, which refuses both, and before `create`.
pub fn set_variables(user_data: &Path) {
    // SAFETY: on Windows this is sound with any number of threads, as the documentation of the function says, because
    // Windows itself keeps the variables and guards each access to them. The loader and the runtime read them through
    // GetEnvironmentVariableW, not through a copy of a C runtime. Besides, neither the shell nor a library that it has
    // called starts a thread before this point. Two others were there in a look at the process on Windows 11, both idle;
    // they are taken for threads of Windows itself.
    unsafe {
        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", user_data);
        std::env::set_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", BROWSER_ARGUMENTS);
    }
}

/// Must run on the main thread with COM initialised, outside every WebView2 event handler. The values are passed although
/// `set_variables` has set them too: so they stay right if a later loader does not look at a variable any more.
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

/// Whether the browser process of some engine holds this data folder: it has a file open there as long as it runs
/// (measured on 158). That the file is there says nothing: it is left behind when the machine loses its power.
pub fn is_held(user_data: &Path) -> bool {
    let file = user_data.join("EBWebView").join("lockfile");
    // The engine lets others read the file, so only one who shares nothing finds it in use.
    let opened = OpenOptions::new().read(true).share_mode(0).open(file);
    let in_use = Some(ERROR_SHARING_VIOLATION.0 as i32);
    opened.is_err_and(|error| error.raw_os_error() == in_use)
}

fn string(read: impl FnOnce(*mut PWSTR) -> Result<()>) -> Result<String> {
    let mut value = PWSTR::null();
    read(&mut value)?;
    Ok(take_pwstr(value))
}

/// What the engine behind a window says about itself.
///
/// The shell ends when any of this cannot be read, but not as one that is refused: another start may be able to read it.
/// That holds for the command line as well: nothing else would show that a later runtime lets a foreign argument through,
/// so a check that is skipped in silence would be worse than none. It is not a question of rights, because the same
/// handle has just given the program.
pub fn describe(environment: &ICoreWebView2Environment, webview: &ICoreWebView2) -> Result<Engine> {
    // SAFETY: plain property reads on live objects of this thread.
    unsafe {
        let data: ICoreWebView2Environment7 = environment.cast()?;
        let crashes: ICoreWebView2Environment11 = environment.cast()?;
        let mut browser = 0;
        webview.BrowserProcessId(&mut browser)?;
        let (browser_process, browser_command_line) = program_and_command_line(browser)?;
        Ok(Engine {
            version: string(|p| environment.BrowserVersionString(p))?,
            user_data_folder: string(|p| data.UserDataFolder(p))?.into(),
            crash_folder: string(|p| crashes.FailureReportFolderPath(p))?.into(),
            modules: loaded_modules()?,
            browser_process,
            browser_command_line,
        })
    }
}

/// Ends the browser processes of this runtime that the process `parent` has started. The other processes of the engine
/// are their children and end with them.
///
/// WebView2 leaves its browser processes behind when it gives up. If one of them comes up after all, it and the engine of
/// the next try end each other, and WebView2 then reports 0x80080005, or nothing for as long as one looked (both measured
/// on 158).
///
/// `limit_ms` is how long each of them may take to end.
pub fn end_processes(parent: u32, runtime: &Path, limit_ms: u32) -> Result<()> {
    let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE;
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut result = Ok(());
    // SAFETY: the entry outlives the calls and has its size; the snapshot and the handles are owned here.
    unsafe {
        let all = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
        let mut found = Process32FirstW(*all, &mut entry);
        while found.is_ok() {
            // One that cannot be opened has ended by itself.
            if entry.th32ParentProcessID == parent
                && let Ok(process) = OpenProcess(rights, false, entry.th32ProcessID)
            {
                let process = Owned::new(process);
                result = result.and(end_process(*process, runtime, limit_ms));
            }
            found = Process32NextW(*all, &mut entry);
        }
    }
    result
}
/// The handle that ends the process is the one that has told its program, since an id can be used again meanwhile.
fn end_process(process: HANDLE, runtime: &Path, limit_ms: u32) -> Result<()> {
    let result = match program(process) {
        Ok(program) if !inside(runtime, &program).unwrap_or(false) => return Ok(()),
        // SAFETY: the caller owns the handle. The call fails too when the process has just ended by itself.
        Ok(_) => unsafe { TerminateProcess(process, 1) },
        // Windows does not tell the program of a process that is ending, or that has ended and is still listed because
        // somebody has a handle to it.
        Err(error) => Err(error),
    };
    // SAFETY: as above.
    if unsafe { WaitForSingleObject(process, limit_ms) } == WAIT_OBJECT_0 {
        return Ok(());
    }
    result.and(Err(HRESULT::from_win32(WAIT_TIMEOUT.0).into()))
}

fn program(process: HANDLE) -> Result<PathBuf> {
    let mut path = vec![0u16; 32768];
    let mut length = path.len() as u32;
    // SAFETY: the buffer outlives the call and its length is passed with it.
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut length,
        )?;
    }
    Ok(String::from_utf16_lossy(&path[..length as usize]).into())
}

/// Both through one handle, so that they belong to one process even if it ends and its id is used again meanwhile.
fn program_and_command_line(id: u32) -> Result<(PathBuf, String)> {
    // The answer is one UNICODE_STRING with its text behind it, which has at most 65534 bytes.
    let mut answer = vec![UNICODE_STRING::default(); 1 + 65536 / size_of::<UNICODE_STRING>()];
    // SAFETY: the buffer outlives the call and its length is passed with it. After a success the text of the answer lies
    // in it, unless the text is empty. The handle is owned here and closed on every path.
    unsafe {
        let process = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id)?);
        let program = program(*process)?;
        NtQueryInformationProcess(
            *process,
            ProcessCommandLineInformation,
            answer.as_mut_ptr().cast(),
            size_of_val(answer.as_slice()) as u32,
            &mut 0,
        )
        .ok()?;
        let text = answer[0];
        let command_line = if text.Length == 0 {
            String::new()
        } else {
            let units = std::slice::from_raw_parts(text.Buffer.0, usize::from(text.Length) / 2);
            String::from_utf16_lossy(units)
        };
        Ok((program, command_line))
    }
}

/// The program and the arguments of a command line. Chromium splits its own with the same function.
pub fn split(command_line: &str) -> Result<Vec<String>> {
    let mut count = 0;
    // SAFETY: the text is null-terminated and outlives the call. The answer is an array of `count` null-terminated texts
    // in one block, which is freed after they were copied; it is null if the call failed.
    unsafe {
        let list = CommandLineToArgvW(&HSTRING::from(command_line), &mut count);
        if list.is_null() {
            return Err(Error::from_thread());
        }
        let _block = Owned::new(HLOCAL(list.cast()));
        let texts = std::slice::from_raw_parts(list, count as usize).iter();
        let texts = texts.map(|text| String::from_utf16_lossy(text.as_wide()));
        Ok(texts.collect())
    }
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
    let mut unread = None;
    for module in modules {
        let mut path = vec![0u16; 32768];
        // SAFETY: the buffer outlives the call; the module handle comes from the list above.
        let length =
            unsafe { GetModuleFileNameExW(Some(GetCurrentProcess()), Some(module), &mut path) };
        if length == 0 {
            unread = Some(Error::from_thread());
        }
        let path = String::from_utf16_lossy(&path[..length as usize]);
        if PARTS.iter().any(|part| path.to_lowercase().ends_with(part)) {
            found.push(path.into());
        }
    }
    unless_unread(found, unread)
}
/// `unread` says why the path of a module could not be read. A library of Windows may go between the two calls, so that
/// matters only if it could have been the engine.
fn unless_unread(found: Vec<PathBuf>, unread: Option<Error>) -> Result<Vec<PathBuf>> {
    match unread {
        Some(error) if found.is_empty() => Err(error),
        _ => Ok(found),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command, Stdio};

    /// How long a process may take to end here, on a machine of any speed. Processes of other tests end meanwhile.
    const ENOUGH_MS: u32 = 60_000;

    /// A process of this program that never runs an instruction of it. Its command line is there from the start.
    struct Suspended(Child);
    impl Suspended {
        fn start(program: &Path, arguments: &str) -> Self {
            let mut command = Command::new(program);
            command
                .raw_arg(arguments)
                .creation_flags(CREATE_SUSPENDED.0)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            Self(command.spawn().unwrap())
        }
        fn end(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    impl Drop for Suspended {
        fn drop(&mut self) {
            self.end();
        }
    }

    #[test]
    fn the_program_and_the_command_line_of_another_process_are_read() {
        // The blanks and the quotes must come back as they were given, and so must a letter that is not ASCII.
        let arguments = format!("{BROWSER_ARGUMENTS}  --name=\"\u{e9} \\\"x\"");
        let this = std::env::current_exe().unwrap();
        let mut process = Suspended::start(&this, &arguments);
        let id = process.0.id();
        let (program, command_line) = program_and_command_line(id).unwrap();
        let real = |path: &Path| std::fs::canonicalize(path).unwrap();
        assert_eq!(real(&program), real(&this));
        assert!(command_line.ends_with(&arguments), "{command_line}");

        // The id is not used again while the handle of the process is open.
        process.end();
        assert!(program_and_command_line(id).is_err());
    }

    /// A folder that goes with the test.
    struct Folder(PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_data_folder_is_held_only_while_its_lock_file_is_open() {
        let name = format!("utai-engine-held-{}", std::process::id());
        let folder = Folder(std::env::temp_dir().join(name));
        assert!(!is_held(&folder.0));
        std::fs::create_dir_all(folder.0.join("EBWebView")).unwrap();
        assert!(!is_held(&folder.0));
        // As the browser process opens it: others may read it, which is FILE_SHARE_READ.
        let mut lock = OpenOptions::new();
        lock.write(true).create(true).truncate(true).share_mode(1);
        let path = folder.0.join(r"EBWebView\lockfile");
        let open = lock.open(&path).unwrap();
        assert!(is_held(&folder.0));
        drop(open);
        assert!(path.exists());
        assert!(!is_held(&folder.0));
    }

    #[test]
    fn a_try_that_was_given_up_leaves_none_of_its_engines_behind() {
        let this = std::env::current_exe().unwrap();
        let name = format!("utai-engine-end-{}", std::process::id());
        let folder = Folder(std::env::temp_dir().join(name));
        let runtime = folder.0.join("webview2");
        std::fs::create_dir_all(&runtime).unwrap();
        let engine = runtime.join("engine.exe");
        std::fs::copy(&this, &engine).unwrap();

        let mut engines = [(); 2].map(|()| Suspended::start(&engine, ""));
        let mut other = Suspended::start(&this, "");
        let running = |process: &mut Suspended| process.0.try_wait().unwrap().is_none();
        // Another shell may run from the same folder.
        end_processes(other.0.id(), &runtime, ENOUGH_MS).unwrap();
        assert!(engines.iter_mut().all(running));
        end_processes(std::process::id(), &runtime, ENOUGH_MS).unwrap();
        assert!(!engines.iter_mut().any(running));
        assert!(running(&mut other));
        // There is nothing left to end.
        end_processes(std::process::id(), &runtime, ENOUGH_MS).unwrap();
    }

    #[test]
    fn a_process_that_ends_by_itself_and_does_not_tell_its_program_is_waited_for() {
        let this = std::env::current_exe().unwrap();
        let mut process = Suspended::start(&this, "");
        // Windows refuses the program of a process that is ending with the same error as a handle without this right.
        // SAFETY: the handle is owned here.
        let handle =
            unsafe { Owned::new(OpenProcess(PROCESS_SYNCHRONIZE, false, process.0.id()).unwrap()) };
        let runtime = this.parent().unwrap();
        let refused = end_process(*handle, runtime, 0).unwrap_err();
        assert_eq!(refused.code(), E_ACCESSDENIED);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                // Mostly the other thread waits by then.
                std::thread::sleep(std::time::Duration::from_millis(100));
                process.end();
            });
            end_process(*handle, runtime, ENOUGH_MS).unwrap();
        });
    }

    #[test]
    fn a_module_that_cannot_be_read_matters_only_if_it_could_be_the_engine() {
        let engine = vec![PathBuf::from("embeddedbrowserwebview.dll")];
        let gone = || Some(Error::from(windows::Win32::Foundation::E_HANDLE));
        assert_eq!(unless_unread(vec![], None), Ok(vec![]));
        assert_eq!(unless_unread(engine.clone(), gone()), Ok(engine));
        assert_eq!(unless_unread(vec![], gone()), Err(gone().unwrap()));
    }

    #[test]
    fn a_command_line_is_split_as_windows_does_it() {
        let line = r#""a b\engine.exe" --one --two="MAP * ^NOTFOUND"  "--three=x \"y\"" "" --four"#;
        let expected = [
            r"a b\engine.exe",
            "--one",
            "--two=MAP * ^NOTFOUND",
            r#"--three=x "y""#,
            "",
            "--four",
        ];
        assert_eq!(split(line).unwrap(), expected);
    }

    #[test]
    fn the_two_variables_get_our_values() {
        let folder = Path::new(r"some folder\webview\158");
        set_variables(folder);
        let var = std::env::var_os;
        assert_eq!(var("WEBVIEW2_USER_DATA_FOLDER").unwrap(), folder);
        assert_eq!(
            var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").unwrap(),
            BROWSER_ARGUMENTS
        );
    }
}
