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
    let names = ["document.utai-journal", "lock", "replay.mark"];
    assert_eq!(files(&home), names);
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
fn a_second_core_gets_no_document_while_the_first_one_starts_its_journal_anew_and_then_has_it() {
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
    other.saved.clear();
    home.shutdown();
    // It opens the journal by itself, and only that is news.
    let changed = other.notice::<DocChangedMethod>(15);
    assert_eq!((changed.revision, changed.refetch), (revision, Some(true)));
    let seen = snapshot(&mut other).unwrap();
    assert_eq!((seen.revision, seen.tracks.len()), (revision, 1));
    assert_eq!(apply(&mut other, gain(-1.0)), Ok(revision + 1));
    second.shutdown();
    assert_eq!(files(&home), ["document.utai-journal", "lock"]);
}

/// The bytes of a journal whose base is one record, with two records behind it, and the revision before the last one.
fn with_base(home: &Fixture) -> (Vec<u8>, u64) {
    let mut client = home.client("shell");
    begin(&mut client);
    while {
        let before = length(home);
        grow(&mut client);
        length(home) > before
    } {}
    let revision = apply(&mut client, gain(-1.0)).unwrap();
    apply(&mut client, gain(-2.0)).unwrap();
    home.shutdown();
    let bytes = fs::read(journal(home)).unwrap();
    let header: Value = serde_json::from_slice(&bytes[9..header_end(&bytes)]).unwrap();
    assert_eq!(header["base"], 1);
    (bytes, revision)
}
fn header_end(journal: &[u8]) -> usize {
    journal.iter().position(|byte| *byte == b'\n').unwrap() + 1
}
fn flipped(journal: &[u8], place: usize) -> Vec<u8> {
    let mut damaged = journal.to_vec();
    damaged[place] ^= 1;
    damaged
}
fn recover(client: &mut Client, choice: DocRecoverChoice) -> Result<u64, (String, Value)> {
    let done = client.call::<DocRecoverMethod>(&DocRecover { choice });
    let done = done.map_err(|error| (error.data.code, json!(error.data.params)))?;
    Ok(done.revision)
}

#[test]
fn a_journal_without_a_document_is_not_touched_until_the_user_begins_a_new_one() {
    let mut home = Fixture::new(false, None);
    let (good, _) = with_base(&home);
    let header = header_end(&good);
    let newer = String::from_utf8(good[9..header - 1].to_vec()).unwrap();
    let newer = newer.replace(r#""utaiJournal":1"#, r#""utaiJournal":2"#);
    let newer = format!("{:08x} {newer}\n", crc32fast::hash(newer.as_bytes()));
    let path = journal(&home);
    let corrupt = ("STORAGE_CORRUPT".to_owned(), json!({"path":path}));
    let params = json!({"path":path,"format":2});
    let later = ("STORAGE_FORMAT_NEWER".to_owned(), params);
    for (n, (bytes, why)) in [
        (flipped(&good, header / 2), &corrupt),
        (flipped(&good, header + 20), &corrupt),
        // It ends in the base.
        (good[..header + 20].to_vec(), &corrupt),
        ([newer.as_bytes(), &good[header..]].concat(), &later),
    ]
    .into_iter()
    .enumerate()
    {
        fs::write(&path, &bytes).unwrap();
        home.restart();
        let mut client = home.client("shell");
        assert_eq!(snapshot(&mut client).as_ref(), Err(why));
        assert_eq!(apply(&mut client, gain(-3.0)).as_ref(), Err(why));
        let again = recover(&mut client, DocRecoverChoice::Again);
        assert_eq!(again.as_ref(), Err(why));
        // The rest of core is there.
        let all = SettingsGet { key: None };
        client.call::<SettingsGetMethod>(&all).unwrap();
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(files(&home).len(), n + 2);

        assert_eq!(recover(&mut client, DocRecoverChoice::New), Ok(0));
        let kept = format!("{}.kept-{}", path.display(), n + 1);
        assert_eq!(fs::read(&kept).unwrap(), bytes);
        let told = snapshot(&mut client).unwrap().set_aside;
        let told = told.expect("the user is told");
        assert_eq!(told.reason, DocSetAsideReason::New);
        assert_eq!(told.kept_as, Some(kept));
        begin(&mut client);
        home.restart();
        let seen = snapshot(&mut home.client("shell")).unwrap();
        assert_eq!((seen.revision, seen.set_aside), (2, Some(told)));
        home.shutdown();
    }
}

#[test]
fn damage_behind_the_base_costs_what_stands_there_and_every_core_of_the_run_tells_it() {
    let mut home = Fixture::new(false, None);
    let (good, revision) = with_base(&home);
    let damaged = flipped(&good, good.len() - 5);
    fs::write(journal(&home), &damaged).unwrap();
    home.restart();
    let seen = snapshot(&mut home.client("shell")).unwrap();
    assert_eq!(seen.revision, revision);
    let told = seen.set_aside.expect("the user is told");
    let kept = format!("{}.kept-1", journal(&home).display());
    assert_eq!(told.reason, DocSetAsideReason::Damaged);
    assert_eq!(told.path, journal(&home).to_string_lossy());
    assert_eq!(told.kept_as.as_ref(), Some(&kept));
    assert_eq!(fs::read(&kept).unwrap(), damaged);

    home.restart();
    let mut client = home.client("shell");
    let seen = snapshot(&mut client).unwrap();
    assert_eq!((seen.revision, seen.set_aside), (revision, Some(told)));
    assert_eq!(apply(&mut client, gain(-3.0)), Ok(revision + 1));
    home.shutdown();
    // The next run has nothing to do with it.
    let core = next(&home);
    let seen = snapshot(&mut core.client("shell")).unwrap();
    assert_eq!((seen.revision, seen.set_aside), (revision + 1, None));
    core.shutdown();
    assert_eq!(fs::read(&kept).unwrap(), damaged);
}

fn not_replayed(home: &Fixture, starts: u32, before: bool) -> (String, Value) {
    let params = json!({"path":journal(home),"starts":starts,"before":before});
    ("JOURNAL_NOT_REPLAYED".into(), params)
}
/// Ends core as it is, starts it again in the same run and asks for the document.
fn again(home: &mut Fixture) -> Result<DocSnapshot, (String, Value)> {
    home.restart();
    snapshot(&mut home.client("shell"))
}

#[test]
fn a_journal_that_ends_core_twice_in_the_replay_stays_as_it_is_until_the_user_chooses() {
    let mut home = Fixture::new(false, None);
    let bytes = long_journal(&home);
    let path = journal(&home);
    let (lock, place) = lock_from(&path, 2 * BLOCK);
    let mut starts = 0;
    while starts < 2 {
        let last = mark_time(&recovery(&home));
        home.restart();
        starts = stands_at(&recovery(&home), &home.run, place, last);
        home.core.kill().unwrap();
    }
    drop(lock);
    let refused = not_replayed(&home, 2, true);
    for _ in 0..2 {
        assert_eq!(again(&mut home).unwrap_err(), refused);
        let error = apply(&mut home.client("shell"), gain(-3.0));
        assert_eq!(error.unwrap_err(), refused);
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }

    // The user goes on without the record at which core ended.
    let mut client = home.client("shell");
    let before = recover(&mut client, DocRecoverChoice::Before);
    assert_eq!(before, Ok(place - 1));
    let kept = format!("{}.kept-1", path.display());
    assert_eq!(fs::read(&kept).unwrap(), bytes);
    let told = snapshot(&mut client).unwrap().set_aside;
    let told = told.expect("the user is told");
    assert_eq!(told.reason, DocSetAsideReason::Before);
    assert_eq!(told.kept_as.as_ref(), Some(&kept));
    assert_eq!(apply(&mut client, gain(-3.0)), Ok(place));
    let seen = again(&mut home).unwrap();
    assert_eq!((seen.revision, seen.set_aside), (place, Some(told)));
    home.shutdown();
    assert_eq!(fs::read(&kept).unwrap(), bytes);
    let names = [
        "document.utai-journal",
        "document.utai-journal.kept-1",
        "lock",
    ];
    assert_eq!(files(&home), names);
}

#[test]
fn an_end_of_core_right_after_the_replay_counts_too() {
    let mut home = Fixture::new(false, None);
    begin(&mut home.client("shell"));
    home.shutdown();
    let bytes = fs::read(journal(&home)).unwrap();
    for _ in 0..2 {
        assert_eq!(again(&mut home).unwrap().revision, 2);
    }
    // If the user asks for it, core tries it once more. If that ends core too, the next one asks at once.
    for starts in 2..=3 {
        let refused = not_replayed(&home, starts, true);
        assert_eq!(again(&mut home).unwrap_err(), refused);
        let mut client = home.client("shell");
        assert_eq!(recover(&mut client, DocRecoverChoice::Again), Ok(2));
    }
    let refused = not_replayed(&home, 4, true);
    assert_eq!(again(&mut home).unwrap_err(), refused);
    assert_eq!(fs::read(journal(&home)).unwrap(), bytes);

    // One record after the other can be left out, until there is none.
    let mut client = home.client("shell");
    for left in [1, 0] {
        assert_eq!(recover(&mut client, DocRecoverChoice::Before), Ok(left));
        home.core.kill().unwrap();
        let mark = format!("{} 2 {}\n", home.run, "9".repeat(16));
        fs::write(recovery(&home).join("replay.mark"), mark).unwrap();
        let refused = not_replayed(&home, 2, true);
        assert_eq!(again(&mut home).unwrap_err(), refused);
        client = home.client("shell");
    }
    let nothing = not_replayed(&home, 2, false);
    let before = recover(&mut client, DocRecoverChoice::Before);
    assert_eq!(before.as_ref(), Err(&nothing));
    assert_eq!(snapshot(&mut client).unwrap_err(), nothing);
    let (code, _) = recover(&mut client, DocRecoverChoice::Before).unwrap_err();
    assert_eq!(code, "IPC_FRAME_MALFORMED");
    assert_eq!(recover(&mut client, DocRecoverChoice::New), Ok(0));
    home.shutdown();
}

#[test]
fn a_replay_that_the_user_ends_in_run_after_run_never_counts_as_one_that_ends_core() {
    let home = Fixture::new(false, None);
    let bytes = long_journal(&home);
    let path = journal(&home);
    for blocks in [2, 1, 2] {
        let (_lock, place) = lock_from(&path, blocks * BLOCK);
        let other = next(&home);
        assert_eq!(stands_at(&recovery(&home), &other.run, place, None), 1);
        other.core.kill().unwrap();
    }
    let core = next(&home);
    let seen = snapshot(&mut core.client("shell")).unwrap();
    let records = bytes.iter().filter(|byte| **byte == b'\n').count() - 1;
    assert_eq!((seen.revision, seen.set_aside), (records as u64, None));
    core.shutdown();
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(files(&home), ["document.utai-journal", "lock"]);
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
