// SPDX-License-Identifier: GPL-3.0-or-later
use serde_json::json;
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};
use utai_drill_kit::driver::Driver;
use utai_harness::Deadline;
fn folder() -> PathBuf {
    let run = utai_ipc::RunId::generate().unwrap();
    let folder = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("driver-{run}"));
    fs::create_dir(&folder).unwrap();
    folder
}
fn wait() -> Deadline {
    Deadline::after("driver test", "protocol answers", Duration::from_secs(45))
}
pub fn protocol() {
    let folder = folder();
    let wait = wait();
    let mut driver = Driver::start(&folder, None, &wait).unwrap_or_else(|error| panic!("{error}"));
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
    let mut driver = Driver::start(&folder, None, &wait).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(driver.end_input(&wait).unwrap(), 0);
}
pub fn missing_window() {
    let folder = folder();
    let wait = wait();
    let mut driver = Driver::start(&folder, None, &wait).unwrap_or_else(|error| panic!("{error}"));
    let start = Instant::now();
    let answer = driver
        .request(
            "press",
            json!({"pid":std::process::id(),"window":"1","idOfControl":"play"}),
            Duration::from_secs(10),
            &wait,
        )
        .unwrap();
    assert_eq!(answer.value["code"], "notFound");
    assert!(start.elapsed() < Duration::from_secs(10));
    driver.quit(&wait).unwrap();
}
