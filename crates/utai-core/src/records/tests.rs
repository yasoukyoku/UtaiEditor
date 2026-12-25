// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::{
    exports::tests::{on_a_drive, run_to},
    journal::tests::thread::Root,
};
use std::{
    fs::{File, OpenOptions},
    os::windows::{
        fs::{OpenOptionsExt, symlink_file},
        io::AsRawHandle,
    },
};
use windows_sys::Win32::{
    Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT,
    System::{IO::DeviceIoControl, Ioctl::FSCTL_SET_REPARSE_POINT},
};

const FIRST: &str = "11111111-0000-4000-8000-000000000001";
const SECOND: &str = "22222222-0000-4000-8000-000000000002";
/// The privilege that a link needs on most machines is missing.
const NO_PRIVILEGE: i32 = 1314;
/// Much longer than any step takes, and much shorter than the limit of a test run.
const DEADLINE: Duration = Duration::from_secs(20);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

fn files(root: &Root) -> Files {
    let run = "0123456789abcdef0123456789abcdef";
    let log_dir = root.0.join("logs");
    let log = Logger::new(&log_dir, "core", "core", run).unwrap();
    Files::new(root.0.clone(), log_dir, run, Arc::new(log))
}
/// An export to a file with this name in the folder of the test.
fn run(root: &Root, name: &str, task: &str) -> ExportRun {
    run_to(root.0.join(name).to_str().unwrap(), task)
}
/// Somebody has this file open and lets the others only read it.
fn reader(path: &Path) -> File {
    const SHARE_READ: u32 = 0x1;
    let mut options = OpenOptions::new();
    options.read(true).share_mode(SHARE_READ);
    options.open(path).unwrap()
}

#[test]
fn a_record_comes_back_as_it_was_written_until_it_is_removed() {
    let root = Root::new();
    let files = files(&root);
    assert_eq!(files.read(), []);
    let first = run(&root, "a.wav", FIRST);
    for (stage, text) in [
        (Stage::Open, json!("open")),
        (Stage::Cancelled(By::Page), json!({"cancelled":"page"})),
        (Stage::Cancelled(By::Core), json!({"cancelled":"core"})),
        (Stage::Cancelled(By::Quit), json!({"cancelled":"quit"})),
        (Stage::Ended, json!("ended")),
    ] {
        let record = Record::new(first.clone(), stage);
        files.write(&record, false).unwrap();
        let written: Value =
            serde_json::from_slice(&fs::read(root.0.join(name(FIRST))).unwrap()).unwrap();
        assert_eq!(written, json!({"utaiExport":1,"run":first,"stage":text}));
        assert_eq!(files.read(), [record]);
    }
    let second = Record::new(run(&root, "b.wav", SECOND), Stage::Open);
    files.write(&second, false).unwrap();
    assert!(files.remove(FIRST, false));
    // What a core has left that ended while it wrote, and a file that no core has made.
    let folder = root.0.join(FOLDER);
    let torn = folder.join(format!("{FIRST}.json.utai-partial"));
    let other = folder.join("song.json.utai-partial");
    fs::write(&torn, "{").unwrap();
    fs::write(&other, "{").unwrap();
    assert_eq!(files.read(), [second]);
    assert!(!torn.exists() && other.exists());
    fs::remove_file(other).unwrap();
    for _ in 0..2 {
        assert!(files.remove(SECOND, false));
    }
    assert_eq!(files.read(), []);
    assert_eq!(fs::read_dir(folder).unwrap().count(), 0);
    assert_eq!(root.logged("core.exportFile"), [Value::Null; 0]);

    // The name of a record is an id. Audio can tell of an export with any other one.
    let song = root.0.join("song-0000.json");
    fs::write(&song, "of the user").unwrap();
    let theirs = run(&root, "a.wav", r"..\..\song-0000");
    let theirs = Record::new(theirs, Stage::Ended);
    files.write(&theirs, false).unwrap();
    assert!(files.remove(&theirs.run.task_id, false));
    assert_eq!(fs::read(song).unwrap(), b"of the user");

    // Without a place for it there is no record, and the user hears why.
    let root = Root::new();
    let files = self::files(&root);
    fs::create_dir(root.0.join("recovery")).unwrap();
    fs::write(root.0.join(FOLDER), "").unwrap();
    let error = files.write(&Record::new(run(&root, "a.wav", FIRST), Stage::Open), false);
    let error = error.unwrap_err();
    assert_eq!(error.code, "STORAGE_CANNOT_WRITE");
    let path = root.0.join(name(FIRST));
    assert_eq!(json!(error.params["path"]), json!(path));
}

#[test]
fn a_record_is_not_written_through_a_second_name_of_another_file() {
    let root = Root::new();
    let files = files(&root);
    let record = Record::new(run(&root, "a.wav", FIRST), Stage::Open);
    let song = root.0.join("song.wav");
    fs::write(&song, "of the user").unwrap();
    fs::create_dir_all(root.0.join(FOLDER)).unwrap();
    let half = root.0.join(half_written(FIRST));
    fs::hard_link(&song, &half).unwrap();
    let error = files.write(&record, false).unwrap_err();
    assert_eq!(json!(error.params), json!({"path":half,"os_error":0}));
    assert_eq!(fs::read(&song).unwrap(), b"of the user");
    assert!(half.exists() && !root.0.join(name(FIRST)).exists());
    // With one name it is only what a core has left.
    fs::remove_file(song).unwrap();
    files.write(&record, false).unwrap();
    assert!(!half.exists());
    assert_eq!(files.read(), [record]);
}

/// A virus scanner has a file for a moment. A program that keeps it does not fill the log.
#[test]
fn a_file_that_is_held_is_tried_for_a_while_and_after_that_without_a_word() {
    let root = Root::new();
    let files = files(&root);
    let run = run(&root, "a.wav", FIRST);
    let (open, ended) = (
        Record::new(run.clone(), Stage::Open),
        Record::new(run.clone(), Stage::Ended),
    );
    files.write(&open, false).unwrap();
    fs::write(&run.temp_path, "a part").unwrap();
    let holders = [
        reader(&root.0.join(name(FIRST))),
        reader(Path::new(&run.temp_path)),
    ];
    // How often a file was tried, and how many lines say that something failed.
    let logged = || {
        let tries = root.logged("storage.held").into_iter();
        let tries: Vec<_> = tries.map(|line| line["tries"].as_u64().unwrap()).collect();
        assert!(tries.iter().all(|tries| *tries > 1));
        (tries.len(), root.logged("core.exportFile").len())
    };
    assert!(files.write(&ended, false).is_err());
    assert_eq!(logged(), (1, 1));
    assert!(!files.remove(FIRST, false));
    assert_eq!(logged(), (2, 2));
    assert_eq!(files.look(&run), Remains::Unknown);
    assert_eq!(logged(), (3, 3));
    assert!(files.write(&ended, true).is_err());
    assert!(!files.remove(FIRST, true));
    assert_eq!(logged(), (3, 3));
    drop(holders);
    assert_eq!(files.read(), [open]);
    files.write(&ended, true).unwrap();
    assert_eq!(files.read(), [ended]);
    assert!(files.remove(FIRST, true));
    assert_eq!(files.look(&run), Remains::Removed);
    assert_eq!(logged(), (3, 3));
}

#[test]
fn what_the_disk_refuses_is_tried_again_and_holds_up_no_other_export() {
    let root = Root::new();
    let (send, inputs) = mpsc::sync_channel(8);
    let mut records = Records::start(files(&root), send).unwrap();
    // What the thread has done next: the record of an export that begins, or so many other jobs.
    let done = |records: &mut Records| {
        let until = Instant::now() + DEADLINE;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let Input::Record(answer) = inputs.recv_timeout(left).unwrap() else {
                panic!("no answer of the thread");
            };
            records.answered(&answer);
            match *answer {
                // One more try in vain.
                Answer::Settled(0) => {}
                Answer::Settled(jobs) => break jobs.to_string(),
                Answer::Begun(task, written) => break written.map(|()| task).unwrap(),
                Answer::Read(_) => panic!("nothing was to be read"),
            }
        }
    };
    let first = run(&root, "a.wav", FIRST);
    records.begin(first.clone());
    assert_eq!(done(&mut records), FIRST);
    assert!(records.is_idle());
    let path = root.0.join(name(FIRST));
    let holder = reader(&path);
    // When the record can go, nobody waits for its mark any more.
    records.mark(first, Stage::Ended);
    records.remove(FIRST);
    assert_eq!(done(&mut records), "1");
    records.begin(run(&root, "b.wav", SECOND));
    assert_eq!(done(&mut records), SECOND);
    assert!(!records.is_idle() && path.exists());
    drop(holder);
    assert_eq!(done(&mut records), "1");
    assert!(records.is_idle() && !path.exists());
    assert!(root.0.join(name(SECOND)).exists());
}

/// Writes this under the name of a record that is so old, and gives the id.
fn put(root: &Root, number: usize, age: Duration, text: impl Fn(&str) -> String) -> String {
    let task = format!("{number:08x}-0000-4000-8000-000000000001");
    let path = root.0.join(name(&task));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text(&task)).unwrap();
    let file = File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() - age).unwrap();
    task
}
fn text(root: &Root, stage: Stage) -> impl Fn(&str) -> String {
    move |task| serde_json::to_string(&Record::new(run(root, "a.wav", task), stage)).unwrap()
}

#[test]
fn a_start_takes_only_so_many_records_and_first_those_that_the_user_has_not_heard_of() {
    let root = Root::new();
    let files = files(&root);
    // The newest ones are told or no records at all.
    let age = |number: usize| Duration::from_secs(60) * number as u32;
    let numbers = 0..NAMES + 7;
    let tasks = numbers.map(|number| match number {
        0..3 => put(&root, number, age(number), text(&root, Stage::Ended)),
        3..190 => put(&root, number, age(number), |_| "{".into()),
        _ => put(&root, number, age(number), text(&root, Stage::Open)),
    });
    let tasks: Vec<_> = tasks.collect();
    let read = files.read();
    let read: Vec<_> = read.iter().map(|record| &record.run.task_id).collect();
    let open = &tasks[190..NAMES];
    let taken: Vec<_> = open.iter().take(MOST).collect();
    assert_eq!(read, taken);
    let logged = root.logged("core.exportFile");
    let (bad, rest): (Vec<_>, Vec<_>) = logged.iter().partition(|line| line["why"].is_string());
    assert_eq!(bad.len(), 187);
    let not_taken = open.len() + 3 - taken.len() + 7;
    let folder = root.0.join(FOLDER);
    assert_eq!(rest, [&json!({"path":folder,"notTaken":not_taken})]);
    assert_eq!(fs::read_dir(folder).unwrap().count(), tasks.len());
}

#[test]
fn a_record_that_only_waits_for_its_partial_file_does_not_wait_for_ever() {
    let root = Root::new();
    let files = files(&root);
    let old = put(&root, 1, KEPT + DAY, text(&root, Stage::Ended));
    let young = put(&root, 2, KEPT - DAY, text(&root, Stage::Ended));
    // Nobody has told the user of this one yet.
    let open = put(&root, 3, KEPT + DAY, text(&root, Stage::Open));
    for lines in [1, 1] {
        let read = files.read();
        let read: Vec<_> = read.iter().map(|record| &record.run.task_id).collect();
        assert_eq!(read, [&open, &young]);
        assert!(!root.0.join(name(&old)).exists());
        assert_eq!(root.logged("core.exportFile").len(), lines);
    }
}

/// Far more records than there is time for, if each of them got a second.
#[test]
fn records_that_are_held_share_the_time_of_one() {
    let root = Root::new();
    let files = files(&root);
    let held = 2 * DEADLINE.as_secs() as usize;
    let hold = |number| {
        let task = put(&root, number, DAY, text(&root, Stage::Open));
        let mut options = OpenOptions::new();
        options.read(true).share_mode(0);
        options.open(root.0.join(name(&task))).unwrap()
    };
    let holders: Vec<_> = (1..=held).map(hold).collect();
    // The oldest one is read last.
    let free = put(&root, 0, 2 * DAY, text(&root, Stage::Open));
    let (send, read) = mpsc::channel();
    let reads = thread::spawn(move || send.send(files.read()).unwrap());
    let read = read.recv_timeout(DEADLINE).unwrap();
    let read: Vec<_> = read.iter().map(|record| &record.run.task_id).collect();
    assert_eq!(read, [&free]);
    reads.join().unwrap();
    drop(holders);
}

#[test]
fn a_record_that_no_core_can_have_written_is_left_alone_with_all_that_it_names() {
    let root = Root::new();
    let files = files(&root);
    let folder = root.0.join(FOLDER);
    fs::create_dir_all(&folder).unwrap();
    fs::create_dir(root.0.join("other")).unwrap();
    let good = run(&root, "a.wav", FIRST);
    let song = root.0.join("song.wav");
    let outside = root.0.join(r"other\a.wav.11111111.utai-partial");
    let theirs = [&song, &outside];
    for file in theirs {
        fs::write(file, "of the user").unwrap();
    }
    let text = |path: &Path| path.to_string_lossy().into_owned();
    let long = on_a_drive(&(r"a\".repeat(20_000) + "a.wav"));
    let with = |change: &dyn Fn(&mut ExportRun)| {
        let mut run = good.clone();
        change(&mut run);
        json!({"utaiExport":1,"run":run,"stage":"open"}).to_string()
    };
    let hostile = [
        with(&|run| run.temp_path = text(&song)),
        with(&|run| run.temp_path = text(&outside)),
        with(&|run| run.temp_path.push('.')),
        with(&|run| run.task_id = SECOND.into()),
        // All of it fits together, but not with the name of the file.
        with(&|run| *run = self::run(&root, "a.wav", SECOND)),
        with(&|run| *run = run_to("a.wav", FIRST)),
        with(&|run| *run = run_to(r"\\.\pipe\a.wav", FIRST)),
        with(&|run| *run = run_to(&text(&root.0.join("NUL")), FIRST)),
        with(&|run| *run = run_to(&text(&root.0.join("a.wav:b")), FIRST)),
        with(&|run| *run = run_to(&long, FIRST)),
        // A newer version can mean something else by all of it.
        json!({"utaiExport":2,"run":good,"stage":"open"}).to_string(),
        json!({"utaiExport":1,"run":good,"stage":"x".repeat(100_000)}).to_string(),
        json!({"utaiExport":1}).to_string(),
        json!([]).to_string(),
        with(&|_| {}) + &" ".repeat(MAX_BYTES as usize),
    ];
    let path = root.0.join(name(FIRST));
    fs::write(&path, with(&|_| {})).unwrap();
    assert_eq!(files.read().len(), 1);
    for (n, hostile) in hostile.iter().enumerate() {
        fs::write(&path, hostile).unwrap();
        assert_eq!(files.read(), [], "{n}");
        assert_eq!(fs::read(&path).unwrap(), hostile.as_bytes(), "{n}");
        // Not even if it came this far.
        let value: Value = serde_json::from_str(hostile).unwrap();
        if let Ok(run) = serde_json::from_value::<ExportRun>(value["run"].clone())
            && run != good
            && run.task_id == FIRST
        {
            assert_eq!(files.look(&run), Remains::Unknown, "{n}");
        }
    }
    let logged = root.logged("core.exportFile");
    assert_eq!(logged.len(), hostile.len(), "{logged:?}");
    // The log does not repeat what a file says.
    assert!(json!(logged).to_string().len() < 10_000);
    for file in theirs {
        assert_eq!(fs::read(file).unwrap(), b"of the user");
    }

    // Neither is a folder of that name a record.
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert_eq!(files.read(), []);
    assert!(path.is_dir());
}

#[test]
fn only_a_partial_file_that_nobody_has_is_removed() {
    let root = Root::new();
    let files = files(&root);
    let run = run(&root, "a.wav", FIRST);
    let (output, partial) = (Path::new(&run.output_path), Path::new(&run.temp_path));
    fs::write(output, "the file before").unwrap();
    assert_eq!(files.look(&run), Remains::Absent);
    fs::write(partial, "a part").unwrap();
    assert_eq!(files.look(&run), Remains::Removed);
    assert!(!partial.exists());

    // Somebody writes it.
    let mut options = OpenOptions::new();
    let writer = options.write(true).create_new(true).open(partial).unwrap();
    assert_eq!(files.look(&run), Remains::Unknown);
    assert!(partial.exists());
    drop(writer);
    // Somebody has it for himself.
    let mut options = OpenOptions::new();
    let holder = options.read(true).share_mode(0).open(partial).unwrap();
    assert_eq!(files.look(&run), Remains::Unknown);
    drop(holder);
    assert_eq!(files.look(&run), Remains::Removed);

    // It has a second name, so it is a file of somebody.
    fs::hard_link(output, partial).unwrap();
    assert_eq!(files.look(&run), Remains::Unknown);
    assert!(partial.exists());
    fs::remove_file(partial).unwrap();
    match symlink_file(output, partial) {
        Err(error) if error.raw_os_error() == Some(NO_PRIVILEGE) => {
            eprintln!("this user may not make a link, so none was tried");
        }
        made => {
            made.unwrap();
            assert_eq!(files.look(&run), Remains::Unknown);
            assert!(partial.is_symlink());
            fs::remove_file(partial).unwrap();
        }
    }
    fs::create_dir(partial).unwrap();
    assert_eq!(files.look(&run), Remains::Unknown);
    assert!(partial.is_dir());
    assert_eq!(fs::read(output).unwrap(), b"the file before");
    fs::remove_dir(partial).unwrap();

    // Bit 29 says that the file stands for another name. A file of a cloud drive has a tag without it.
    for (tag, remains) in [
        (0x2000_7e57, Remains::Unknown),
        (0x0000_7e57, Remains::Removed),
    ] {
        fs::write(partial, "a part").unwrap();
        set_tag(partial, tag);
        assert_eq!(files.look(&run), remains, "{tag:x}");
        let is_there = fs::symlink_metadata(partial).is_ok();
        assert_eq!(is_there, remains == Remains::Unknown, "{tag:x}");
        if is_there {
            fs::remove_file(partial).unwrap();
        }
    }

    // The drive or the folder is away, and what was in it can come back.
    let away = self::run(&root, r"away\a.wav", FIRST);
    assert_eq!(files.look(&away), Remains::Unknown);
}
/// Gives a file a reparse point with this tag of a third party, which needs no privilege.
fn set_tag(path: &Path, tag: u32) {
    let mut options = OpenOptions::new();
    options
        .write(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    let file = options.open(path).unwrap();
    // REPARSE_GUID_DATA_BUFFER: the tag, the length of the data, two reserved bytes, a GUID and the data.
    let mut buffer = tag.to_le_bytes().to_vec();
    buffer.extend([4, 0, 0, 0]);
    buffer.extend([0x5a; 16]);
    buffer.extend([7; 4]);
    let mut returned = 0;
    // SAFETY: The handle is open for writing, the input is the buffer with its length, and there is neither an output
    // nor an overlapped call.
    let set = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_SET_REPARSE_POINT,
            buffer.as_ptr().cast(),
            buffer.len() as u32,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    assert_ne!(set, 0, "{}", io::Error::last_os_error());
}
