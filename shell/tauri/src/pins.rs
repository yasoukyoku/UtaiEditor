// SPDX-License-Identifier: GPL-3.0-or-later
//! Judges whether this process runs on the bundled web engine (ADR-0015 item 8). Everything here works on facts that
//! engine.rs and policies.rs have gathered, so the tests need no web engine.
use crate::coded;
use serde_json::json;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use utai_protocol::constants::{SHELL_PIN_REFUSED_EXIT, SHELL_RUNTIME_MISSING_EXIT};
use utai_protocol::types::{ErrorObject, PinCheck, Policy, PolicyEffect, ShellEngine};

/// The version of the runtime in the program folder (ADR-0019).
pub const BUNDLED_VERSION: &str = "158.0.4370.61";
pub const FOLDER_VARIABLE: &str = "WEBVIEW2_BROWSER_EXECUTABLE_FOLDER";
/// Files that make a folder a WebView2 runtime; without one of them the loader reports a missing runtime.
const RUNTIME_FILES: [&str; 2] = [
    "msedgewebview2.exe",
    "EBWebView/x64/EmbeddedBrowserWebView.dll",
];

/// The shell does not start. The guardian reads the exit code; the error goes to the log.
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
    /// A failure after the checks: the engine is the bundled one, but there is no window.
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
/// The path as the file system spells it, without links; an unreadable path stays as it is and then matches nothing.
fn real(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.into())
}
fn inside(folder: &Path, path: &Path) -> bool {
    let (folder, path) = (real(folder), real(path));
    path != folder && path.starts_with(&folder)
}

/// Each runtime major has its own user data folder, so that a rollback starts cleanly.
pub fn user_data_folder(app_root: &Path) -> PathBuf {
    let major = BUNDLED_VERSION.split('.').next().unwrap_or(BUNDLED_VERSION);
    app_root.join("webview").join(major)
}

pub fn check_runtime(runtime: &Path) -> Result<(), Refusal> {
    match RUNTIME_FILES.iter().find(|f| !runtime.join(f).is_file()) {
        Some(file) => Err(Refusal::missing(&runtime.join(file))),
        None => Ok(()),
    }
}

/// Variables that the loader, the runtime or Edge's code in it reads.
const ENGINE_PREFIXES: [&str; 4] = ["WEBVIEW2_", "COREWEBVIEW2_", "MSEDGE_", "EDGE_"];

/// The guardian sets one WEBVIEW2 variable and removes the others, and those of Edge. Variables win over the arguments
/// of the loader, so any other one would move the pin; MSEDGE_DUMP_LOCATION moves the crash dumps (measured on 158).
/// This must run before Tauri's Builder::build, which sets the variable itself.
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
        Some(folder) if real(&folder) != real(runtime) => Err(Refusal::pin(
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

pub fn check_policies(policies: &[Policy]) -> Result<(), Refusal> {
    match policies.iter().find(|p| p.affects != PolicyEffect::None) {
        Some(p) => Err(Refusal::pin(
            "policy",
            format!("the {:?} policy {} applies to this program", p.hive, p.name),
        )),
        None => Ok(()),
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
    if real(&engine.user_data_folder) != real(user_data) {
        return Err(Refusal::pin(
            "userDataFolder",
            format!("the engine uses {}", text(&engine.user_data_folder)),
        ));
    }
    if engine.modules.is_empty() {
        return Err(Refusal::pin("modules", "no module of the engine was found"));
    }
    if let Some(module) = engine.modules.iter().find(|m| !inside(runtime, m)) {
        return Err(Refusal::pin(
            "modules",
            format!("{} is loaded from elsewhere", text(module)),
        ));
    }
    if !inside(runtime, &engine.browser_process) {
        return Err(Refusal::pin(
            "browserProcess",
            format!("the browser process is {:?}", text(&engine.browser_process)),
        ));
    }
    Ok(())
}

/// The report for the guardian, and the refusal when the engine is not the bundled one. The policies are only reported:
/// check_policies has judged them before the engine was made.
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
    use utai_protocol::types::Hive;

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
        let (report, refusal) = folders.judge(&folders.engine(), vec![policy(PolicyEffect::None)]);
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
        let cases: [(&str, Change); 8] = [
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

    #[test]
    fn a_policy_that_changes_the_engine_is_refused() {
        assert_eq!(check_policies(&[]), Ok(()));
        assert_eq!(check_policies(&[policy(PolicyEffect::None)]), Ok(()));
        for effect in [
            PolicyEffect::RuntimeFolder,
            PolicyEffect::UserDataFolder,
            PolicyEffect::BrowserArgs,
        ] {
            let policies = [policy(PolicyEffect::None), policy(effect)];
            assert_eq!(check(&check_policies(&policies).unwrap_err()), "policy");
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
