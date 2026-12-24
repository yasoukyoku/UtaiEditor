// SPDX-License-Identifier: GPL-3.0-or-later
//! Judges whether this process runs on the bundled web engine, with our data folder and our arguments (ADR-0015 item 8).
//! Everything here works on facts that engine.rs and policies.rs have gathered, so the tests need no web engine.
use crate::engine::{BROWSER_ARGUMENTS, split};
use crate::{coded, log};
use serde_json::json;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use utai_protocol::constants::{SHELL_PIN_REFUSED_EXIT, SHELL_RUNTIME_MISSING_EXIT};
use utai_protocol::types::{ErrorObject, PinCheck, Policy, ShellEngine};
use windows::Win32::Foundation::{
    ERROR_DIRECTORY, ERROR_FILE_NOT_FOUND, ERROR_INVALID_NAME, ERROR_PATH_NOT_FOUND,
};

/// The version of the runtime in the program folder (ADR-0019).
pub const BUNDLED_VERSION: &str = "158.0.4370.61";
pub const FOLDER_VARIABLE: &str = "WEBVIEW2_BROWSER_EXECUTABLE_FOLDER";
/// Files that make a folder a WebView2 runtime; without one of them the loader reports a missing runtime.
const RUNTIME_FILES: [&str; 2] = [
    "msedgewebview2.exe",
    "EBWebView/x64/EmbeddedBrowserWebView.dll",
];

/// The shell ends. The guardian reads the exit code; the error goes to the log. `pin` and `missing` are for a fact that was
/// read and is wrong, because another start would find the same. A fact that could not be read is a case for `window`.
#[derive(Debug, PartialEq)]
pub struct Refusal {
    pub error: ErrorObject,
    pub exit_code: i32,
}
impl Refusal {
    pub fn pin(check: &str, detail: impl Into<String>) -> Self {
        let mut error = coded("SHELL_PIN_CHECK_FAILED", detail);
        error.params.insert("check".into(), json!(check));
        Self {
            error,
            exit_code: SHELL_PIN_REFUSED_EXIT as i32,
        }
    }
    pub fn missing(path: &Path) -> Self {
        let mut error = coded("SHELL_RUNTIME_MISSING", "the bundled web engine is missing");
        error.params.insert("path".into(), json!(text(path)));
        Self {
            error,
            exit_code: SHELL_RUNTIME_MISSING_EXIT as i32,
        }
    }
    /// Any other failure, after which another start may work.
    pub fn window(detail: impl Into<String>) -> Self {
        Self {
            error: coded("SHELL_WINDOW_FAILED", detail),
            exit_code: 1,
        }
    }
}

pub fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
/// Whether an error says that nothing is there. Any other one says only that nobody could look.
fn is_absent(error: &io::Error) -> bool {
    let absent = [
        ERROR_FILE_NOT_FOUND,
        ERROR_PATH_NOT_FOUND,
        ERROR_INVALID_NAME,
        ERROR_DIRECTORY,
    ];
    absent
        .map(|code| Some(code.0 as i32))
        .contains(&error.raw_os_error())
}
fn unreadable(path: &Path, error: &io::Error) -> Refusal {
    let error = log::english(error);
    Refusal::window(format!("{} cannot be read: {error}", text(path)))
}
/// The path as the file system spells it, without links. One where nothing is stays as it is and then matches nothing.
fn real(path: &Path) -> Result<PathBuf, Refusal> {
    match std::fs::canonicalize(path) {
        Err(error) if is_absent(&error) => Ok(path.into()),
        real => real.map_err(|error| unreadable(path, &error)),
    }
}
pub fn inside(folder: &Path, path: &Path) -> Result<bool, Refusal> {
    let (folder, path) = (real(folder)?, real(path)?);
    Ok(path != folder && path.starts_with(&folder))
}

/// Each runtime major has its own user data folder, so that a rollback starts cleanly.
pub fn user_data_folder(app_root: &Path) -> PathBuf {
    let major = BUNDLED_VERSION.split('.').next().unwrap_or(BUNDLED_VERSION);
    app_root.join("webview").join(major)
}

pub fn check_runtime(runtime: &Path) -> Result<(), Refusal> {
    check_files(runtime, |path| Ok(std::fs::metadata(path)?.is_file()))
}
fn check_files(runtime: &Path, is_file: impl Fn(&Path) -> io::Result<bool>) -> Result<(), Refusal> {
    for file in RUNTIME_FILES {
        let path = runtime.join(file);
        match is_file(&path) {
            Ok(true) => {}
            Err(error) if !is_absent(&error) => return Err(unreadable(&path, &error)),
            _ => return Err(Refusal::missing(&path)),
        }
    }
    Ok(())
}

/// Variables that the loader, the runtime or Edge's code in it reads.
const ENGINE_PREFIXES: [&str; 4] = ["WEBVIEW2_", "COREWEBVIEW2_", "MSEDGE_", "EDGE_"];

/// The guardian sets one WEBVIEW2 variable and removes the others, and those of Edge. Variables win over the arguments
/// of the loader, so any other one would move the pin; MSEDGE_DUMP_LOCATION moves the crash dumps (measured on 158).
/// This must run before engine::set_variables and before Tauri's Builder::build, which set variables themselves.
pub fn check_environment(
    variables: impl IntoIterator<Item = (OsString, OsString)>,
    runtime: &Path,
) -> Result<(), Refusal> {
    let mut folder = None;
    for (name, value) in variables {
        let name = name.to_string_lossy().to_uppercase();
        if name == FOLDER_VARIABLE {
            folder = Some(PathBuf::from(value));
        } else if ENGINE_PREFIXES.iter().any(|p| name.starts_with(p)) {
            return Err(Refusal::pin("environment", format!("{name} is set")));
        }
    }
    match folder {
        None => Err(Refusal::pin(
            "environment",
            format!("{FOLDER_VARIABLE} is not set"),
        )),
        Some(folder) if real(&folder)? != real(runtime)? => Err(Refusal::pin(
            "environment",
            format!(
                "{FOLDER_VARIABLE} is {}, not {}",
                text(&folder),
                text(runtime)
            ),
        )),
        Some(_) => Ok(()),
    }
}

/// What the running engine says about itself.
#[derive(Debug, Clone, Default)]
pub struct Engine {
    pub version: String,
    pub user_data_folder: PathBuf,
    pub crash_folder: PathBuf,
    /// The WebView2 modules loaded into this process.
    pub modules: Vec<PathBuf>,
    pub browser_process: PathBuf,
    /// As the browser process was started with it. It holds local paths, so no message may quote the whole of it.
    pub browser_command_line: String,
}

/// The switches of a command line as Chromium reads them, in their order. A switch begins with `--`, `-` or `/`, its
/// name has no case, and its value is what follows the first `=`. The program is none, nor is anything behind an
/// argument `--`.
fn switches(command_line: &str) -> Result<Vec<(String, String)>, Refusal> {
    let arguments = split(command_line).map_err(|error| {
        let error = log::english(&error);
        Refusal::window(format!("a command line cannot be split: {error}"))
    })?;
    let switches = arguments
        .iter()
        .skip(1)
        .map(|argument| argument.trim())
        .take_while(|argument| *argument != "--")
        .filter_map(|argument| {
            let switch = ["--", "-", "/"]
                .iter()
                .find_map(|p| argument.strip_prefix(p))?;
            let (name, value) = switch.split_once('=').unwrap_or((switch, ""));
            Some((name.to_ascii_lowercase(), value.to_string()))
        });
    Ok(switches.collect())
}

/// Each switch of ours must be in effect in the browser process. Of equal switches Chromium keeps the last one. A
/// switch that is not ours is not seen here, because the engine adds many of its own.
fn check_arguments(command_line: &str) -> Result<(), Refusal> {
    let found = switches(command_line)?;
    for (name, ours) in switches(&format!("program {BROWSER_ARGUMENTS}"))? {
        let last = found.iter().rfind(|(other, _)| *other == name);
        let stands_there = match last {
            None => "is missing".into(),
            // A list, to which the engine may add features of its own.
            Some((_, value)) if name == "disable-features" => {
                let listed = |feature| value.split(',').any(|other| other == feature);
                match ours.split(',').find(|feature| !listed(*feature)) {
                    None => continue,
                    Some(feature) => format!("is {value:?}, without {feature}"),
                }
            }
            Some((_, value)) if *value == ours => continue,
            Some((_, value)) => format!("is {value:?}, not {ours:?}"),
        };
        return Err(Refusal::pin(
            "browserArguments",
            format!("--{name} of the browser process {stands_there}"),
        ));
    }
    Ok(())
}

fn check_engine(engine: &Engine, runtime: &Path, user_data: &Path) -> Result<(), Refusal> {
    if engine.version != BUNDLED_VERSION {
        return Err(Refusal::pin(
            "version",
            format!(
                "version {} is loaded, not {BUNDLED_VERSION}",
                engine.version
            ),
        ));
    }
    if real(&engine.user_data_folder)? != real(user_data)? {
        return Err(Refusal::pin(
            "userDataFolder",
            format!("the engine uses {}", text(&engine.user_data_folder)),
        ));
    }
    if engine.modules.is_empty() {
        return Err(Refusal::pin("modules", "no module of the engine was found"));
    }
    for module in &engine.modules {
        if !inside(runtime, module)? {
            return Err(Refusal::pin(
                "modules",
                format!("{} is loaded from elsewhere", text(module)),
            ));
        }
    }
    if !inside(runtime, &engine.browser_process)? {
        return Err(Refusal::pin(
            "browserProcess",
            format!("the browser process is {:?}", text(&engine.browser_process)),
        ));
    }
    check_arguments(&engine.browser_command_line)
}

/// The report for the guardian, and why the shell ends if a fact is wrong or a path cannot be read. The policies are only
/// reported; policies.rs says why none is refused.
pub fn judge(
    engine: &Engine,
    runtime: &Path,
    user_data: &Path,
    policies: Vec<Policy>,
) -> (PinCheck, Option<Refusal>) {
    let refusal = check_engine(engine, runtime, user_data).err();
    let report = PinCheck {
        engine: ShellEngine::Webview2,
        loaded_version: engine.version.clone(),
        bundled_version: BUNDLED_VERSION.into(),
        loaded_module_paths: Some(
            engine
                .modules
                .iter()
                .chain([&engine.browser_process])
                .map(|p| text(p))
                .collect(),
        ),
        crash_dump_folder: text(&engine.crash_folder),
        user_data_folder: text(&engine.user_data_folder),
        expected_user_data_folder: text(user_data),
        policies,
        ok: refusal.is_none(),
        error: refusal.as_ref().map(|r| r.error.clone()),
    };
    (report, refusal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use utai_protocol::types::{Hive, PolicyEffect};

    /// The command line of a browser process as runtime 158 made it on Windows 11, with other folders and ids.
    const COMMAND_LINE: &str = concat!(
        r#""APP ROOT\app\0.0.0\webview2\msedgewebview2.exe" --embedded-browser-webview=1 "#,
        "--webview-exe-name=utai-ui.exe --webview-exe-version=0.0.0 ",
        r#"--user-data-dir="\\?\APP ROOT\webview\158\EBWebView" --noerrdialogs "#,
        "--embedded-browser-webview-dpi-awareness=2 --edge-webview-disable-crash-reporting=1 ",
        "--disable-features=msWebOOUI,msPdfOOUI --disable-renderer-backgrounding ",
        r#"--host-resolver-rules="MAP * ^NOTFOUND" --no-proxy-server "#,
        "--edge-webview-host-pid=100 --mojo-named-platform-channel-pipe=100.200.300 ",
        "/pfhostedapp:0123456789abcdef0123456789abcdef01234567",
    );

    /// A program folder with a runtime and a user data folder, removed at the end of the test.
    struct Folders(PathBuf);
    impl Folders {
        fn new(name: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("utai-pins-{}-{name}", std::process::id()));
            for file in RUNTIME_FILES {
                let path = root.join("webview2").join(file);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, b"").unwrap();
            }
            std::fs::create_dir_all(user_data_folder(&root)).unwrap();
            Self(root)
        }
        fn runtime(&self) -> PathBuf {
            self.0.join("webview2")
        }
        fn user_data(&self) -> PathBuf {
            user_data_folder(&self.0)
        }
        fn engine(&self) -> Engine {
            Engine {
                version: BUNDLED_VERSION.into(),
                user_data_folder: self.user_data(),
                crash_folder: self.user_data().join("EBWebView/Crashpad/reports"),
                modules: vec![self.runtime().join(RUNTIME_FILES[1])],
                browser_process: self.runtime().join(RUNTIME_FILES[0]),
                browser_command_line: COMMAND_LINE.into(),
            }
        }
        fn judge(&self, engine: &Engine, policies: Vec<Policy>) -> (PinCheck, Option<String>) {
            let (report, refusal) = judge(engine, &self.runtime(), &self.user_data(), policies);
            assert_eq!(report.ok, refusal.is_none());
            assert_eq!(report.error, refusal.as_ref().map(|r| r.error.clone()));
            (report, refusal.map(|r| check(&r)))
        }
    }
    impl Drop for Folders {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    /// The failed check of a refusal that the guardian sees as a pin refusal.
    fn check(refusal: &Refusal) -> String {
        assert_eq!(refusal.error.code, "SHELL_PIN_CHECK_FAILED");
        assert_eq!(refusal.exit_code, 0x2055_0001);
        refusal.error.params["check"].as_str().unwrap().into()
    }
    fn policy(affects: PolicyEffect) -> Policy {
        Policy {
            hive: Hive::HKCU,
            name: "BrowserExecutableFolder:*".into(),
            value: json!("elsewhere"),
            affects,
        }
    }

    #[test]
    fn the_bundled_engine_passes_and_the_report_names_what_was_loaded() {
        let folders = Folders::new("pass");
        // A policy that names this program is reported and refuses nothing.
        let policies = vec![policy(PolicyEffect::RuntimeFolder)];
        let (report, refusal) = folders.judge(&folders.engine(), policies);
        assert_eq!(refusal, None);
        let modules = report.loaded_module_paths.unwrap();
        assert!(
            modules[0].ends_with("EmbeddedBrowserWebView.dll"),
            "{modules:?}"
        );
        assert!(modules[1].ends_with("msedgewebview2.exe"), "{modules:?}");
        assert!(report.user_data_folder.ends_with("158"));
        assert!(report.crash_dump_folder.ends_with("reports"));
        assert_eq!(report.user_data_folder, report.expected_user_data_folder);
        assert_eq!(report.policies.len(), 1);
    }

    #[test]
    fn each_difference_from_the_bundled_engine_is_refused() {
        let folders = Folders::new("differ");
        // The same version installed beside the program: only the paths tell the two apart.
        let other = Folders::new("differ-other");
        let sibling = folders.0.join("webview2-old").join(RUNTIME_FILES[0]);
        std::fs::create_dir_all(sibling.parent().unwrap()).unwrap();
        std::fs::write(&sibling, b"").unwrap();
        type Change = fn(&mut Engine, &Folders, &Path);
        let cases: [(&str, Change); 9] = [
            ("version", |e, _, _| e.version = "158.0.4370.60".into()),
            ("userDataFolder", |e, other, _| {
                e.user_data_folder = other.user_data()
            }),
            ("userDataFolder", |e, _, _| {
                e.user_data_folder = PathBuf::new()
            }),
            ("modules", |e, _, _| e.modules.clear()),
            ("modules", |e, other, _| {
                e.modules.push(other.engine().modules.remove(0))
            }),
            ("browserProcess", |e, other, _| {
                e.browser_process = other.engine().browser_process
            }),
            ("browserProcess", |e, _, sibling| {
                e.browser_process = sibling.into()
            }),
            ("browserProcess", |e, _, _| {
                e.browser_process = PathBuf::new()
            }),
            ("browserArguments", |e, _, _| e.browser_command_line.clear()),
        ];
        for (expected, change) in cases {
            let mut engine = folders.engine();
            change(&mut engine, &other, &sibling);
            assert_eq!(
                folders.judge(&engine, Vec::new()).1.as_deref(),
                Some(expected),
                "{engine:?}"
            );
        }
    }

    const FEATURES: &str = "--disable-features=msWebOOUI,msPdfOOUI";
    const RULES: &str = r#"--host-resolver-rules="MAP * ^NOTFOUND""#;
    const PROXY: &str = "--no-proxy-server";

    #[test]
    fn arguments_that_are_in_effect_pass() {
        assert_eq!(check_arguments(COMMAND_LINE), Ok(()));
        // Features and switches of others beside ours, an earlier value that ours replaces, and names in capitals.
        for (from, to) in [
            (FEATURES, "--disable-features=msOther,msPdfOOUI,msWebOOUI"),
            (PROXY, "--no-proxy-server --other-switch"),
            (RULES, &format!("--host-resolver-rules=other {RULES}")),
            ("--host-resolver-rules", "--Host-Resolver-Rules"),
        ] {
            let changed = COMMAND_LINE.replace(from, to);
            assert_ne!(changed, COMMAND_LINE);
            assert_eq!(check_arguments(&changed), Ok(()), "{changed}");
        }
    }

    #[test]
    fn each_argument_that_is_not_in_effect_is_refused_and_named() {
        let quoted = r#""MAP * ^NOTFOUND""#;
        let foreign = r#"--host-resolver-rules is "MAP * 127.0.0.1:80", not "MAP * ^NOTFOUND""#;
        let behind = |more: &str| format!("{PROXY} {more}");
        for (from, to, detail) in [
            (FEATURES, "", "--disable-features is missing"),
            (
                "--disable-renderer-backgrounding",
                "",
                "--disable-renderer-backgrounding is missing",
            ),
            (RULES, "", "--host-resolver-rules is missing"),
            (PROXY, "", "--no-proxy-server is missing"),
            // The engine joins equal switches: a foreign one stands in the place of ours (measured on 158).
            (quoted, r#""MAP * 127.0.0.1:80""#, foreign),
            // Should both stand there, the last one counts, however it is spelled.
            (
                PROXY,
                &behind(r#"--host-resolver-rules="MAP * 127.0.0.1:80""#),
                foreign,
            ),
            (
                PROXY,
                &behind(r#""/HOST-resolver-rules=MAP * 127.0.0.1:80""#),
                foreign,
            ),
            // Chromium takes the blanks around an argument away.
            (
                PROXY,
                &behind(r#"" --no-proxy-server=x""#),
                r#"--no-proxy-server is "x", not """#,
            ),
            (
                PROXY,
                &behind("-disable-features=msOther"),
                r#"--disable-features is "msOther", without msWebOOUI"#,
            ),
            (
                "msPdfOOUI",
                "msPdfOOUIx",
                r#"--disable-features is "msWebOOUI,msPdfOOUIx", without msPdfOOUI"#,
            ),
            // Values are compared with case.
            (
                "^NOTFOUND",
                "^notfound",
                r#"--host-resolver-rules is "MAP * ^notfound", not "MAP * ^NOTFOUND""#,
            ),
            // The text of a switch in the value of another one, and behind the end of the switches.
            (
                PROXY,
                r#""--other=x --no-proxy-server""#,
                "--no-proxy-server is missing",
            ),
            (
                PROXY,
                "-- --no-proxy-server",
                "--no-proxy-server is missing",
            ),
        ] {
            let changed = COMMAND_LINE.replace(from, to);
            let refusal = check_arguments(&changed).expect_err(&changed);
            assert_eq!(check(&refusal), "browserArguments");
            let said = refusal.error.english_detail;
            // No other part of the command line, because it holds local paths.
            assert_eq!(said.replace(" of the browser process", ""), detail);
        }
    }

    #[test]
    fn the_environment_must_name_the_bundled_runtime_and_nothing_else() {
        let folders = Folders::new("environment");
        let runtime = folders.runtime();
        let run = |variables: &[(&str, &Path)]| {
            let variables = variables
                .iter()
                .map(|(n, v)| (OsString::from(n), v.as_os_str().into()));
            check_environment(variables, &runtime).map_err(|r| (check(&r), r.error.english_detail))
        };
        let own = (FOLDER_VARIABLE, runtime.as_path());
        assert_eq!(run(&[("PATH", Path::new("x")), own]), Ok(()));
        // Windows compares variable names without case and paths without case.
        let upper = PathBuf::from(text(&runtime).to_uppercase());
        assert_eq!(
            run(&[("webview2_browser_executable_folder", &upper)]),
            Ok(())
        );
        for (variables, detail) in [
            (vec![], "is not set"),
            (vec![(FOLDER_VARIABLE, folders.0.as_path())], "not"),
            (vec![(FOLDER_VARIABLE, Path::new(""))], "not"),
            (
                vec![own, ("WEBVIEW2_USER_DATA_FOLDER", Path::new("x"))],
                "WEBVIEW2_USER_DATA_FOLDER is set",
            ),
            (
                vec![
                    own,
                    ("Webview2_Additional_Browser_Arguments", Path::new("")),
                ],
                "ARGUMENTS is set",
            ),
            (
                vec![("WEBVIEW2_RELEASE_CHANNELS", Path::new("1")), own],
                "CHANNELS is set",
            ),
            (
                vec![own, ("COREWEBVIEW2_MAX_INSTANCES", Path::new("1"))],
                "COREWEBVIEW2_MAX_INSTANCES is set",
            ),
            (
                vec![own, ("MSEDGE_DUMP_LOCATION", Path::new("x"))],
                "MSEDGE_DUMP_LOCATION is set",
            ),
            (
                vec![("Edge_User_Data_Dir", Path::new("x")), own],
                "EDGE_USER_DATA_DIR is set",
            ),
        ] {
            let (check, text) = run(&variables).unwrap_err();
            assert_eq!(check, "environment");
            assert!(text.contains(detail), "{text}");
        }
    }

    #[test]
    fn a_fact_that_cannot_be_read_is_a_failure_and_no_refusal() {
        let folders = Folders::new("unreadable");
        type Change = fn(&mut Engine, PathBuf);
        let changes: [Change; 3] = [
            |e, path| e.user_data_folder = path,
            |e, path| e.modules.push(path),
            |e, path| e.browser_process = path,
        ];
        for change in changes {
            let mut engine = folders.engine();
            // It is there, but it has no name in a file system.
            change(&mut engine, r"\\.\NUL".into());
            let (runtime, user_data) = (folders.runtime(), folders.user_data());
            let (report, refusal) = judge(&engine, &runtime, &user_data, Vec::new());
            let refusal = refusal.unwrap();
            assert_eq!(refusal.exit_code, 1, "{engine:?}");
            assert_eq!(refusal.error.code, "SHELL_WINDOW_FAILED");
            assert_eq!((report.ok, report.error), (false, Some(refusal.error)));
        }
        // Access denied, a drive that is not ready and one that fails. Then no file, no folder, a name that Windows does not
        // allow, a path through a file as if it were a folder, and a folder in the place of the file.
        for (found, exit_code) in [
            (Some(5), 1),
            (Some(21), 1),
            (Some(1117), 1),
            (Some(2), 0x2055_0002),
            (Some(3), 0x2055_0002),
            (Some(123), 0x2055_0002),
            (Some(267), 0x2055_0002),
            (None, 0x2055_0002),
        ] {
            let look = |_: &Path| match found {
                Some(code) => Err(io::Error::from_raw_os_error(code)),
                None => Ok(false),
            };
            let refusal = check_files(&folders.runtime(), look).unwrap_err();
            assert_eq!(refusal.exit_code, exit_code, "{found:?}");
        }
    }

    #[test]
    fn a_missing_runtime_has_its_own_exit_code_and_names_the_file() {
        let folders = Folders::new("missing");
        assert_eq!(check_runtime(&folders.runtime()), Ok(()));
        for file in RUNTIME_FILES {
            std::fs::rename(folders.runtime().join(file), folders.0.join("aside")).unwrap();
            let refusal = check_runtime(&folders.runtime()).unwrap_err();
            assert_eq!(refusal.exit_code, 0x2055_0002);
            assert_eq!(refusal.error.code, "SHELL_RUNTIME_MISSING");
            let named = Path::new(refusal.error.params["path"].as_str().unwrap());
            assert_eq!(named, folders.runtime().join(file));
            std::fs::rename(folders.0.join("aside"), folders.runtime().join(file)).unwrap();
        }
    }
}
