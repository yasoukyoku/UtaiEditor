// SPDX-License-Identifier: GPL-3.0-or-later
//! The journal on a real disk: cores that are ended, a second core, other programs that hold the file, and damage.
mod support;
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::PathBuf,
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use support::*;
use utai_ipc::{ConnectionEvent, Envelope, Event, SendWait};
use utai_protocol::{methods::*, types::*};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    System::Memory::{
        CreateFileMappingW, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
        PAGE_READONLY, UnmapViewOfFile,
    },
};

const TRACK: &str = "00000000-0000-4000-8000-000000000001";
const CLIP: &str = "00000000-0000-4000-8000-0000000000c1";
const SHARE_READ_AND_WRITE: u32 = 0x1 | 0x2;
const SHARE_EVERYTHING: u32 = 0x7;
const LONG: Duration = Duration::from_secs(20);

/// Another core with the data root of this one.
fn next(home: &Fixture) -> Fixture {
    let data = home.folder.0.join("data");
    Fixture::with_command(false, None, |command, _| {
        command.env("UTAI_DATA_ROOT", data);
    })
}
fn recovery(home: &Fixture) -> PathBuf {
    home.folder.0.join(r"data\recovery")
}
fn journal(home: &Fixture) -> PathBuf {
    recovery(home).join("document.utai-journal")
}
fn files(home: &Fixture) -> Vec<String> {
    let entries = fs::read_dir(recovery(home)).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<_> = names.collect();
    names.sort();
    names
}
/// Opens the journal as another program does.
fn other(home: &Fixture, share: u32) -> File {
    let mut options = OpenOptions::new();
    options.read(true).share_mode(share);
    options.open(journal(home)).unwrap()
}

fn apply(client: &mut Client, command: DocCommand) -> Result<u64, (String, Value)> {
    let request = DocApply {
        client_seq: 0,
        command,
    };
    let id = client.send::<DocApplyMethod>(&request);
    let applied = client.result::<DocApplyMethod>(&id, 10);
    // Nobody looks at the notices, and some are large.
    client.saved.clear();
    let applied = applied.map_err(|error| (error.data.code, json!(error.data.params)))?;
    Ok(applied.revision)
}
fn snapshot(client: &mut Client) -> Result<DocSnapshot, (String, Value)> {
    let snapshot = client.call::<DocGetSnapshotMethod>(&Empty {});
    snapshot.map_err(|error| (error.data.code, json!(error.data.params)))
}
fn gain(db: f64) -> DocCommand {
    command("track.set", Some(TRACK), json!({"gainDb":db}))
}
/// The document gets a format and a track, which makes it two revisions long.
fn begin(client: &mut Client) {
    let format = json!({"sampleRateHz":48000,"bpm":120});
    apply(client, command("project.setFormat", None, format)).unwrap();
    let track = json!({"name":"Audio 1","kind":"audio"});
    apply(client, command("track.add", Some(TRACK), track)).unwrap();
}
/// Two changes that make the journal longer by 900 kB and leave the document as it was. Returns the revision.
fn grow(client: &mut Client) -> u64 {
    let path = format!(r"\\server\share\{}.wav", "x".repeat(900_000));
    let clip = json!({"trackId":TRACK,"sourcePath":path,"sourceStartFrame":0,"timelineStartTick":0,
        "lengthFrames":1000});
    apply(client, command("clip.add", Some(CLIP), clip)).unwrap();
    apply(client, command("clip.remove", Some(CLIP), json!({}))).unwrap()
}
fn length(home: &Fixture) -> u64 {
    fs::metadata(journal(home)).unwrap().len()
}

/// Sends changes without waiting for the answers and ends core in the middle. Returns the last revision that it
/// confirmed.
fn end_in_a_burst(test: &Fixture) -> u64 {
    let client = test.client("shell");
    let sender = client.connection.sender();
    let sending = thread::spawn(move || {
        let request = DocApply {
            client_seq: 0,
            command: command("track.add", None, json!({"name":"T","kind":"audio"})),
        };
        loop {
            let id = sender.allocate_request_id().unwrap();
            let wait = SendWait::Until(Instant::now() + LONG);
            if sender
                .send_request::<DocApplyMethod>(id, &request, wait)
                .is_err()
            {
                break;
            }
        }
    });
    let (mut last, mut confirmed) = (0, 0);
    loop {
        match client.events.recv_timeout(LONG).expect("core answers") {
            ConnectionEvent::Event(Event::Message(Envelope::Response { result, .. })) => {
                let revision = result["revision"].as_u64().unwrap();
                assert!(revision > last);
                last = revision;
                confirmed += 1;
                if confirmed == 100 {
                    test.core.kill().unwrap();
                }
            }
            ConnectionEvent::Ended(_) => break,
            _ => {}
        }
    }
    sending.join().unwrap();
    assert!(confirmed >= 100);
    last
}

#[test]
fn a_core_that_is_ended_in_a_burst_leaves_everything_that_it_confirmed() {
    let home = Fixture::new(false, None);
    let mut confirmed = end_in_a_burst(&home);
    for _ in 0..3 {
        let core = next(&home);
        let seen = snapshot(&mut core.client("shell")).unwrap();
        assert!(seen.revision >= confirmed, "{} {confirmed}", seen.revision);
        // Each change made a track.
        assert_eq!(seen.tracks.len() as u64, seen.revision);
        confirmed = end_in_a_burst(&core);
    }
    // A record that was never finished is no damage.
    assert_eq!(files(&home), ["document.utai-journal", "lock"]);
}

/// The changes are refused with this error, and the document can still be read.
fn refuses(home: &Fixture, client: &mut Client, os_error: u32, revision: u64) {
    let refused = json!({"path":journal(home),"os_error":os_error});
    for _ in 0..2 {
        let error = apply(client, gain(-9.0)).unwrap_err();
        assert_eq!(error, ("JOURNAL_WRITE_FAILED".into(), refused.clone()));
        assert_eq!(snapshot(client).unwrap().revision, revision);
    }
}

#[test]
fn another_program_that_locks_a_part_of_the_journal_refuses_the_changes_only_so_long() {
    let home = Fixture::new(false, None);
    let mut client = home.client("shell");
    begin(&mut client);
    let reader = other(&home, SHARE_EVERYTHING);
    reader.lock().unwrap();
    refuses(&home, &mut client, 33, 2);
    drop(reader);
    assert_eq!(apply(&mut client, gain(-1.0)), Ok(3));
    home.shutdown();
    let core = next(&home);
    let seen = snapshot(&mut core.client("shell")).unwrap();
    assert_eq!(seen.revision, 3);
    core.shutdown();
}

#[test]
fn a_read_only_journal_refuses_the_changes_until_it_can_be_written() {
    let home = Fixture::new(false, None);
    begin(&mut home.client("shell"));
    home.shutdown();
    let read_only = |on| {
        let mut rights = fs::metadata(journal(&home)).unwrap().permissions();
        rights.set_readonly(on);
        fs::set_permissions(journal(&home), rights).unwrap();
    };
    read_only(true);
    let core = next(&home);
    let mut client = core.client("shell");
    assert_eq!(snapshot(&mut client).unwrap().revision, 2);
    refuses(&home, &mut client, 5, 2);
    read_only(false);
    assert_eq!(apply(&mut client, gain(-1.0)), Ok(3));
    core.shutdown();
}

/// The journal in the memory of another program, which keeps Windows from making the file shorter.
struct View(MEMORY_MAPPED_VIEW_ADDRESS);
impl View {
    fn new(file: &File) -> Self {
        let handle = file.as_raw_handle();
        // SAFETY: The file is open to read. The other arguments ask for a mapping of its whole length without a name.
        let mapping =
            unsafe { CreateFileMappingW(handle, ptr::null(), PAGE_READONLY, 0, 0, ptr::null()) };
        assert!(!mapping.is_null());
        // SAFETY: The mapping is live and may be read. The view keeps it, so its handle can go.
        let view = unsafe { MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0) };
        // SAFETY: The handle is ours and is closed once.
        unsafe { CloseHandle(mapping) };
        assert!(!view.Value.is_null());
        Self(view)
    }
}
impl Drop for View {
    fn drop(&mut self) {
        // SAFETY: The view is ours, and nothing reads through it.
        unsafe { UnmapViewOfFile(self.0) };
    }
}

#[test]
fn a_torn_end_that_cannot_be_cut_off_yet_refuses_the_changes_until_it_can() {
    let home = Fixture::new(false, None);
    begin(&mut home.client("shell"));
    home.shutdown();
    let good = fs::read(journal(&home)).unwrap();
    let torn = [&good[..], br#"0123abcd {"revision":3,"comm"#].concat();
    fs::write(journal(&home), &torn).unwrap();
    let view = View::new(&other(&home, SHARE_EVERYTHING));
    let core = next(&home);
    let mut client = core.client("shell");
    assert_eq!(snapshot(&mut client).unwrap().revision, 2);
    refuses(&home, &mut client, 1224, 2);
    assert_eq!(fs::read(journal(&home)).unwrap(), torn);
    drop(view);
    assert_eq!(apply(&mut client, gain(-1.0)), Ok(3));
    core.shutdown();
    let recorded = fs::read(journal(&home)).unwrap();
    assert!(recorded.starts_with(&good) && recorded.ends_with(b"\n"));
    assert_eq!(files(&home), ["document.utai-journal", "lock"]);
}

#[test]
fn a_second_core_gets_no_document_while_the_first_one_starts_its_journal_anew() {
    let home = Fixture::new(false, None);
    let mut client = home.client("shell");
    begin(&mut client);
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    let path = journal(&home);
    // The journal of the first core is closed for a moment each time that it is started anew.
    let growing = thread::spawn(move || {
        let (mut length, mut starts, mut revision) = (0, 0, 0);
        while starts < 2 || !stopped.load(Ordering::Acquire) {
            revision = grow(&mut client);
            let now = fs::metadata(&path).unwrap().len();
            starts += u32::from(now < length);
            length = now;
        }
        revision
    });
    let second = next(&home);
    let mut other = second.client("shell");
    let lock = recovery(&home).join("lock");
    let held = (
        "STORAGE_CANNOT_READ".to_owned(),
        json!({"path":lock,"os_error":32}),
    );
    assert_eq!(snapshot(&mut other).unwrap_err(), held);
    assert_eq!(apply(&mut other, gain(-9.0)).unwrap_err(), held);
    stop.store(true, Ordering::Release);
    let revision = growing.join().unwrap();
    second.shutdown();
    home.shutdown();
    let third = next(&home);
    let seen = snapshot(&mut third.client("shell")).unwrap();
    assert_eq!((seen.revision, seen.tracks.len()), (revision, 1));
    third.shutdown();
    assert_eq!(files(&home), ["document.utai-journal", "lock"]);
}

#[test]
fn damage_at_the_beginning_gives_no_document_and_damage_behind_it_costs_what_stands_there() {
    let home = Fixture::new(false, None);
    let mut client = home.client("shell");
    begin(&mut client);
    while {
        let before = length(&home);
        grow(&mut client);
        length(&home) > before
    } {}
    let revision = apply(&mut client, gain(-1.0)).unwrap();
    apply(&mut client, gain(-2.0)).unwrap();
    home.shutdown();
    let good = fs::read(journal(&home)).unwrap();
    let header = good.iter().position(|byte| *byte == b'\n').unwrap() + 1;
    let fields: Value = serde_json::from_slice(&good[9..header]).unwrap();
    assert_eq!(fields["base"], 1);
    // In the header, in the one record of the base, and in the last record.
    for (place, restored) in [
        (header / 2, None),
        (header + 20, None),
        (good.len() - 5, Some(revision)),
    ] {
        let mut damaged = good.clone();
        damaged[place] ^= 1;
        fs::write(journal(&home), &damaged).unwrap();
        let core = next(&home);
        let mut client = core.client("shell");
        if let Some(revision) = restored {
            assert_eq!(snapshot(&mut client).unwrap().revision, revision);
            assert_eq!(apply(&mut client, gain(-3.0)), Ok(revision + 1));
            core.shutdown();
            let kept = recovery(&home).join("document.utai-journal.kept-1");
            assert_eq!(fs::read(kept).unwrap(), damaged);
            continue;
        }
        let corrupt = ("STORAGE_CORRUPT".to_owned(), json!({"path":journal(&home)}));
        assert_eq!(snapshot(&mut client).unwrap_err(), corrupt);
        assert_eq!(apply(&mut client, gain(-3.0)).unwrap_err(), corrupt);
        // The rest of core is there.
        let all = SettingsGet { key: None };
        client.call::<SettingsGetMethod>(&all).unwrap();
        core.shutdown();
        assert_eq!(fs::read(journal(&home)).unwrap(), damaged);
        assert_eq!(files(&home), ["document.utai-journal", "lock"]);
    }
}

#[test]
fn a_reader_that_keeps_the_journal_from_being_started_anew_costs_no_change() {
    let home = Fixture::new(false, None);
    let mut client = home.client("shell");
    begin(&mut client);
    let reader = other(&home, SHARE_READ_AND_WRITE);
    let mut revision = 2;
    for _ in 0..7 {
        let before = length(&home);
        revision += 2;
        assert_eq!(grow(&mut client), revision);
        assert!(length(&home) > before);
    }
    assert!(length(&home) > 5 << 20);
    drop(reader);
    home.shutdown();
    let core = next(&home);
    let seen = snapshot(&mut core.client("shell")).unwrap();
    assert_eq!((seen.revision, seen.tracks.len()), (revision, 1));
    core.shutdown();
}
