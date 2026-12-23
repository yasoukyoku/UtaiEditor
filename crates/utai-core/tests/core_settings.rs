// SPDX-License-Identifier: GPL-3.0-or-later
//! `settings.get` and `settings.set` over a real pipe, with every state that the file can be in.
mod support;
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use support::*;
use utai_ipc::RpcError;
use utai_protocol::{constants::*, methods::*, types::*};

/// FILE_SHARE_READ and FILE_SHARE_WRITE: others may read and change the file, but not rename or replace it.
const NO_DELETE: u32 = 0x1 | 0x2;
const ERROR_SHARING_VIOLATION: u64 = 32;

fn file(test: &Fixture) -> PathBuf {
    test.folder.0.join("config").join("settings.json")
}
/// Lets the file hold this content, which core has not written.
fn put(test: &Fixture, content: impl AsRef<[u8]>) -> PathBuf {
    let file = file(test);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, content).unwrap();
    file
}
/// The same while core tries again and again to replace the file; it has the file open for a moment each time.
fn edit(path: &Path, content: &str) {
    let until = Instant::now() + Duration::from_secs(2);
    let (written, _) = utai_storage::retry(until, || fs::write(path, content));
    written.unwrap();
}
/// The fields of all log lines with this event, once core has ended.
fn logged(test: &Fixture, event: &str) -> Vec<Value> {
    log_lines(&test.run, &test.folder.0)
        .into_iter()
        .filter(|line| line["evt"] == event)
        .map(|line| line["f"].clone())
        .collect()
}
fn names(test: &Fixture) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(test.folder.0.join("config"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}
fn get(client: &mut Client) -> Result<SettingsResult, RpcError> {
    client.call::<SettingsGetMethod>(&SettingsGet { key: None })
}
fn values(client: &mut Client) -> Value {
    let result = get(client).unwrap();
    assert!(result.set_aside.is_none(), "{result:?}");
    json!(result.values)
}
fn setting(key: &str, value: Value) -> SettingsSet {
    SettingsSet {
        key: key.into(),
        value,
    }
}
fn set(client: &mut Client, key: &str, value: Value) -> Result<(), RpcError> {
    client
        .call::<SettingsSetMethod>(&setting(key, value))
        .map(|_| ())
}
fn hold(path: &Path, share: u32) -> File {
    OpenOptions::new()
        .read(true)
        .share_mode(share)
        .open(path)
        .unwrap()
}
#[track_caller]
fn assert_refused<T: std::fmt::Debug>(
    result: Result<T, RpcError>,
    code: &str,
    path: &Path,
    os_error: u64,
) {
    let error = result.unwrap_err();
    assert_eq!(
        (error.code, error.data.code.as_str()),
        (APPLICATION_ERROR, code)
    );
    assert_eq!(
        json!(error.data.params),
        json!({"path":path,"os_error":os_error})
    );
}

#[test]
fn a_setting_is_there_after_a_restart_of_core() {
    let first = Fixture::new(false, None);
    let mut client = first.client("shell");
    assert_eq!(values(&mut client), json!({}));
    assert!(
        !file(&first).parent().unwrap().exists(),
        "a read must not write"
    );
    set(&mut client, "b", json!({"width":1.5,"open":true})).unwrap();
    set(&mut client, "a", json!("private text")).unwrap();
    let written = "{\n  \"format\": 1,\n  \"values\": {\n    \"a\": \"private text\",\n    \
                   \"b\": {\"open\":true,\"width\":1.5}\n  }\n}\n";
    assert_eq!(fs::read_to_string(file(&first)).unwrap(), written);
    assert_eq!(names(&first), ["settings.json"]);
    first.shutdown();
    let changed = logged(&first, "settings.changed");
    assert_eq!(changed, [json!({"key":"b"}), json!({"key":"a"})]);

    let second = Fixture::with_command(false, None, |command, _| {
        command.env("UTAI_APP_ROOT", &first.folder.0);
    });
    let mut client = second.client("shell");
    assert_eq!(
        values(&mut client),
        json!({"a":"private text","b":{"width":1.5,"open":true}})
    );
    for (key, found) in [
        ("a", json!({"a":"private text"})),
        ("width", json!({})),
        ("c", json!({})),
    ] {
        let one = client
            .call::<SettingsGetMethod>(&SettingsGet {
                key: Some(key.into()),
            })
            .unwrap();
        assert_eq!(json!(one.values), found);
    }
    second.shutdown();
}

/// Numbers above all: read as a double and written again, a number keeps its value but not its text.
#[test]
fn what_a_request_does_not_change_keeps_every_byte() {
    let test = Fixture::new(false, None);
    let mut client = test.client("shell");
    let mut seed = 1u64;
    let mut doubles = String::new();
    for index in 0..1000 {
        // The multiplier and the increment of Knuth's 64-bit generator; the exponent is moved to that of small numbers.
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let double = f64::from_bits((seed >> 12) | ((1000 + index % 40) << 52));
        doubles.push_str(&format!(",{double:e}"));
    }
    let odd = [
        r#""a.unknown": { "x" :  [1.50, 1e2,-0.0,  1E+2, 0.1000]  }"#,
        "\"b.lines\": [\r\n1,\r\n\t2 ]",
        r#""c.text": "é\/\t""#,
        &format!(r#""d.doubles": [0{doubles}]"#),
        r#""e.nothing": null"#,
    ];
    put(
        &test,
        format!(
            "\u{feff}{{\"values\" :{{{}}} , \"written by\": {{ \"version\":  [9.0,  1] }},\r\n\"format\":1}}",
            odd.join(",")
        ),
    );
    for count in 0..50 {
        set(&mut client, "f.count", json!(count)).unwrap();
        let expected = format!(
            "{{\n  \"format\": 1,\n  \"values\": {{\n    {},\n    \"f.count\": {count}\n  }},\n  \
             \"written by\": {{ \"version\":  [9.0,  1] }}\n}}\n",
            odd.join(",\n    ")
        );
        assert!(
            fs::read_to_string(file(&test)).unwrap() == expected,
            "rewrite {count}"
        );
    }
    let values = values(&mut client);
    assert_eq!(values["a.unknown"]["x"][3], json!(100.0));
    assert_eq!(values["d.doubles"].as_array().unwrap().len(), 1001);
    test.shutdown();
}

#[test]
fn a_held_file_stays_as_it_is_and_all_requests_together_wait_about_one_second() {
    let test = Fixture::new(false, None);
    let mut client = test.client("shell");
    let content = r#"{"format":1,"values":{"a":1}}"#;
    let path = put(&test, content);
    let time = fs::metadata(&path).unwrap().modified().unwrap();
    let held = hold(&path, 0);
    let begun = Instant::now();
    let gets: Vec<_> = (0..4)
        .map(|_| client.send::<SettingsGetMethod>(&SettingsGet { key: None }))
        .collect();
    let sets = client.send::<SettingsSetMethod>(&setting("a", json!(2)));
    for id in gets.iter().chain([&sets]) {
        let utai_ipc::Envelope::Error { error, .. } = client.answer(id, 10) else {
            panic!("the file is held");
        };
        assert_refused(
            Err::<(), _>(error),
            "STORAGE_CANNOT_READ",
            &path,
            ERROR_SHARING_VIOLATION,
        );
    }
    let took = begun.elapsed();
    assert!(took >= Duration::from_millis(900), "no wait: {took:?}");
    assert!(took < Duration::from_secs(2), "too long: {took:?}");
    drop(held);
    assert_eq!(fs::read_to_string(&path).unwrap(), content);
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), time);
    assert_eq!(names(&test), ["settings.json"]);
    assert_eq!(values(&mut client), json!({"a":1}));
    test.shutdown();
    let held = logged(&test, "storage.held");
    assert_eq!(held.len(), 1, "only the first request waits: {held:?}");
    assert_eq!(held[0]["ok"], false);
    assert_eq!(logged(&test, "settings.refused").len(), 5);
}

#[test]
fn a_root_that_is_gone_is_an_error_and_is_not_made() {
    let mut root = PathBuf::new();
    let test = Fixture::with_command(false, None, |command, folder| {
        root = folder.join("gone");
        command.env("UTAI_APP_ROOT", &root);
    });
    let mut client = test.client("shell");
    let path = root.join("config").join("settings.json");
    assert_refused(get(&mut client), "STORAGE_CANNOT_READ", &path, 3);
    let refused = set(&mut client, "a", json!(1));
    assert_refused(refused, "STORAGE_CANNOT_READ", &path, 3);
    assert!(!root.exists());
    test.shutdown();
}

#[test]
fn a_bad_file_is_kept_and_every_window_hears_of_it_until_core_ends() {
    let test = Fixture::new(false, None);
    let (mut one, mut two) = (test.client("shell"), test.client("shell"));
    // Each character of this one has eight in the words of the JSON parser: an answer with them would be too large.
    let long = format!("\"{}\"", "\u{7f}".repeat(256 * 1024 - 2));
    let cases = [
        (r#"{"format":1,"values":{"a":"#, "not valid JSON"),
        ("", "not valid JSON"),
        (r#"{"values":{"a":1}}"#, "\"format\""),
        (r#"{"format":"1","values":{"a":1}}"#, "\"format\""),
        (
            r#"{"format":1,"values":{"a":9007199254740992}}"#,
            "no message can carry the value of \"a\"",
        ),
        // The next write would drop one of the two without a word.
        (
            r#"{"format":1,"values":{"a":1},"values":{"b":2}}"#,
            "\"values\" stands twice",
        ),
        (
            r#"{"format":1,"values":"private text"}"#,
            "\"values\" is not an object",
        ),
        (&long, "not a JSON object"),
    ];
    for (index, (content, detail)) in cases.into_iter().enumerate() {
        let path = put(&test, content);
        let kept = path.with_file_name(format!("settings.json.corrupt-{}", index + 1));
        // Whether the first request after the edit reads or writes must not matter.
        if index % 2 == 0 {
            assert_eq!(json!(get(&mut one).unwrap().values), json!({}));
            assert!(!path.exists());
        }
        set(&mut two, "b", json!(index)).unwrap();
        for client in [&mut one, &mut two] {
            let result = get(client).unwrap();
            assert_eq!(json!(result.values), json!({"b":index}));
            let told = result.set_aside.expect("the file was set aside");
            assert_eq!(
                (Path::new(&told.path), Path::new(&told.kept_as)),
                (path.as_path(), kept.as_path())
            );
            assert!(told.detail.contains(detail), "{told:?}");
        }
        assert!(fs::read_to_string(&kept).unwrap() == content);
    }
    assert_eq!(names(&test).len(), 1 + cases.len());
    test.shutdown();
    let lines = log_lines(&test.run, &test.folder.0);
    let told = lines
        .iter()
        .filter(|line| line["evt"] == "settings.setAside" && line["code"] == "STORAGE_CORRUPT");
    assert_eq!(told.count(), cases.len());
    let log = fs::read_to_string(log_path(&test.run, &test.folder.0)).unwrap();
    assert!(!log.contains("private text"), "the log has only names");
}

#[test]
fn a_bad_file_that_cannot_be_renamed_stays_and_nothing_is_written() {
    let test = Fixture::new(false, None);
    let mut client = test.client("shell");
    let path = put(&test, "{");
    let held = hold(&path, NO_DELETE);
    let error = set(&mut client, "a", json!(1)).unwrap_err();
    assert_eq!(error.data.code, "STORAGE_CANNOT_READ");
    let number = error.data.params["os_error"].as_u64().unwrap();
    assert!(matches!(number, 5 | ERROR_SHARING_VIOLATION), "{number}");
    assert_eq!(fs::read_to_string(&path).unwrap(), "{");
    assert_eq!(names(&test), ["settings.json"]);
    drop(held);
    assert!(get(&mut client).unwrap().set_aside.is_some());
    assert_eq!(names(&test), ["settings.json.corrupt-1"]);
    test.shutdown();
}

#[test]
fn a_file_of_a_newer_version_is_not_used_and_not_written_over() {
    let test = Fixture::new(false, None);
    let mut client = test.client("shell");
    let content = r#"{"format":2,"values":["a newer version may write anything here"]}"#;
    let path = put(&test, content);
    for result in [
        get(&mut client).map(drop),
        set(&mut client, "a", json!(1)),
        get(&mut client).map(drop),
    ] {
        let error = result.unwrap_err();
        assert_eq!(error.data.code, "STORAGE_FORMAT_NEWER");
        assert_eq!(json!(error.data.params), json!({"path":path,"format":2}));
    }
    assert_eq!(fs::read_to_string(&path).unwrap(), content);
    assert_eq!(names(&test), ["settings.json"]);
    test.shutdown();
}

#[test]
fn a_file_above_256_kib_is_neither_read_nor_written() {
    const ERROR_FILE_TOO_LARGE: u64 = 223;
    let test = Fixture::new(false, None);
    let mut client = test.client("shell");
    let around = r#"{"format":1,"values":{"a":""}}"#.len();
    let large = format!(
        r#"{{"format":1,"values":{{"a":"{}"}}}}"#,
        "x".repeat(256 * 1024 + 1 - around)
    );
    let path = put(&test, &large);
    assert_refused(
        get(&mut client),
        "STORAGE_CANNOT_READ",
        &path,
        ERROR_FILE_TOO_LARGE,
    );
    let refused = set(&mut client, "a", json!(1));
    assert_refused(refused, "STORAGE_CANNOT_READ", &path, ERROR_FILE_TOO_LARGE);
    assert!(fs::read_to_string(&path).unwrap() == large);
    // One byte less is read, but one more key would make the file too large.
    let allowed = large.replacen("xx", "x", 1);
    put(&test, &allowed);
    assert_eq!(get(&mut client).unwrap().values.len(), 1);
    let refused = set(&mut client, "b", json!(1));
    assert_refused(refused, "STORAGE_CANNOT_WRITE", &path, ERROR_FILE_TOO_LARGE);
    assert!(fs::read_to_string(&path).unwrap() == allowed);
    assert_eq!(names(&test), ["settings.json"]);
    set(&mut client, "a", json!("small")).unwrap();
    assert_eq!(values(&mut client), json!({"a":"small"}));
    test.shutdown();
}

#[test]
fn an_edit_while_a_write_waits_is_kept_with_the_new_value() {
    let test = Fixture::new(false, None);
    let mut client = test.client("shell");
    let path = put(&test, r#"{"format":1,"values":{"mine":"old"}}"#);
    let held = hold(&path, NO_DELETE);
    let id = client.send::<SettingsSetMethod>(&setting("a", json!(1)));
    // Core has read the file and waits for its right to replace it.
    let partial = path.with_file_name("settings.json.utai-partial");
    wait_until(|| partial.exists(), 5);
    edit(&path, r#"{"format":1,"values":{"mine":"edited"}}"#);
    // A look that began before the edit has to be over before the file can be replaced: a busy machine can stop core for
    // longer than its tries are apart. Core gives up after a second.
    thread::sleep(Duration::from_millis(300));
    drop(held);
    let answer = client.answer(&id, 5);
    assert!(
        matches!(answer, utai_ipc::Envelope::Response { .. }),
        "{answer:?}"
    );
    assert_eq!(values(&mut client), json!({"a":1,"mine":"edited"}));
    assert_eq!(names(&test), ["settings.json"]);
    test.shutdown();
}

#[test]
fn a_bad_file_that_is_repaired_while_core_waits_to_set_it_aside_is_used() {
    let test = Fixture::new(false, None);
    let mut client = test.client("shell");
    let path = put(&test, "{");
    let held = hold(&path, NO_DELETE);
    let id = client.send::<SettingsGetMethod>(&SettingsGet { key: None });
    // Core has read the bad file, and has the name for it already.
    let kept = path.with_file_name("settings.json.corrupt-1");
    wait_until(|| kept.exists(), 5);
    edit(&path, r#"{"format":1,"values":{"mine":"repaired"}}"#);
    let answer = client.answer(&id, 5);
    let result = utai_ipc::envelope::typed_result::<SettingsGetMethod>(&answer, "shell").unwrap();
    assert_eq!(json!(result), json!({"values":{"mine":"repaired"}}));
    assert_eq!(names(&test), ["settings.json"]);
    drop(held);
    test.shutdown();
}

/// How long files are held on the machines of users is only known from this line.
#[test]
fn a_write_that_had_to_wait_is_in_the_log_also_when_it_succeeds() {
    let test = Fixture::new(false, None);
    let mut client = test.client("shell");
    let path = put(&test, r#"{"format":1,"values":{}}"#);
    let held = hold(&path, NO_DELETE);
    let id = client.send::<SettingsSetMethod>(&setting("a", json!(1)));
    let partial = path.with_file_name("settings.json.utai-partial");
    wait_until(|| partial.exists(), 5);
    thread::sleep(Duration::from_millis(200));
    drop(held);
    let answer = client.answer(&id, 5);
    assert!(
        matches!(answer, utai_ipc::Envelope::Response { .. }),
        "{answer:?}"
    );
    test.shutdown();
    let held = logged(&test, "storage.held");
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0]["ok"], true);
}

#[test]
fn the_read_and_the_write_of_one_request_wait_one_second_together() {
    let test = Fixture::new(false, None);
    let mut client = test.client("shell");
    let path = put(&test, r#"{"format":1,"values":{}}"#);
    // The writer stops the read of core. The other one lets core read, but not replace the file.
    let writer = OpenOptions::new()
        .write(true)
        .share_mode(NO_DELETE)
        .open(&path)
        .unwrap();
    let held = hold(&path, NO_DELETE);
    let begun = Instant::now();
    let id = client.send::<SettingsSetMethod>(&setting("a", json!(1)));
    thread::sleep(Duration::from_millis(500));
    drop(writer);
    let utai_ipc::Envelope::Error { error, .. } = client.answer(&id, 10) else {
        panic!("the file is held");
    };
    let took = begun.elapsed();
    assert_eq!(error.data.code, "STORAGE_CANNOT_WRITE");
    assert!(took < Duration::from_millis(1500), "too long: {took:?}");
    drop(held);
    test.shutdown();
}

#[test]
fn every_window_hears_of_a_change_after_its_answer_and_of_no_other() {
    let test = Fixture::new(false, None);
    let (mut one, mut two) = (test.client("shell"), test.client("shell"));
    // Core tells a change only to the sessions that it counts as ready, and says the engine status when it does so.
    two.notice::<EngineStatusMethod>(5);
    let path = put(&test, r#"{"format":2}"#);
    set(&mut one, "a", json!("refused")).unwrap_err();
    fs::remove_file(path).unwrap();
    set(&mut one, "a", json!({"b":[1]})).unwrap();
    let is_change = |message: &utai_ipc::Envelope| matches!(message, utai_ipc::Envelope::Notification { method, .. } if method == SETTINGS_CHANGED);
    assert!(
        !one.saved.iter().any(is_change),
        "the answer comes before the notification"
    );
    for client in [&mut one, &mut two] {
        assert_eq!(
            client.notice::<SettingsChangedMethod>(5),
            SettingsChanged {
                key: "a".into(),
                value: json!({"b":[1]}),
            }
        );
    }
    test.shutdown();
}

/// The contract allows 100 nested containers in a value of any type. In an answer the map of all settings is one of
/// them, so a request could carry one more than an answer.
#[test]
fn a_value_that_no_answer_can_carry_is_not_written() {
    let test = Fixture::new(false, None);
    let mut client = test.client("shell");
    set(&mut client, "a", json!(1)).unwrap();
    let nested = |depth| (1..depth).fold(json!([]), |inner, _| json!([inner]));
    let error = set(&mut client, "deep", nested(100)).unwrap_err();
    assert_eq!(error.data.code, IPC_FRAME_MALFORMED);
    assert_eq!(values(&mut client), json!({"a":1}));
    set(&mut client, "deep", nested(99)).unwrap();
    assert_eq!(values(&mut client), json!({"a":1,"deep":nested(99)}));
    test.shutdown();
}
