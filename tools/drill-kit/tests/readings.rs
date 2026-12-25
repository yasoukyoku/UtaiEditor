// SPDX-License-Identifier: GPL-3.0-or-later
use utai_drill_kit::readings::{self, State, Sync, Transport};
#[test]
fn page_poll_waits_for_relay_and_records_the_last_reading() {
    use std::time::Duration;
    use utai_drill_kit::{
        Status,
        application::{TestPage, is_export_complete, is_playing, poll_reading},
    };
    use utai_harness::Deadline;
    for (id, code, expected, stale, good) in [
        (
            "transport",
            "PAGE_PLAYING",
            is_playing as fn(&str) -> bool,
            "unknown",
            "playing at frame 0".to_string(),
        ),
        (
            "task",
            "PAGE_EXPORT",
            is_export_complete as fn(&str) -> bool,
            "none",
            format!(
                "export completed {0}/{0}",
                utai_harness::smoke::DEFAULT_FRAMES
            ),
        ),
        (
            "failure",
            "PAGE_FAILURE",
            (|text: &str| text == "none") as fn(&str) -> bool,
            "IPC_TIMEOUT: pending",
            "none".to_string(),
        ),
    ] {
        let mut page = TestPage::default();
        page.readings
            .insert(id.into(), [stale.to_string(), good.clone()].into());
        let wait = Deadline::after("poll test", "page relay", Duration::from_secs(3));
        let result = poll_reading(&mut page, "main", id, code, expected, &wait).unwrap();
        assert_eq!(result.status, Status::Pass);
        assert_eq!(result.numbers["last"], good);
        assert!(result.numbers["seconds"].as_f64().unwrap() >= 0.005);
        let mut page = TestPage::default();
        page.readings.insert(
            id.into(),
            std::iter::repeat_n(stale.to_string(), 300).collect(),
        );
        let wait = Deadline::after("poll test", "page relay", Duration::from_millis(25));
        let result = poll_reading(&mut page, "main", id, code, expected, &wait).unwrap();
        assert_eq!(result.status, Status::Finding);
        assert_eq!(result.numbers["last"], stale);
    }
}
#[test]
fn window_reading_has_id_kind_and_object_parameters() {
    assert_eq!(readings::window("main main {}").unwrap().id, "main");
    let window = readings::window("w2 slice {\"from\":\"main\"}").unwrap();
    assert_eq!(window.params["from"], "main");
    for text in [
        "main",
        "w1 slice {}",
        "main main []",
        "main main {",
        "unknown main {}",
    ] {
        assert!(readings::window(text).is_err());
    }
}
#[test]
fn sync_waits_for_a_measurement_and_preserves_round_trip() {
    assert_eq!(readings::sync("not measured").unwrap(), Sync::Waiting);
    assert_eq!(
        readings::sync("offset -42, round trip 123 us").unwrap(),
        Sync::Measured {
            offset: -42,
            round_trip_us: 123
        }
    );
    assert!(matches!(
        readings::sync("failed: IPC_TIMEOUT: sync failed").unwrap(),
        Sync::Failed { .. }
    ));
    for text in [
        "offset",
        "offset no, round trip 10 us",
        "offset 1, round trip -1 us",
        "failed:",
        "failed: no code",
    ] {
        assert!(readings::sync(text).is_err());
    }
}
#[test]
fn transport_reading_names_state_and_frame() {
    assert_eq!(readings::transport("unknown").unwrap(), Transport::Unknown);
    assert_eq!(
        readings::transport("playing at frame 42").unwrap(),
        Transport::Known {
            state: State::Playing,
            frame: 42
        }
    );
    assert_eq!(
        readings::transport("stopped at frame 0").unwrap(),
        Transport::Known {
            state: State::Stopped,
            frame: 0
        }
    );
    for text in [
        "playing 42",
        "bad at frame 1",
        "stopped at frame -1",
        "stopped at frame 1 trailing",
    ] {
        assert!(readings::transport(text).is_err());
    }
}
#[test]
fn task_reading_preserves_progress_and_unknown_total() {
    assert_eq!(readings::task("none").unwrap(), None);
    let task = readings::task("export running 20/100").unwrap().unwrap();
    assert_eq!((task.done, task.total), (20, Some(100)));
    assert_eq!(
        readings::task("export completed 100/100")
            .unwrap()
            .unwrap()
            .state,
        "completed"
    );
    assert_eq!(
        readings::task("export running 0/?").unwrap().unwrap().total,
        None
    );
    for text in [
        "export",
        "export unknown 1/2",
        "export completed 3/2",
        "export running x/2",
        "export completed 1/2 trailing",
    ] {
        assert!(readings::task(text).is_err());
    }
}
#[test]
fn audio_reading_has_a_time_on_the_scale_of_the_logs_for_each_state() {
    assert_eq!(readings::heard("").unwrap(), []);
    let first = "2026-01-02T03:04:05.006Z running";
    let heard = readings::heard(&format!("{first}, 2026-01-02T03:04:06.007Z restarting")).unwrap();
    // The same time in a log, on a machine that is nine hours ahead.
    let log = utai_harness::verdict::timestamp_ms("2026-01-02T12:04:05.006+09:00");
    assert_eq!(Some(heard[0].ms), log);
    assert_eq!(heard[1].ms - heard[0].ms, 1001);
    let states: Vec<_> = heard.iter().map(|heard| heard.state.as_str()).collect();
    assert_eq!(states, ["running", "restarting"]);
    for text in [
        "running",
        "2026-01-02T03:04:05.006Z",
        "2026-01-02T03:04:05.006Z paused",
        "2026-01-02T03:04:05.006 running",
        "2026-01-02T03:04:05Z running",
    ] {
        assert!(readings::heard(text).is_err(), "{text}");
    }
}
#[test]
fn failure_reading_requires_a_code_and_text() {
    assert_eq!(readings::failure("none").unwrap(), None);
    let failure = readings::failure("EXPORT_FAILED: export failed")
        .unwrap()
        .unwrap();
    assert_eq!(failure.code, "EXPORT_FAILED");
    assert_eq!(failure.text, "export failed");
    for text in ["failed", "EXPORT_FAILED:", "bad: message", ": message"] {
        assert!(readings::failure(text).is_err());
    }
}
