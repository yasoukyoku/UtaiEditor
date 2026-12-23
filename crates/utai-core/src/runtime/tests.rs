// SPDX-License-Identifier: GPL-3.0-or-later
//! Core in the process of the tests, between a guardian, clients and a stand-in for audio, with a disk that follows a
//! script. What a real disk and the end of a process do is in `tests/core_journal.rs`.
use super::*;
use crate::journal::tests::{
    Editor, add_clip, add_track, gain, journal_of, set_format,
    thread::{DEADLINE, DISK_FULL, Disk, Gate, Root, Script, another_core_goes_on, until},
};
use std::{collections::VecDeque, thread::JoinHandle};
use utai_ipc::RunId;
use utai_stand_in_audio::{Handle, Options, Received};

#[path = "../../tests/support/peers.rs"]
mod peers;
use peers::{Client, Guardian, is_done, send_shutdown};

const CLIP: &str = "00000000-0000-4000-8000-0000000000c1";
const OTHER_CLIP: &str = "00000000-0000-4000-8000-0000000000c2";
const OTHER_DOCUMENT: &str = "00000000-0000-4000-8000-0000000000d2";

struct Running {
    root: Root,
    run: RunId,
    script: Arc<Mutex<Script>>,
    guardian: Guardian,
    audio: Handle,
    core: Option<JoinHandle<i32>>,
}
impl Running {
    fn start(root: Root, change: impl FnOnce(&mut Script)) -> Self {
        let run = RunId::generate().unwrap();
        let (disk, script) = Disk::new(&root);
        change(&mut script.lock().unwrap());
        let log_dir = root.0.join("logs");
        let log = Logger::new(&log_dir, "core", "core", run.as_str()).unwrap();
        let config = Config {
            run: run.clone(),
            instance: "core".into(),
            guardian_pipe: String::new(),
            core_pipe: String::new(),
            audio_pipe: String::new(),
            app_root: root.0.clone(),
            data_root: root.0.clone(),
            log_dir,
            diag: true,
        };
        let listener = Guardian::listen(&run);
        let audio = utai_stand_in_audio::start(run.clone(), Options::default()).unwrap();
        let core = thread::spawn(move || serve(config, Arc::new(log), disk));
        Self {
            guardian: Guardian::accept(listener, &run),
            root,
            run,
            script,
            audio,
            core: Some(core),
        }
    }
    /// A core with a document that these commands made.
    fn with(commands: &[DocCommand]) -> (Self, Client) {
        let core = Self::start(Root::new(), |_| {});
        let mut client = core.client();
        for command in commands {
            apply(&mut client, command);
        }
        (core, client)
    }
    /// A window, once core has admitted it and has audio.
    fn client(&self) -> Client {
        let mut client = Client::connect(&self.run, "shell", None).unwrap();
        while client.notice::<EngineStatusMethod>(5).state != EngineState::Running {}
        client
    }
    fn script(&self, change: impl FnOnce(&mut Script)) {
        change(&mut self.script.lock().unwrap());
    }
    /// The next append waits. Returns what tells that it does, and what lets it go on when it is dropped.
    fn gate(&self) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (gate, stands, open) = Gate::new();
        self.script(|script| script.append_waits = Some(gate));
        (stands, open)
    }
    fn export(&self, client: &Client) -> Id {
        client.send::<ExportStartMethod>(&ExportStart {
            output_path: self.root.0.join("out.wav").to_string_lossy().into(),
            format: ExportFormat::Wav,
            bit_depth: 24,
            sample_format: SampleFormat::Int,
            range_frames: None,
            include_metronome: false,
        })
    }
    /// The loads, with the ids of their clips, and the exports that audio got, in order.
    fn sent_to_audio(&self) -> Vec<(&'static str, u64, Vec<String>)> {
        let received = self.audio.received().into_iter();
        let sent = received.filter_map(|request| match request {
            Received::LoadProject(project) => {
                let clips = project.graph.tracks.into_iter().flat_map(|t| t.clips);
                let clips = clips.map(|clip| clip.clip_id).collect();
                Some(("load", project.revision, clips))
            }
            Received::Export(run) => Some(("export", run.revision, vec![])),
            _ => None,
        });
        sent.collect()
    }
    /// Returns after so many new heartbeats. Core must not end before that.
    fn heartbeats(&self, count: usize) {
        let is = |event: &ConnectionEvent, name: &str| {
            matches!(event, ConnectionEvent::Event(Event::Message(Envelope::Notification { method, .. }))
                if method == name)
        };
        while let Ok(event) = self.guardian.events.try_recv() {
            assert!(!is(&event, SESSION_DONE));
        }
        for _ in 0..count {
            while {
                let event = self.guardian.events.recv_timeout(DEADLINE).unwrap();
                assert!(!is(&event, SESSION_DONE) && !matches!(event, ConnectionEvent::Ended(_)));
                !is(&event, SESSION_HEARTBEAT)
            } {}
        }
    }
    /// Waits until core has ended as the guardian asked it to.
    fn ended(&mut self) {
        assert!(is_done(&self.guardian.events, Instant::now() + DEADLINE));
        assert_eq!(self.core.take().unwrap().join().unwrap(), 0);
    }
    /// Ends core and returns what the next one finds.
    fn end(mut self) -> Document {
        send_shutdown(&self.guardian.connection, 3000);
        self.ended();
        self.root.document()
    }
}
impl Drop for Running {
    fn drop(&mut self) {
        self.guardian.connection.close(Duration::ZERO);
    }
}

fn send(client: &Client, command: &DocCommand) -> Id {
    client.send::<DocApplyMethod>(&DocApply {
        client_seq: 0,
        command: command.clone(),
    })
}
/// Makes a change and takes what core tells of it from what the client got.
fn apply(client: &mut Client, command: &DocCommand) -> u64 {
    let id = send(client, command);
    let applied = client.result::<DocApplyMethod>(&id, 5).unwrap();
    assert!(applied.committed);
    let changed = client.notice::<DocChangedMethod>(5);
    assert_eq!(
        (changed.revision, changed.refetch),
        (applied.revision, None)
    );
    applied.revision
}
fn snapshot(client: &mut Client) -> DocSnapshot {
    client.call::<DocGetSnapshotMethod>(&Empty {}).unwrap()
}
/// Whether the client has an answer that it did not take, or heard of a change or an export.
fn told(client: &Client) -> bool {
    client.saved.iter().any(|message| match message {
        Envelope::Notification { method, .. } => method == DOC_CHANGED || method == TASK_UPDATED,
        _ => true,
    })
}
fn refusal(client: &mut Client, id: &Id) -> (String, Value) {
    refusal_within(client, id, 5)
}
fn refusal_within(client: &mut Client, id: &Id, seconds: u64) -> (String, Value) {
    match client.answer(id, seconds) {
        Envelope::Error { error, .. } => (error.data.code, json!(error.data.params)),
        other => panic!("{other:?}"),
    }
}
/// What a request gets that core lets wait no longer.
fn too_late() -> (String, Value) {
    let params = json!({"component":"core","timeout_ms":10000});
    (IPC_TIMEOUT.into(), params)
}
fn not_recorded(root: &Root) -> (String, Value) {
    let params = json!({"path":root.journal(),"os_error":DISK_FULL});
    ("JOURNAL_WRITE_FAILED".into(), params)
}
fn ending() -> (String, Value) {
    let params = json!({"component":"core","timeout_ms":0});
    (IPC_TIMEOUT.into(), params)
}
fn made_by(commands: &[DocCommand]) -> Document {
    let mut editor = Editor::default();
    editor.group(commands);
    editor.0
}

#[test]
fn temporary_export_name_is_a_sibling_with_a_short_task_id() {
    assert_eq!(
        temporary_path("folder/file.wav", "12345678-0000-4000-8000-000000000000"),
        "folder/file.wav.12345678.utai-partial"
    );
}
#[test]
fn random_ids_have_the_uuid_version_and_variant() {
    let a = platform::uuid();
    let b = platform::uuid();
    assert!(utai_doc::valid_uuid(&a));
    assert_ne!(a, b);
    assert_eq!(&a[14..15], "4");
    assert!("89ab".contains(&a[19..20]));
}

#[test]
fn nobody_hears_of_a_change_before_it_is_recorded_and_those_that_wait_share_a_record() {
    let (core, mut client) = Running::with(&[set_format(), add_track()]);
    let recorded = core.root.read();
    let (stands, open) = core.gate();
    let mut asked = vec![(send(&client, &add_clip(CLIP, 10)), "applied 3")];
    stands.recv_timeout(DEADLINE).unwrap();
    asked.push((core.export(&client), "export"));
    for (n, name) in [
        "applied 4",
        "applied 5",
        "applied 6",
        "applied 7",
        "applied 8",
    ]
    .into_iter()
    .enumerate()
    {
        asked.push((send(&client, &gain(-(n as f64))), name));
    }
    // Core answers this one after it has taken all the others.
    let seen = snapshot(&mut client);
    assert_eq!((seen.revision, seen.tracks.len()), (2, 1));
    core.heartbeats(2);
    snapshot(&mut client);
    assert!(!told(&client), "{:?}", client.saved);
    assert_eq!(core.root.read(), recorded);
    let loads = [("load", 1, vec![]), ("load", 2, vec![])];
    // Audio has a pipe of its own, so what comes there has no order with what a window gets.
    until(|| core.sent_to_audio().len() >= loads.len());
    assert_eq!(core.sent_to_audio(), loads);

    drop(open);
    let mut heard = vec![];
    let mut others = VecDeque::new();
    let mut task = None;
    while heard.len() < 13 {
        match client.find(5, |_| true) {
            Envelope::Response { id, result } => {
                let name = asked.iter().find(|(asked, _)| *asked == id).unwrap().1;
                match result["revision"].as_u64() {
                    Some(revision) => assert_eq!(name, format!("applied {revision}")),
                    None => task = Some(decode::<TaskId>(result).task_id),
                }
                heard.push(name.to_owned());
            }
            Envelope::Notification { method, params } if method == DOC_CHANGED => {
                assert_eq!(params["changes"].as_array().unwrap().len(), 1);
                heard.push(format!("changed {}", params["revision"]));
            }
            // The export can end before the second record.
            other @ Envelope::Notification { .. } => others.push_back(other),
            other => panic!("{other:?}"),
        }
    }
    client.saved = others;
    let first = ["applied 3", "changed 3", "export"].map(str::to_owned);
    let applied = (4..=8).map(|revision| format!("applied {revision}"));
    let changed = (4..=8).map(|revision| format!("changed {revision}"));
    let expected: Vec<_> = first.into_iter().chain(applied).chain(changed).collect();
    assert_eq!(heard, expected);
    let ended = client.terminal(&task.unwrap());
    assert_eq!(ended.state, TaskState::Completed);
    // The export has the clip and none of the later changes, and each record is loaded once.
    let clip = vec![CLIP.to_owned()];
    let sent = [
        ("load", 3, clip.clone()),
        ("export", 3, vec![]),
        ("load", 8, clip),
    ];
    until(|| core.sent_to_audio().len() >= 5);
    assert_eq!(core.sent_to_audio()[2..], sent);
    let written = core.root.read()[recorded.len()..].to_vec();
    let records = written.iter().filter(|byte| **byte == b'\n').count();
    assert_eq!(records, 2);
    assert_eq!(core.end().revision(), 8);
}

#[test]
fn changes_that_cannot_be_recorded_are_not_made_and_the_next_one_goes_on() {
    // A part of the record was written; the flush failed; after that the record could not be cut off either.
    for (written, cuts_fail) in [(20, 0), (usize::MAX, 0), (usize::MAX, 1)] {
        let (core, mut client) = Running::with(&[set_format(), add_track()]);
        let (stands, open) = core.gate();
        core.script(|script| {
            script.append_fails_after = Some(written);
            script.cuts_fail = cuts_fail;
        });
        let mut asked = vec![send(&client, &gain(-1.0))];
        stands.recv_timeout(DEADLINE).unwrap();
        asked.extend([send(&client, &gain(-2.0)), core.export(&client)]);
        snapshot(&mut client);
        drop(open);
        for id in &asked {
            assert_eq!(refusal(&mut client, id), not_recorded(&core.root));
        }
        assert_eq!(snapshot(&mut client).revision, 2);
        assert!(!told(&client), "{:?}", client.saved);
        let refused = core.root.logged("core.docRefused");
        assert_eq!(refused.len(), 1);
        assert_eq!(
            (&refused[0]["requests"], &refused[0]["replaced"]),
            (&json!(3), &json!(false))
        );

        assert_eq!(apply(&mut client, &gain(-3.0)), 3);
        let expected = made_by(&[set_format(), add_track(), gain(-3.0)]);
        assert_eq!(core.end(), expected);
    }
}

#[test]
fn an_export_that_waits_too_long_for_the_disk_is_not_begun_and_the_change_before_it_is_made() {
    let (core, mut client) = Running::with(&[set_format(), add_track(), add_clip(CLIP, 10)]);
    let (stands, open) = core.gate();
    let change = send(&client, &gain(-1.0));
    stands.recv_timeout(DEADLINE).unwrap();
    let export = core.export(&client);
    assert_eq!(refusal_within(&mut client, &export, 15), too_late());
    drop(open);
    let applied = client.result::<DocApplyMethod>(&change, 5).unwrap();
    assert_eq!(applied.revision, 4);
    // This one goes to audio behind everything that came before it.
    let export = core.export(&client);
    let task = client.result::<ExportStartMethod>(&export, 5).unwrap();
    assert_eq!(client.terminal(&task.task_id).state, TaskState::Completed);
    let sent = core.sent_to_audio();
    let exports: Vec<_> = sent.iter().filter(|(what, ..)| *what == "export").collect();
    assert_eq!(exports, [&("export", 4, vec![])]);
    assert_eq!(core.end().revision(), 4);
}

/// Core cannot say what its journal has, and before it looks this happens to the file.
fn in_doubt(
    core: &Running,
    client: &mut Client,
    meanwhile: impl FnOnce(&std::path::Path) + Send + 'static,
) {
    core.script(|script| {
        script.append_fails_after = Some(usize::MAX);
        script.cuts_fail = 1;
        script.meanwhile = Some(Box::new(meanwhile));
    });
    let id = send(client, &gain(-1.0));
    assert_eq!(refusal(client, &id), not_recorded(&core.root));
}

#[test]
fn a_record_that_another_core_wrote_stays_and_every_window_fetches_that_document() {
    let ours = [set_format(), add_track(), add_clip(CLIP, 10)];
    let (core, mut client) = Running::with(&ours);
    let mut second = core.client();
    let (gate, stands, open) = Gate::new();
    in_doubt(&core, &mut client, move |path| {
        another_core_goes_on(path);
        gate.pass();
    });
    let mut asked = vec![send(&client, &gain(-9.0))];
    stands.recv_timeout(DEADLINE).unwrap();
    asked.extend([send(&client, &gain(-8.0)), core.export(&client)]);
    assert_eq!(snapshot(&mut client).revision, 3);
    drop(open);
    for id in &asked {
        assert_eq!(refusal(&mut client, id), not_recorded(&core.root));
    }
    for window in [&mut client, &mut second] {
        let changed = window.notice::<DocChangedMethod>(5);
        assert_eq!((changed.revision, changed.refetch), (5, Some(true)));
        assert_eq!(changed.changes, None);
        assert_eq!(snapshot(window).revision, 5);
    }
    assert_eq!(apply(&mut client, &gain(-8.0)), 6);
    let theirs = [&ours[..], &[gain(-1.0), gain(-7.0), gain(-8.0)]].concat();
    assert_eq!(core.end(), made_by(&theirs));
}

#[test]
fn another_document_never_passes_as_the_one_before_whatever_its_revision_is() {
    let ours = [set_format(), add_track(), add_clip(CLIP, 10), gain(-2.0)];
    let mut same = ours.clone();
    same[2] = add_clip(OTHER_CLIP, 10);
    let theirs = vec![OTHER_CLIP.to_owned()];
    for (own_id, document, clips) in [
        (true, made_by(&same), theirs.clone()),
        (false, made_by(&same[..3]), theirs),
        // It has no format yet, so there is no project.
        (false, made_by(&[add_track()]), vec![]),
    ] {
        let (core, mut client) = Running::with(&ours);
        let id = core.root.header()["document"].as_str().unwrap().to_owned();
        let id = if own_id { id } else { OTHER_DOCUMENT.into() };
        let bytes = journal_of(&id, &document);
        in_doubt(&core, &mut client, move |path| {
            fs::write(path, bytes).unwrap()
        });
        let next = send(&client, &gain(-3.0));
        assert_eq!(refusal(&mut client, &next), not_recorded(&core.root));
        let revision = document.revision();
        let changed = client.notice::<DocChangedMethod>(5);
        assert_eq!((changed.revision, changed.refetch), (revision, Some(true)));

        let export = core.export(&client);
        // Audio must not go on with the old project, also when it cannot load the new one.
        let mut sent = vec![("load", 0, vec![])];
        if document.sample_rate_hz().is_some() {
            sent.push(("load", revision, clips));
            let task = client.result::<ExportStartMethod>(&export, 5).unwrap();
            assert_eq!(client.terminal(&task.task_id).state, TaskState::Completed);
            sent.push(("export", revision, vec![]));
        } else {
            let empty = ("EXPORT_RANGE_EMPTY".into(), json!({}));
            assert_eq!(refusal(&mut client, &export), empty);
            until(|| core.sent_to_audio().len() == 5);
        }
        assert_eq!(core.sent_to_audio()[4..], sent);
        assert_eq!(core.end(), document);
    }
}

/// A data root with a journal, and a core whose opening waits at a gate.
fn opening(document: &Document) -> (Running, mpsc::Receiver<()>, mpsc::Sender<()>) {
    let root = Root::new();
    fs::create_dir(root.0.join("recovery")).unwrap();
    fs::write(root.journal(), journal_of(OTHER_DOCUMENT, document)).unwrap();
    let (gate, stands, open) = Gate::new();
    let core = Running::start(root, |script| {
        script.meanwhile = Some(Box::new(move |_| gate.pass()));
    });
    stands.recv_timeout(DEADLINE).unwrap();
    (core, stands, open)
}

#[test]
fn while_the_journal_is_opened_only_what_needs_the_document_waits() {
    let theirs = [set_format(), add_track(), add_clip(CLIP, 10)];
    let (core, _stands, open) = opening(&made_by(&theirs));
    let mut client = core.client();
    let seen = client.send::<DocGetSnapshotMethod>(&Empty {});
    let changed = send(&client, &gain(-1.0));
    let export = core.export(&client);
    client
        .call::<SettingsGetMethod>(&SettingsGet { key: None })
        .unwrap();
    core.heartbeats(2);
    client.call::<TaskListMethod>(&Empty {}).unwrap();
    assert!(!told(&client), "{:?}", client.saved);
    assert!(core.sent_to_audio().is_empty());

    drop(open);
    let seen = client.result::<DocGetSnapshotMethod>(&seen, 5).unwrap();
    assert_eq!((seen.revision, seen.tracks.len()), (3, 1));
    let applied = client.result::<DocApplyMethod>(&changed, 5).unwrap();
    assert_eq!(applied.revision, 4);
    let task = client.result::<ExportStartMethod>(&export, 5).unwrap();
    assert_eq!(client.terminal(&task.task_id).state, TaskState::Completed);
    let clip = vec![CLIP.to_owned()];
    let sent = [
        ("load", 3, clip.clone()),
        ("load", 4, clip),
        ("export", 4, vec![]),
    ];
    assert_eq!(core.sent_to_audio(), sent);
    let expected = [&theirs[..], &[gain(-1.0)]].concat();
    assert_eq!(core.end(), made_by(&expected));
}

#[test]
fn an_opening_that_does_not_end_keeps_no_request_waiting_and_not_the_end_of_core() {
    let (mut core, _stands, open) = opening(&made_by(&[set_format()]));
    let mut client = core.client();
    let waits = client.send::<DocGetSnapshotMethod>(&Empty {});
    assert_eq!(refusal_within(&mut client, &waits, 15), too_late());
    let asked = [
        client.send::<DocGetSnapshotMethod>(&Empty {}),
        send(&client, &gain(-1.0)),
    ];
    client.call::<TaskListMethod>(&Empty {}).unwrap();
    send_shutdown(&core.guardian.connection, 3000);
    for id in &asked {
        assert_eq!(refusal(&mut client, id), ending());
    }
    core.ended();
    drop(open);
    assert_eq!(core.root.document(), made_by(&[set_format()]));
}

#[test]
fn a_shutdown_waits_for_what_is_on_its_way_to_the_disk_and_core_goes_on_taking_inputs() {
    let (mut core, mut client) = Running::with(&[set_format(), add_track()]);
    let (stands, open) = core.gate();
    let mut asked = vec![send(&client, &gain(-1.0))];
    stands.recv_timeout(DEADLINE).unwrap();
    asked.push(send(&client, &gain(-2.0)));
    let export = core.export(&client);
    snapshot(&mut client);
    send_shutdown(&core.guardian.connection, 30_000);
    until(|| !core.root.logged("core.shutdown").is_empty());
    // More than the input channel of core holds, so core has to go on taking them.
    let sender = client.connection.sender();
    for _ in 0..300 {
        let id = sender.allocate_request_id().unwrap();
        let wait = SendWait::Until(Instant::now() + DEADLINE);
        let sent = sender.send_request::<DocGetSnapshotMethod>(id.clone(), &Empty {}, wait);
        sent.unwrap();
        asked.push(id);
    }
    let refused = send(&client, &gain(-3.0));
    core.heartbeats(1);
    drop(open);
    for (n, id) in asked.iter().enumerate() {
        match (n, client.answer(id, 10)) {
            (0 | 1, Envelope::Response { result, .. }) => assert_eq!(result["revision"], n + 3),
            (2.., Envelope::Response { .. }) => {}
            other => panic!("{other:?}"),
        }
    }
    // What core does not begin any more.
    for id in [&refused, &export] {
        assert_eq!(refusal(&mut client, id), ending());
    }
    core.ended();
    let expected = [set_format(), add_track(), gain(-1.0), gain(-2.0)];
    assert_eq!(core.root.document(), made_by(&expected));
}

#[test]
fn a_shutdown_ends_without_an_answer_when_the_disk_gives_none() {
    let (mut core, mut client) = Running::with(&[set_format(), add_track()]);
    let (stands, open) = core.gate();
    send(&client, &gain(-1.0));
    stands.recv_timeout(DEADLINE).unwrap();
    send_shutdown(&core.guardian.connection, 1000);
    core.ended();
    loop {
        match client.events.recv_timeout(DEADLINE).unwrap() {
            ConnectionEvent::Event(Event::Message(message)) => client.saved.push_back(message),
            ConnectionEvent::Ended(_) => break,
            _ => {}
        }
    }
    assert!(!told(&client), "{:?}", client.saved);
    // It would have been wrong to say that the change was not made.
    drop(open);
    assert_eq!(core.root.document().revision(), 3);
}

#[test]
fn a_test_project_is_recorded_as_one_and_an_edited_document_is_not() {
    let (core, mut client) = Running::with(&[set_format()]);
    assert_eq!(core.root.header()["test"], Value::Null);
    let params = json!({"wavPath":r"\\server\share\a.wav","lengthFrames":1000});
    let project = json!({"template":"wavPlayback","seed":1,"params":params});
    let made = client.call::<DocNewTestProjectMethod>(&decode(project));
    let revision = made.unwrap().revision;
    let changed = client.notice::<DocChangedMethod>(5);
    assert_eq!((changed.revision, changed.refetch), (revision, Some(true)));
    let header = core.root.header();
    assert_eq!(
        (&header["test"], &header["revision"]),
        (&json!(true), &json!(revision))
    );
    assert_eq!(core.end().revision(), revision);
}
