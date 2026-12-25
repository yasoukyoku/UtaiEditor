// SPDX-License-Identifier: GPL-3.0-or-later
//! Core in the process of the tests, between a guardian, clients and a stand-in for audio, with a disk that follows a
//! script. What a real disk and the end of a process do is in `tests/core_journal.rs`.
use super::*;
use crate::journal::tests::{
    Editor, add_clip, add_track, gain, journal_of, set_format,
    thread::{
        DEADLINE, DISK_FULL, Disk, Gate, Root, STUCK, Script, another_core_goes_on, header_end,
        until, with_damage,
    },
};
use std::{collections::VecDeque, thread::JoinHandle};
use utai_ipc::RunId;
use utai_stand_in_audio::{Handle, Options, Received};

mod alone;
mod audio;
mod away;
mod back;
mod diagnosis;
mod export_records;
mod orders;
#[path = "../../tests/support/peers.rs"]
mod peers;
mod start_again;
mod stop_all;
use peers::{Client, Guardian, is_done, send_shutdown};

const CLIP: &str = "00000000-0000-4000-8000-0000000000c1";
const OTHER_CLIP: &str = "00000000-0000-4000-8000-0000000000c2";
const OTHER_DOCUMENT: &str = "00000000-0000-4000-8000-0000000000d2";

/// The gates at which the next calls for the files of the exports wait, and what was written.
#[derive(Default)]
struct ExportCalls {
    /// Behind the reading, before core gets the records.
    read: Option<Gate>,
    write: Option<Gate>,
    look: Option<Gate>,
    written: Vec<Stage>,
}
/// The real files of the exports, on a disk that stands still when a test wants it.
struct ExportDisk(records::Files, Arc<Mutex<ExportCalls>>);
impl ExportDisk {
    fn pass(&self, which: fn(&mut ExportCalls) -> &mut Option<Gate>) {
        let gate = which(&mut self.1.lock().unwrap()).take();
        if let Some(gate) = gate {
            gate.pass();
        }
    }
}
impl records::Disk for ExportDisk {
    fn read(&self) -> Vec<Record> {
        let records = self.0.read();
        self.pass(|calls| &mut calls.read);
        records
    }
    fn write(&self, record: &Record, again: bool) -> Result<(), ErrorObject> {
        self.1.lock().unwrap().written.push(record.stage);
        self.pass(|calls| &mut calls.write);
        self.0.write(record, again)
    }
    fn remove(&self, task: &str, again: bool) -> bool {
        self.0.remove(task, again)
    }
    fn look(&self, run: &ExportRun) -> Remains {
        self.pass(|calls| &mut calls.look);
        self.0.look(run)
    }
    fn last_events(&self, instance: &str, pid: u32) -> Vec<String> {
        self.0.last_events(instance, pid)
    }
}

struct Running {
    root: Root,
    run: RunId,
    script: Arc<Mutex<Script>>,
    export_calls: Arc<Mutex<ExportCalls>>,
    guardian: Guardian,
    audio: Handle,
    core: Option<JoinHandle<i32>>,
}
impl Running {
    fn start(root: Root, change: impl FnOnce(&mut Script)) -> Self {
        Self::beside(Options::default(), root, change)
    }
    /// Audio is there before core.
    fn beside(audio: Options, root: Root, change: impl FnOnce(&mut Script)) -> Self {
        let run = RunId::generate().unwrap();
        let (disk, script) = Disk::new(&root);
        change(&mut script.lock().unwrap());
        let log_dir = root.0.join("logs");
        let log = Arc::new(Logger::new(&log_dir, "core", "core", run.as_str()).unwrap());
        let export_calls = Arc::<Mutex<ExportCalls>>::default();
        let files = records::Files::new(root.0.clone(), log_dir.clone(), run.as_str(), log.clone());
        let files = ExportDisk(files, export_calls.clone());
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
        let audio = utai_stand_in_audio::start(run.clone(), audio).unwrap();
        let core = thread::spawn(move || serve(config, log, disk, files));
        Self {
            guardian: Guardian::accept(listener, &run),
            root,
            run,
            script,
            export_calls,
            audio,
            core: Some(core),
        }
    }
    /// A core with a document that these commands made.
    fn with(commands: &[DocCommand]) -> (Self, Client) {
        let core = Self::start(Root::new(), |_| {});
        let mut client = core.client();
        client.settle();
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
    /// What core says of audio now.
    fn engine_status(&self) -> EngineStatus {
        let mut client = Client::connect(&self.run, "shell", None).unwrap();
        client.notice::<EngineStatusMethod>(5)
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
    /// The same for the next call of this kind for the files of the exports.
    fn export_gate(
        &self,
        which: fn(&mut ExportCalls) -> &mut Option<Gate>,
    ) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (gate, stands, open) = Gate::new();
        *which(&mut self.export_calls.lock().unwrap()) = Some(gate);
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
    /// All requests that audio got, in order, with the `seq` or the revision.
    fn asked_of_audio(&self) -> Vec<String> {
        let received = self.audio.received().into_iter();
        let name = |request| match request {
            Received::Describe => "describe".to_owned(),
            Received::LoadProject(project) => format!("load {}", project.revision),
            Received::Transport(command) => format!("{:?} {}", command.op, command.seq),
            Received::Export(run) => format!("export {}", run.revision),
            Received::Cancel(_) => "cancel".to_owned(),
        };
        received.map(name).collect()
    }
    /// Waits until audio got these requests, and only these.
    fn asks(&self, requests: &[&str]) {
        until(|| self.audio.received().len() >= requests.len());
        assert_eq!(self.asked_of_audio(), requests);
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
    fn records(&self) -> Vec<String> {
        records_of(&self.root)
    }
}
/// The task ids of the records on the disk, in order.
fn records_of(root: &Root) -> Vec<String> {
    let Ok(files) = fs::read_dir(root.0.join(r"recovery\exports")) else {
        return vec![];
    };
    let name = |file: std::io::Result<fs::DirEntry>| file.unwrap().file_name();
    let names = files.map(|file| name(file).into_string().unwrap());
    // A file with another ending is one that is being written.
    let ids = names.filter_map(|name| name.strip_suffix(".json").map(str::to_owned));
    let mut ids: Vec<_> = ids.collect();
    ids.sort();
    ids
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
/// Waits until core tells that what a snapshot answers is another thing now, and returns the revision that it names.
fn refetched(client: &mut Client) -> u64 {
    let changed = client.notice::<DocChangedMethod>(15);
    assert_eq!((changed.refetch, changed.changes), (Some(true), None));
    changed.revision
}
fn recover(client: &Client, choice: DocRecoverChoice) -> Id {
    client.send::<DocRecoverMethod>(&DocRecover { choice })
}
/// Why there is no document.
fn no_document(client: &mut Client) -> (String, Value) {
    let id = client.send::<DocGetSnapshotMethod>(&Empty {});
    refusal(client, &id)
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
    while heard.len() < 12 || task.is_none() {
        match client.find(5, |_| true) {
            Envelope::Response { id, result } => {
                let name = asked.iter().find(|(asked, _)| *asked == id).unwrap().1;
                if let Some(revision) = result["revision"].as_u64() {
                    assert_eq!(name, format!("applied {revision}"));
                    heard.push(name.to_owned());
                } else {
                    // This answer waits for audio too, so it has no order with the others.
                    assert_eq!(name, "export");
                    task = Some(decode::<TaskId>(result).task_id);
                }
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
    let first = ["applied 3", "changed 3"].map(str::to_owned);
    let applied = (4..=8).map(|revision| format!("applied {revision}"));
    let changed = (4..=8).map(|revision| format!("changed {revision}"));
    let expected: Vec<_> = first.into_iter().chain(applied).chain(changed).collect();
    assert_eq!(heard, expected);
    let ended = client.terminal(&task.unwrap());
    assert_eq!(ended.state, TaskState::Completed);
    // The export has the clip and none of the later changes, and audio ends with those. They can be there before the
    // export has its record.
    let clip = vec![CLIP.to_owned()];
    let (old, new) = (("load", 3, clip.clone()), ("load", 8, clip));
    let export = ("export", 3, vec![]);
    let after = [
        old.clone(),
        new.clone(),
        old.clone(),
        export.clone(),
        new.clone(),
    ];
    let sent = [old, export, new];
    let as_expected = || {
        let received = &core.sent_to_audio()[2..];
        received == sent || received == after
    };
    until(as_expected);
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
        script.cuts_fail = STUCK;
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
    assert_eq!(refetched(&mut second), 3);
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
    // What core had is kept, and each window is told.
    let detail = "The journal has another document, at revision 5.";
    let aside = core.root.aside(DocSetAsideReason::Replaced, true, detail);
    for window in [&mut client, &mut second] {
        let changed = window.notice::<DocChangedMethod>(5);
        assert_eq!((changed.revision, changed.refetch), (5, Some(true)));
        assert_eq!(changed.changes, None);
        let seen = snapshot(window);
        assert_eq!((seen.revision, &seen.set_aside), (5, &aside));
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
        let play = json!({"seq":0,"op":"play"});
        client
            .call::<TransportCommandMethod>(&decode(play))
            .unwrap();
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
        assert_eq!(core.asked_of_audio()[5..8], ["Play 1", "Stop 2", "load 0"]);
        assert_eq!(core.end(), document);
    }
}

/// The next opening waits at a gate.
fn opening_waits(script: &mut Script) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (gate, stands, open) = Gate::new();
    script.meanwhile = Some(Box::new(move |_| gate.pass()));
    (stands, open)
}
/// A data root with this journal, and a core whose opening waits at a gate until the sender is dropped.
fn opening(journal: &[u8]) -> (Running, mpsc::Sender<()>) {
    opening_beside(Options::default(), journal)
}
fn opening_beside(audio: Options, journal: &[u8]) -> (Running, mpsc::Sender<()>) {
    let root = Root::new();
    fs::create_dir(root.0.join("recovery")).unwrap();
    fs::write(root.journal(), journal).unwrap();
    let mut gate = None;
    let core = Running::beside(audio, root, |script| gate = Some(opening_waits(script)));
    let (stands, open) = gate.unwrap();
    stands.recv_timeout(DEADLINE).unwrap();
    (core, open)
}

#[test]
fn while_the_journal_is_opened_only_what_needs_the_document_waits() {
    let theirs = [set_format(), add_track(), add_clip(CLIP, 10)];
    let (core, open) = opening(&journal_of(OTHER_DOCUMENT, &made_by(&theirs)));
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
    let (mut core, open) = opening(&journal_of(OTHER_DOCUMENT, &made_by(&[set_format()])));
    let mut client = core.client();
    let waits = client.send::<DocGetSnapshotMethod>(&Empty {});
    let ask = |client: &Client, op: &str| {
        let params = json!({"seq":0,"op":op});
        client.send::<TransportCommandMethod>(&decode(params))
    };
    // Audio has nothing to play before there is a document, and nobody wants it to begin long after the user asked.
    let early = ask(&client, "play");
    let late = json!({"component":"audio","timeout_ms":CORE_AWAY_MS});
    assert_eq!(
        refusal_within(&mut client, &early, 15),
        (IPC_TIMEOUT.into(), late)
    );
    let now = ask(&client, "play");
    let opening = json!({"component":"core","timeout_ms":0});
    assert_eq!(refusal(&mut client, &now), (IPC_TIMEOUT.into(), opening));
    let stop = ask(&client, "stop");
    client.result::<TransportCommandMethod>(&stop, 5).unwrap();
    core.asks(&["describe", "Stop 1"]);
    assert_eq!(refusal_within(&mut client, &waits, 15), too_late());
    let asked = [
        client.send::<DocGetSnapshotMethod>(&Empty {}),
        send(&client, &gain(-1.0)),
        recover(&client, DocRecoverChoice::Again),
        recover(&client, DocRecoverChoice::New),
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
fn a_held_journal_opens_by_itself_and_every_window_fetches_it() {
    let theirs = made_by(&[set_format(), add_track()]);
    let (core, open) = opening(&journal_of(OTHER_DOCUMENT, &theirs));
    let mut windows = [core.client(), core.client()];
    let writer = core.root.writer();
    drop(open);
    let params = json!({"path":core.root.journal(),"os_error":32});
    let held = ("STORAGE_CANNOT_READ".to_owned(), params);
    for window in &mut windows {
        assert_eq!(refetched(window), 0);
        assert_eq!(no_document(window), held);
    }
    // Another try that ends in the same way is no news.
    let again = recover(&windows[0], DocRecoverChoice::Again);
    assert_eq!(refusal(&mut windows[0], &again), held);
    for window in &mut windows {
        assert_eq!(no_document(window), held);
        assert!(!told(window), "{:?}", window.saved);
    }
    assert_eq!(core.root.logged("core.noDocument").len(), 1);
    drop(writer);
    for window in &mut windows {
        assert_eq!(refetched(window), 2);
        assert_eq!(snapshot(window), theirs.snapshot());
    }
    until(|| !core.sent_to_audio().is_empty());
    assert_eq!(core.sent_to_audio(), [("load", 2, vec![])]);
    assert_eq!(core.end(), theirs);
}

#[test]
fn a_window_that_comes_later_is_told_once_to_fetch_what_core_has() {
    let (core, _first) = Running::with(&[set_format(), add_track()]);
    let mut later = core.client();
    assert_eq!(refetched(&mut later), 2);
    assert_eq!(snapshot(&mut later).revision, 2);
    assert!(!told(&later), "{:?}", later.saved);
    core.end();

    let mut damaged = journal_of(OTHER_DOCUMENT, &made_by(&[set_format()]));
    damaged[20] ^= 1;
    let (mut core, open) = opening(&damaged);
    let mut client = core.client();
    drop(open);
    assert_eq!(refetched(&mut client), 0);
    let corrupt = no_document(&mut client);
    let mut later = core.client();
    assert_eq!(refetched(&mut later), 0);
    // While core tries again. That ends in the same way, which is no news, so this window hears nothing more either.
    let mut gate = None;
    core.script(|script| gate = Some(opening_waits(script)));
    let (stands, open) = gate.unwrap();
    let again = recover(&client, DocRecoverChoice::Again);
    stands.recv_timeout(DEADLINE).unwrap();
    let mut meanwhile = core.client();
    assert_eq!(refetched(&mut meanwhile), 0);
    drop(open);
    assert_eq!(refusal(&mut client, &again), corrupt);
    for window in [&mut client, &mut later, &mut meanwhile] {
        assert_eq!(no_document(window), corrupt);
        assert!(!told(window), "{:?}", window.saved);
    }
    send_shutdown(&core.guardian.connection, 3000);
    core.ended();
}

#[test]
fn without_a_document_the_user_can_begin_a_new_one_and_the_old_file_stays() {
    let mut damaged = journal_of(OTHER_DOCUMENT, &made_by(&[set_format(), add_track()]));
    damaged[20] ^= 1;
    let (core, open) = opening(&damaged);
    let (mut client, mut second) = (core.client(), core.client());
    drop(open);
    let params = json!({"path":core.root.journal()});
    let corrupt = ("STORAGE_CORRUPT".to_owned(), params);
    for window in [&mut client, &mut second] {
        assert_eq!(refetched(window), 0);
        assert_eq!(no_document(window), corrupt);
    }
    let again = recover(&client, DocRecoverChoice::Again);
    assert_eq!(refusal(&mut client, &again), corrupt);
    // Core has not ended at any record of it.
    let before = recover(&client, DocRecoverChoice::Before);
    let refused = client.result::<DocRecoverMethod>(&before, 5).unwrap_err();
    assert_eq!(refused.code, INVALID_PARAMS);

    // Without a place for the old file there is no new document.
    let reader = core.root.reader();
    let new = recover(&client, DocRecoverChoice::New);
    let (code, params) = refusal(&mut client, &new);
    assert_eq!(code, "JOURNAL_NOT_KEPT");
    assert_eq!(params["path"], json!(core.root.journal()));
    assert!([5, 32].contains(&params["os_error"].as_u64().unwrap()));
    assert_eq!(no_document(&mut client), corrupt);
    assert!(!told(&client), "{:?}", client.saved);
    assert_eq!(core.root.read(), damaged);
    drop(reader);

    // Everything that comes while it begins waits for it, and only one new document is begun.
    let mut gate = None;
    core.script(|script| gate = Some(opening_waits(script)));
    let (stands, open) = gate.unwrap();
    let new = recover(&client, DocRecoverChoice::New);
    stands.recv_timeout(DEADLINE).unwrap();
    let again = recover(&client, DocRecoverChoice::Again);
    let change = send(&client, &set_format());
    client.call::<TaskListMethod>(&Empty {}).unwrap();
    let other = recover(&second, DocRecoverChoice::New);
    second.call::<TaskListMethod>(&Empty {}).unwrap();
    assert!(!told(&client) && !told(&second));
    drop(open);
    for window in [&mut client, &mut second] {
        assert_eq!(refetched(window), 0);
    }
    for id in [&new, &again] {
        let begun = client.result::<DocRecoverMethod>(id, 5).unwrap();
        assert_eq!(begun.revision, 0);
    }
    let applied = client.result::<DocApplyMethod>(&change, 5).unwrap();
    assert_eq!(applied.revision, 1);
    let refused = second.result::<DocRecoverMethod>(&other, 5).unwrap_err();
    assert_eq!(refused.code, INVALID_PARAMS);
    for window in [&mut client, &mut second] {
        let detail = "The user began a new document.";
        let aside = core.root.aside(DocSetAsideReason::New, true, detail);
        let seen = snapshot(window);
        assert_eq!((seen.revision, seen.set_aside), (1, aside));
    }
    assert_eq!(fs::read(core.root.kept()).unwrap(), damaged);
    let chosen = ["again", "new", "new"].map(|choice| json!({"choice":choice}));
    assert_eq!(core.root.logged("core.recover"), chosen);
    assert_eq!(core.root.logged("core.noDocument").len(), 1);
    assert_eq!(core.root.logged("core.docNotBegun").len(), 1);
    assert_eq!(core.end(), made_by(&[set_format()]));
}

#[test]
fn what_the_user_has_to_know_of_the_file_is_in_the_snapshot_and_news_of_it_is_told() {
    // The damaged file cannot be set aside yet.
    let root = Root::new();
    let (_, mut editor) = with_damage(&root);
    let reader = root.reader();
    let core = Running::start(root, |_| {});
    let mut client = core.client();
    let detail = "Line 3 of the journal: the checksum is wrong.";
    let aside = |kept| core.root.aside(DocSetAsideReason::Damaged, kept, detail);
    let seen = snapshot(&mut client);
    assert_eq!((seen.revision, seen.set_aside), (2, aside(false)));
    client.saved.clear();
    let id = send(&client, &gain(-3.0));
    assert_eq!(refusal(&mut client, &id).0, "JOURNAL_WRITE_FAILED");
    assert_eq!(snapshot(&mut client).set_aside, aside(false));
    assert!(!told(&client), "{:?}", client.saved);
    // The file goes to its new name, and only then the change fails.
    drop(reader);
    core.script(|script| script.append_fails_after = Some(0));
    let id = send(&client, &gain(-3.5));
    assert_eq!(refusal(&mut client, &id), not_recorded(&core.root));
    assert_eq!(refetched(&mut client), 2);
    assert_eq!(snapshot(&mut client).set_aside, aside(true));
    assert_eq!(apply(&mut client, &gain(-4.0)), 3);
    assert_eq!(apply(&mut client, &gain(-5.0)), 4);
    snapshot(&mut client);
    assert!(!told(&client), "{:?}", client.saved);
    editor.group(&[gain(-4.0), gain(-5.0)]);
    assert_eq!(core.end(), editor.0);

    // Core has more than the file.
    let ours = [set_format(), add_track(), gain(-2.0)];
    let (core, mut client) = Running::with(&ours[..2]);
    in_doubt(&core, &mut client, |path| {
        let mut bytes = fs::read(path).unwrap();
        bytes.truncate(header_end(&bytes));
        fs::write(path, bytes).unwrap();
    });
    assert_eq!(apply(&mut client, &ours[2]), 3);
    assert_eq!(refetched(&mut client), 3);
    let detail = "The journal ends at revision 0, not at 2. Core still had the whole document.";
    let aside = core.root.aside(DocSetAsideReason::Altered, true, detail);
    assert_eq!(snapshot(&mut client).set_aside, aside);
    assert_eq!(core.end(), made_by(&ours));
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
    // The time is over at once, and core still says that it is done.
    send_shutdown(&core.guardian.connection, 1);
    core.ended();
    until_the_link_ends(&mut client);
    assert!(!told(&client), "{:?}", client.saved);
    // It would have been wrong to say that the change was not made.
    drop(open);
    assert_eq!(core.root.document().revision(), 3);
}

#[test]
fn a_change_that_was_refused_does_not_come_back_with_the_next_core_after_a_shutdown() {
    let ours = [set_format(), add_track()];
    let (mut core, mut client) = Running::with(&ours);
    in_doubt(&core, &mut client, |_| {});
    let refused_too = core.root.read();
    send_shutdown(&core.guardian.connection, 30_000);
    core.ended();
    assert!(core.root.read().len() < refused_too.len());
    assert!(core.root.logged("core.journalNotDone").is_empty());
    assert_eq!(core.root.document(), made_by(&ours));

    // It cannot be cut off now either. Core ends all the same, and the log says it.
    let (mut core, mut client) = Running::with(&ours);
    in_doubt(&core, &mut client, |_| {});
    core.script(|script| script.meanwhile = None);
    send_shutdown(&core.guardian.connection, 30_000);
    core.ended();
    let logged = core.root.logged("core.journalNotDone");
    let error = json!({"code":"JOURNAL_WRITE_FAILED","params":{"path":core.root.journal(),"os_error":1224},
        "englishDetail":"The journal could not be put in order."});
    assert_eq!(logged, [json!({"error":error})]);
    assert_eq!(core.root.document().revision(), 3);

    // The same when the time is over first.
    let (mut core, mut client) = Running::with(&ours);
    let (gate, _stands, open) = Gate::new();
    in_doubt(&core, &mut client, move |_| gate.pass());
    send_shutdown(&core.guardian.connection, 1);
    core.ended();
    assert_eq!(core.root.logged("core.journalNotDone"), [json!({})]);
    drop(open);
}

/// Takes everything that core has still said to the client.
fn until_the_link_ends(client: &mut Client) {
    loop {
        match client.events.recv_timeout(DEADLINE).unwrap() {
            ConnectionEvent::Event(Event::Message(message)) => client.saved.push_back(message),
            ConnectionEvent::Ended(_) => break,
            _ => {}
        }
    }
}

#[test]
fn a_shutdown_waits_for_a_new_document_and_never_says_that_it_was_not_begun() {
    // Core ended at the record behind the base.
    let mut editor = Editor::default();
    editor.group(&[set_format()]);
    let base = editor.0.clone();
    let mut journal = journal_of(OTHER_DOCUMENT, &base);
    let record = editor.group(&[add_track()]);
    journal.extend(record.line(Some(editor.0.revision())));
    let new = (DocRecoverChoice::New, Document::default());
    let before = (DocRecoverChoice::Before, base);
    let cases = [
        (&new, true),
        (&new, false),
        (&before, true),
        (&before, false),
    ];
    for ((choice, wanted), in_time) in cases {
        let (mut core, open) = opening(&journal);
        core.root.set_mark(core.run.as_str(), 2, 1);
        let mut client = core.client();
        drop(open);
        assert_eq!(refetched(&mut client), 0);
        let mut gate = None;
        core.script(|script| gate = Some(opening_waits(script)));
        let (stands, open) = gate.unwrap();
        let new = recover(&client, choice.clone());
        stands.recv_timeout(DEADLINE).unwrap();
        let again = recover(&client, DocRecoverChoice::Again);
        let others = [
            recover(&client, DocRecoverChoice::New),
            client.send::<DocGetSnapshotMethod>(&Empty {}),
        ];
        client.call::<TaskListMethod>(&Empty {}).unwrap();
        let deadline = if in_time { 30_000 } else { 1 };
        send_shutdown(&core.guardian.connection, deadline);
        for id in &others {
            assert_eq!(refusal(&mut client, id), ending());
        }
        if in_time {
            core.heartbeats(1);
            assert!(!told(&client), "{:?}", client.saved);
            drop(open);
            for id in [&new, &again] {
                let begun = client.result::<DocRecoverMethod>(id, 5).unwrap();
                assert_eq!(begun.revision, wanted.revision());
            }
            core.ended();
        } else {
            core.ended();
            until_the_link_ends(&mut client);
            assert!(!told(&client), "{:?}", client.saved);
            drop(open);
            // The journal thread takes the lock again before it does this.
            until(|| core.root.kept().exists());
        }
        assert_eq!(core.root.document(), *wanted);
        assert_eq!(fs::read(core.root.kept()).unwrap(), journal);
    }
}

#[test]
fn the_mark_of_an_opening_goes_when_core_has_had_the_document_for_a_while() {
    let theirs = made_by(&[set_format(), add_track()]);
    let (core, open) = opening(&journal_of(OTHER_DOCUMENT, &theirs));
    core.root.set_mark(core.run.as_str(), 1, 0);
    let mut client = core.client();
    drop(open);
    assert_eq!(snapshot(&mut client).revision, theirs.revision());
    until(|| !core.root.mark().exists());
    assert_eq!(core.end(), theirs);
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
