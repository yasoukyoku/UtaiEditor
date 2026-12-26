// SPDX-License-Identifier: GPL-3.0-or-later
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use utai_drill_kit::driver::Driver;
use utai_harness::{Deadline, HANG};
fn folder() -> PathBuf {
    let run = utai_ipc::RunId::generate().unwrap();
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("driver-{run}"));
    fs::create_dir(&folder).unwrap();
    folder
}
fn wait() -> Deadline {
    Deadline::after("driver test", "protocol answers", HANG)
}
fn start(folder: &Path, wait: &Deadline) -> Driver {
    let driver = Driver::start(folder, None, wait);
    let mut driver = driver.unwrap_or_else(|error| panic!("{error}"));
    driver.answer_margin = HANG;
    driver
}
pub fn protocol() {
    let folder = folder();
    let wait = wait();
    let mut driver = start(&folder, &wait);
    let limit = Duration::from_secs(2);
    let answer = driver
        .command("ping", json!({"text":"hello"}), limit, &wait)
        .unwrap();
    assert_eq!(answer.value["data"]["text"], "hello");
    assert!(answer.arrival_qpc >= answer.writing_qpc);
    let answer = driver.raw("{", limit, &wait).unwrap();
    assert_eq!(answer.value["code"], "badJson");
    assert_eq!(
        driver
            .command("ping", json!({"text":"still running"}), limit, &wait)
            .unwrap()
            .value["data"]["text"],
        "still running"
    );
    let answer = driver.request("invented", json!({}), limit, &wait).unwrap();
    assert_eq!(answer.value["code"], "unknownCommand");
    let answer = driver
        .raw(
            "{\"id\":99,\"command\":\"ping\",\"limitMs\":1000}",
            limit,
            &wait,
        )
        .unwrap();
    assert_eq!(answer.value["code"], "badArgument");
    assert_eq!(
        driver
            .command("ping", json!({"text":"\u{4e2d}"}), limit, &wait)
            .unwrap()
            .value["data"]["text"],
        "\u{4e2d}"
    );
    driver.quit(&wait).unwrap();
    let transcript = fs::read_to_string(folder.join("driver.transcript.jsonl")).unwrap();
    assert!(transcript.contains("writingQpc"));
    assert!(transcript.contains("arrivalQpc"));
    assert!(transcript.contains("badJson"));
    assert!(transcript.contains("badArgument"));
    assert!(
        fs::read(folder.join("driver.stderr.log"))
            .unwrap()
            .is_empty()
    );
}
pub fn end_of_input() {
    let folder = folder();
    let wait = wait();
    let mut driver = start(&folder, &wait);
    assert_eq!(driver.end_input(&wait).unwrap(), 0);
}
pub fn missing_window() {
    let folder = folder();
    let wait = wait();
    let mut driver = start(&folder, &wait);
    let answer = driver
        .request(
            "press",
            json!({"pid":std::process::id(),"window":"1","idOfControl":"play"}),
            Duration::from_secs(10),
            &wait,
        )
        .unwrap();
    assert_eq!(answer.value["code"], "notFound");
    // The first look says it. A driver that waits for something until the limit of the command answers `timeout`.
    assert_eq!(answer.value["step"], "AutomationElement.FromHandle");
    driver.quit(&wait).unwrap();
}
