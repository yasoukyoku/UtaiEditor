// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
#[test]
fn loss_decision_holds_only_playing_at_the_last_published_frame() {
    let loss = loss_decision(&TransportState::Playing, 12345, 0x88890004, true).unwrap();
    assert_eq!(loss.frame, 12345);
    let hold = loss.hold.unwrap();
    assert_eq!(hold.error.code, "AUDIO_OUTPUT_LOST");
    assert_eq!(hold.error.params["hresult"], "0x88890004");
    assert_eq!(
        hold.error.english_detail,
        "The output stream failed while it was in use."
    );
    assert!(hold.progress.is_none());
    for state in [
        TransportState::Paused,
        TransportState::Stopped,
        TransportState::Held,
    ] {
        assert!(
            loss_decision(&state, 17, 0x88890004, true)
                .unwrap()
                .hold
                .is_none()
        );
    }
    assert!(loss_decision(&TransportState::Playing, 17, 0x88890004, false).is_none());
    assert!(loss_decision(&TransportState::Playing, 17, 0, true).is_none());
}
#[test]
fn caught_panics_map_to_load_and_export_errors() {
    let load =
        loader::decode_caught::<()>("source.wav", "distinctive", || panic!("decode test panic"));
    let error = load.unwrap_err();
    assert_eq!(error.code, "DECODE_CORRUPT");
    assert_eq!(error.params["path"], "source.wav");
    assert!(error.english_detail.contains("distinctive"));
    assert!(error.english_detail.contains("source.wav"));
    let export = export::render_caught::<()>(|| panic!("export test panic"));
    assert_eq!(export.unwrap_err().code, "EXPORT_FAILED");
}
#[test]
fn transport_changed_after_load_keeps_newer_and_drops_older_block() {
    let loaded_transport = (7 << 1) | 1;
    let transport_changed_after_load = 8 << 1;
    let mut reloaded = false;
    assert_eq!(
        rt::transport_for_block(loaded_transport, 8, || {
            reloaded = true;
            transport_changed_after_load
        }),
        (transport_changed_after_load, true)
    );
    assert_eq!(
        rt::transport_for_block(loaded_transport, 8, || 9 << 1),
        (9 << 1, false)
    );
    assert!(
        reloaded,
        "a newer block must reload generation and playing together"
    );
    assert_eq!(
        rt::transport_for_block(transport_changed_after_load, 7, || panic!(
            "an older block does not reload"
        )),
        (transport_changed_after_load, false)
    );
    assert_eq!(
        rt::transport_for_block(loaded_transport, 7, || panic!(
            "a current block does not reload"
        )),
        (loaded_transport, true)
    );
}
#[test]
fn a_panic_outside_a_clip_is_a_coded_load_error_without_a_clip() {
    let error = loader::load_caught::<()>(|| panic!("assembly test panic")).unwrap_err();
    assert_eq!(error.code, "DECODE_CORRUPT");
    assert_eq!(error.params["path"], "");
    assert_eq!(
        error.english_detail,
        "Load preparation panicked outside a clip."
    );
    let inner = loader::load_caught::<()>(|| {
        loader::decode_caught("inner.wav", "clip-inner", || panic!("clip test panic"))
    })
    .unwrap_err();
    assert_eq!(inner.params["path"], "inner.wav");
    assert!(inner.english_detail.contains("clip-inner"));
}
#[test]
fn export_thread_start_failure_detail_is_fixed_english_with_the_os_number() {
    let error = export::thread_failed(&std::io::Error::from_raw_os_error(8));
    assert_eq!(error.code, "EXPORT_FAILED");
    assert!(error.params.is_empty());
    assert_eq!(
        error.english_detail,
        "Export thread could not start (os error 8)."
    );
}
#[test]
fn cleanup_cancels_only_jobs_before_their_commit_point() {
    for (before, cancelled, after) in [
        (export::RUNNING, true, export::CANCELLED),
        (export::CANCELLED, true, export::CANCELLED),
        (export::COMMITTING, false, export::COMMITTING),
        (export::ENDED, false, export::ENDED),
    ] {
        let status = AtomicU8::new(before);
        assert_eq!(export::cancel_for_cleanup(&status), cancelled, "{before}");
        assert_eq!(status.load(Ordering::Acquire), after);
    }
}
/// The two failures of a commit: before the rename nothing has changed; after it the new file is there.
#[test]
fn an_export_that_is_in_place_has_not_failed() {
    let folder = std::env::temp_dir().join(format!("audio-commit-test-{}", std::process::id()));
    fs::create_dir(&folder).unwrap();
    let log = Logger::new(&folder, "commit-test", "audio", &"0".repeat(32)).unwrap();
    let commit = |replaced| {
        let failure = utai_storage::Failure {
            path: "out.wav".into(),
            os_error: 1117,
            waited: None,
            replaced,
        };
        export::committed("out.wav", Err(failure), &log)
    };
    let error = commit(false).unwrap_err();
    assert_eq!(error.code, "STORAGE_CANNOT_WRITE");
    assert_eq!(error.params["os_error"], 1117);
    commit(true).unwrap();
    let text = fs::read_to_string(log.current_path().unwrap()).unwrap();
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(text.contains(r#""evt":"export.flushFailed""#), "{text}");
    drop(log);
    fs::remove_dir_all(folder).unwrap();
}
fn job(
    thread: Option<thread::JoinHandle<()>>,
    terminal: Arc<Mutex<Option<ExportFinished>>>,
) -> export::Job {
    export::Job {
        serial: 1,
        request: ExportRun {
            task_id: "late".into(),
            revision: 1,
            output_path: "out.wav".into(),
            temp_path: "out.wav.partial".into(),
            format: ExportFormat::Wav,
            bit_depth: 16,
            sample_format: SampleFormat::Int,
            range_frames: FrameRange {
                start_frame: 0,
                end_frame: 1,
            },
            include_metronome: false,
            started_at: "2026-01-01T00:00:00.000+00:00".into(),
        },
        status: Arc::new(AtomicU8::new(export::COMMITTING)),
        progress: 0,
        terminal,
        thread,
    }
}
#[test]
fn a_committing_worker_is_awaited_and_an_unfinished_one_is_left_unreported() {
    let terminal = Arc::new(Mutex::new(None));
    let recorded = terminal.clone();
    let (release, wait) = mpsc::channel::<()>();
    let worker = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        *recorded.lock().unwrap() = Some(ExportFinished {
            task_id: "late".into(),
            outcome: Outcome::Completed,
            error: None,
        });
        // The worker's last send may wait for room after the terminal is recorded.
        let _ = wait.recv();
    });
    let mut late = job(Some(worker), terminal);
    let started = Instant::now();
    let finished = terminal_until(&mut late, started + Duration::from_secs(10)).unwrap();
    assert_eq!(finished.outcome, Outcome::Completed);
    assert!(started.elapsed() < Duration::from_secs(5));
    drop(release);

    let (hold, stuck) = mpsc::channel::<()>();
    let stuck = thread::spawn(move || {
        let _ = stuck.recv();
    });
    let mut unfinished = job(Some(stuck), Arc::new(Mutex::new(None)));
    let started = Instant::now();
    assert!(terminal_until(&mut unfinished, started + Duration::from_millis(100)).is_none());
    assert!(started.elapsed() >= Duration::from_millis(100));
    assert!(unfinished.thread.is_none());
    drop(hold);
}
