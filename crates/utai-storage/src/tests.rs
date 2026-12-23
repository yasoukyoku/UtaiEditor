// SPDX-License-Identifier: GPL-3.0-or-later
mod held;

use super::*;
use std::{
    os::windows::fs::symlink_file,
    panic::resume_unwind,
    sync::atomic::{AtomicU32, Ordering},
};

/// FILE_SHARE_READ and FILE_SHARE_WRITE: nobody can rename or delete a file that is open like this.
const NO_DELETE: u32 = 0x1 | 0x2;
/// Everything is shared, FILE_SHARE_DELETE too: the file can be renamed, deleted and replaced while it is open.
const SHARED: u32 = NO_DELETE | 0x4;

/// The folder that tools/ci/run_storage_volumes.py made for this run on a small volume of its own. Its name is that of the
/// file system.
fn volume() -> Option<PathBuf> {
    std::env::var_os("UTAI_STORAGE_VOLUME").map(PathBuf::from)
}
/// FAT32 and exFAT may refuse a rename that NTFS does, or with another error. What they do is printed for
/// docs/dev/storage.md. That the content of the target stays whole is asked of every file system.
fn on_fat() -> bool {
    volume().is_some_and(|folder| !folder.ends_with("ntfs"))
}

/// A folder of its own for each test, on the volume of this run or in the folder for temporary files.
struct Work(PathBuf);
impl Work {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let parent = volume().unwrap_or_else(std::env::temp_dir);
        loop {
            let folder = parent.join(format!(
                "storage-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&folder) {
                Ok(()) => return Work(folder),
                // A red run leaves its folders, and Windows gives process ids out again.
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("{}: {error:?}", folder.display()),
            }
        }
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}
impl Drop for Work {
    fn drop(&mut self) {
        if !thread::panicking() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

/// Gives a test a deadline of its own, so that a wait without an end fails instead of hanging.
fn bounded(test: fn()) {
    let running = thread::spawn(test);
    let deadline = Instant::now() + Duration::from_secs(30);
    while !running.is_finished() {
        assert!(Instant::now() < deadline, "the test did not end in 30 s");
        thread::sleep(Duration::from_millis(5));
    }
    if let Err(panic) = running.join() {
        resume_unwind(panic);
    }
}
fn soon() -> Instant {
    Instant::now() + Duration::from_millis(300)
}
fn patiently() -> Instant {
    Instant::now() + Duration::from_secs(10)
}
fn found(work: &Work, file: &str) -> Found {
    match read(&work.0, file, patiently()) {
        Read::Found(found) => found,
        other => panic!("{other:?}"),
    }
}
fn slot(work: &Work, file: &str) -> Slot {
    match read(&work.0, file, patiently()) {
        Read::Absent(slot) => slot,
        Read::Found(found) => found.parse(|_| Ok::<_, ()>(())).unwrap().1,
        Read::Unreadable(failure) => panic!("{failure:?}"),
    }
}
fn bad(work: &Work, file: &str) -> Bad {
    found(work, file)
        .parse(|_| Err::<(), _>("bad"))
        .unwrap_err()
        .1
}
fn failed<T: std::fmt::Debug>(result: Result<T, NotWritten>) -> Failure {
    match result {
        Err(NotWritten::Failed(failure)) => failure,
        other => panic!("{other:?}"),
    }
}
fn hold(path: &Path, share: u32) -> File {
    OpenOptions::new()
        .read(true)
        .share_mode(share)
        .open(path)
        .unwrap()
}

#[test]
fn a_slot_has_these_fields() {
    let slot = Slot {
        root: "a".into(),
        path: "a/b".into(),
        seen: None,
    };
    assert!(slot.seen.is_none());
}

#[test]
fn a_missing_file_is_absent_and_a_missing_root_is_unreadable() {
    let work = Work::new();
    for file in ["a.json", "config/a.json"] {
        assert!(matches!(read(&work.0, file, soon()), Read::Absent(_)));
    }
    let unused = (b'D'..=b'Z')
        .map(|letter| PathBuf::from(format!("{}:\\", char::from(letter))))
        .find(|drive| fs::metadata(drive).is_err_and(|e| e.raw_os_error() == Some(3)))
        .expect("a drive letter that is not in use");
    for root in [work.path("gone"), unused] {
        match read(&root, "config/a.json", soon()) {
            Read::Unreadable(failure) => assert_eq!(failure.os_error, 3),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_held_file_is_unreadable_after_the_deadline_and_keeps_its_content() {
    bounded(|| {
        let work = Work::new();
        fs::write(work.path("a.json"), "mine").unwrap();
        // The first program does not let anybody open the file; the second one does, but has locked the content.
        for (share, os_error) in [(0, 32), (SHARED, 33)] {
            let held = hold(&work.path("a.json"), share);
            held.lock().unwrap();
            let begun = Instant::now();
            let Read::Unreadable(failure) = read(&work.0, "a.json", soon()) else {
                panic!("the file is held");
            };
            assert!(begun.elapsed() >= Duration::from_millis(280));
            assert!(begun.elapsed() < Duration::from_secs(5));
            assert_eq!(failure.os_error, os_error);
            let waited = failure.waited.expect("the read had to wait");
            assert!(
                waited.tries > 1 && waited.os_error == os_error,
                "{waited:?}"
            );
            held.unlock().unwrap();
        }
        assert_eq!(fs::read(work.path("a.json")).unwrap(), b"mine");
        assert_eq!(work.names(), ["a.json"]);
    });
}

#[test]
fn a_deadline_that_has_passed_still_gives_one_try() {
    bounded(|| {
        let work = Work::new();
        fs::write(work.path("a.json"), "mine").unwrap();
        let past = Instant::now();
        assert!(matches!(read(&work.0, "a.json", past), Read::Found(_)));
        let _held = hold(&work.path("a.json"), 0);
        match read(&work.0, "a.json", past) {
            Read::Unreadable(failure) => assert!(failure.waited.is_none()),
            other => panic!("{other:?}"),
        }
    });
}

/// On a busy machine a short hold can end before the write has come to the file, so it is made longer until one is met.
#[test]
fn a_write_waits_for_a_short_hold() {
    bounded(|| {
        let work = Work::new();
        for share in [0, NO_DELETE] {
            let waited = [100, 200, 400, 800, 1600, 3200]
                .into_iter()
                .find_map(|time| {
                    fs::write(work.path("a.json"), "old").unwrap();
                    let free = slot(&work, "a.json");
                    let held = hold(&work.path("a.json"), share);
                    let writer = thread::spawn(move || free.write(b"new", patiently()));
                    thread::sleep(Duration::from_millis(time));
                    drop(held);
                    let waited = writer.join().unwrap().unwrap();
                    assert_eq!(fs::read(work.path("a.json")).unwrap(), b"new");
                    waited
                });
            let waited = waited.expect("no write had to wait");
            assert!(waited.tries > 1, "{waited:?}");
        }
        assert_eq!(work.names(), ["a.json"]);
    });
}

#[test]
fn a_target_that_stays_held_or_read_only_keeps_its_content_and_no_partial_file_stays() {
    bounded(|| {
        let work = Work::new();
        let path = work.path("a.json");
        fs::write(&path, "old").unwrap();
        for share in [0, NO_DELETE] {
            let free = slot(&work, "a.json");
            let held = hold(&path, share);
            let failure = failed(free.write(b"new", soon()));
            assert!(matches!(failure.os_error, 5 | 32), "{failure:?}");
            assert!(failure.waited.is_some() && !failure.replaced);
            drop(held);
        }
        let mut rights = fs::metadata(&path).unwrap().permissions();
        rights.set_readonly(true);
        fs::set_permissions(&path, rights).unwrap();
        let failure = failed(slot(&work, "a.json").write(b"new", soon()));
        println!("a read-only target: OS error {}", failure.os_error);
        assert!(failure.os_error == 5 || on_fat() && failure.os_error == 183);
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(work.names(), ["a.json"]);
    });
}

#[test]
fn a_target_that_others_share_for_delete_is_replaced_and_they_keep_the_old_content() {
    bounded(|| {
        let work = Work::new();
        fs::write(work.path("a.json"), "old").unwrap();
        let free = slot(&work, "a.json");
        let mut reader = File::open(work.path("a.json")).unwrap();
        let written = free.write(b"new", soon());
        println!("a target that is shared for deletion: {written:?}");
        let mut old = String::new();
        reader.read_to_string(&mut old).unwrap();
        assert_eq!(old, "old");
        let now = fs::read(work.path("a.json")).unwrap();
        match written {
            Ok(_) => assert_eq!(now, b"new"),
            Err(_) => assert!(on_fat() && now == b"old"),
        }
        assert_eq!(work.names(), ["a.json"]);
    });
}

/// The link is what is replaced: the file that it names, and another name of the same file, stay as they are.
#[test]
fn a_link_is_replaced_and_what_it_names_keeps_its_content() {
    let work = Work::new();
    fs::write(work.path("original"), "old").unwrap();
    let links = [
        (
            "hard",
            fs::hard_link(work.path("original"), work.path("hard")),
        ),
        ("symbolic", symlink_file("original", work.path("symbolic"))),
    ];
    for (name, made) in links {
        if let Err(error) = made {
            // 1314: this account may not create symbolic links. FAT32 and exFAT have no links.
            let number = error.raw_os_error();
            assert!(number == Some(1314) || on_fat(), "{name}: {error:?}");
            println!("skipped the {name} link, which cannot be made here (OS error {number:?})");
            continue;
        }
        slot(&work, name).write(b"new", soon()).unwrap();
        assert_eq!(fs::read(work.path(name)).unwrap(), b"new", "{name}");
        let about = fs::symlink_metadata(work.path(name)).unwrap();
        assert!(about.is_file(), "{name}");
        assert_eq!(fs::read(work.path("original")).unwrap(), b"old", "{name}");
    }
}

#[test]
fn a_reader_never_sees_a_part_of_a_file_or_no_file() {
    bounded(|| {
        const SIZE: usize = 100_000;
        static WRITES: AtomicU32 = AtomicU32::new(0);
        // Where a target that is open cannot be replaced, the reader keeps most writes waiting.
        let enough = |reads| reads > 10 && (WRITES.load(Ordering::Relaxed) > 3 || on_fat());
        let work = Work::new();
        let path = work.path("a.json");
        fs::write(&path, [0; SIZE]).unwrap();
        let reader = thread::spawn(move || {
            let (mut reads, begun) = (0, Instant::now());
            // The last limit is for a writer that has failed.
            while begun.elapsed() < Duration::from_millis(500)
                || !enough(reads) && begun.elapsed() < Duration::from_secs(20)
            {
                match fs::read(&path) {
                    Ok(bytes) => {
                        assert_eq!(bytes.len(), SIZE);
                        assert!(bytes.iter().all(|byte| *byte == bytes[0]));
                        reads += 1;
                    }
                    // Held for a moment, which the crate's own read waits for. Not found would be read as absent.
                    Err(error) => {
                        assert!(matches!(error.raw_os_error(), Some(5 | 32)), "{error:?}");
                    }
                }
            }
            reads
        });
        while !reader.is_finished() {
            let next = WRITES.load(Ordering::Relaxed) + 1;
            slot(&work, "a.json")
                .write(&[(next % 200) as u8; SIZE], patiently())
                .unwrap();
            WRITES.store(next, Ordering::Relaxed);
        }
        let reads = reader.join().unwrap();
        let writes = WRITES.load(Ordering::Relaxed);
        println!("{reads} reads, {writes} writes");
        assert!(enough(reads), "{reads} reads, {writes} writes");
    });
}

const SMALL_VOLUME: &str = "started by tools/ci/run_storage_volumes.py, on a small volume";

/// NTFS may give the space of a deleted file back later, so the next writes can still find the disk full.
const SPACE_COMES_BACK: Duration = Duration::from_secs(150);

/// Fills the volume with the file `filler`, in ever smaller pieces, down to less than a cluster.
fn fill(work: &Work) -> File {
    let mut filler = File::create(work.path("filler")).unwrap();
    for piece in [1 << 20, 1 << 14, 1 << 9] {
        let full = loop {
            if let Err(error) = filler.write_all(&vec![1; piece]) {
                break error;
            }
            let filled = filler.metadata().unwrap().len();
            assert!(filled < 1 << 30, "this volume is not a small one");
        };
        assert_eq!(full.raw_os_error(), Some(112), "{full:?}");
    }
    filler
}

#[test]
#[ignore = "needs a small volume of its own: tools/ci/run_storage_volumes.py"]
fn a_full_disk_refuses_an_append_and_a_cut_removes_what_was_written_of_it() {
    volume().expect(SMALL_VOLUME);
    let work = Work::new();
    let path = work.path("a.journal");
    let mut held = None;
    Held::start(&mut held, &path, b"base\n", None, patiently()).unwrap();
    let filler = fill(&work);
    let record = vec![2; 1 << 20];
    let journal = held.as_mut().unwrap();
    let failure = journal.append(&record, soon()).unwrap_err();
    let written = fs::metadata(&path).unwrap().len() - journal.end();
    println!("a full disk: {failure:?}, {written} bytes of the append are in the file");
    assert_eq!(failure.os_error, 112);
    journal.cut(journal.end()).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"base\n");
    let failure = Held::start(&mut held, &path, &record, None, soon()).unwrap_err();
    assert!(failure.os_error == 112 && !failure.replaced);
    assert_eq!(fs::read(&path).unwrap(), b"base\n");
    assert_eq!(work.names(), ["a.journal", "filler"]);
    drop(filler);
    fs::remove_file(work.path("filler")).unwrap();
    let journal = held
        .as_mut()
        .expect("the old file did not have to be closed");
    let freed = Instant::now();
    while let Err(failure) = journal.append(&record, patiently()) {
        assert!(
            failure.os_error == 112 && freed.elapsed() < SPACE_COMES_BACK,
            "{failure:?}"
        );
        journal.cut(journal.end()).unwrap();
        thread::sleep(Duration::from_millis(20));
    }
    println!("the space came back after {:?}", freed.elapsed());
    assert_eq!(fs::read(&path).unwrap(), [b"base\n", &record[..]].concat());
}

#[test]
#[ignore = "needs a small volume of its own: tools/ci/run_storage_volumes.py"]
fn a_full_disk_refuses_the_write_and_the_old_file_stays() {
    volume().expect(SMALL_VOLUME);
    let work = Work::new();
    fs::write(work.path("a.json"), "old").unwrap();
    let filler = fill(&work);
    let new = vec![2; 1 << 20];
    let failure = failed(slot(&work, "a.json").write(&new, soon()));
    println!("a full disk: {failure:?}");
    assert!(failure.os_error == 112 && !failure.replaced);
    assert_eq!(fs::read(work.path("a.json")).unwrap(), b"old");
    assert_eq!(work.names(), ["a.json", "filler"]);
    drop(filler);
    fs::remove_file(work.path("filler")).unwrap();
    let freed = Instant::now();
    let mut refused = 0;
    while let Err(error) = slot(&work, "a.json").write(&new, patiently()) {
        let failure = failed(Err::<(), _>(error));
        assert!(
            failure.os_error == 112 && freed.elapsed() < SPACE_COMES_BACK,
            "after {refused} refused writes: {failure:?}"
        );
        assert_eq!(fs::read(work.path("a.json")).unwrap(), b"old");
        refused += 1;
        thread::sleep(Duration::from_millis(20));
    }
    println!(
        "the space came back after {:?} and {refused} refused writes",
        freed.elapsed()
    );
    assert_eq!(fs::read(work.path("a.json")).unwrap(), new);
}

/// Detaches the virtual disk, as if somebody had pulled out a USB stick.
#[test]
#[ignore = "needs a small volume of its own: tools/ci/run_storage_volumes.py"]
fn a_drive_that_goes_away_is_unreadable_and_nothing_is_written() {
    volume().expect(SMALL_VOLUME);
    let work = Work::new();
    fs::write(work.path("a.json"), "old").unwrap();
    let (present, absent) = (slot(&work, "a.json"), slot(&work, "config/b.json"));
    let detach = std::env::var_os("UTAI_STORAGE_DETACH").expect(SMALL_VOLUME);
    let mut diskpart = std::process::Command::new("diskpart")
        .arg("/s")
        .arg(detach)
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        if let Some(status) = diskpart.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            diskpart.kill().unwrap();
            panic!("diskpart did not end in 60 s");
        }
        thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "{status}");
    for file in ["a.json", "config/b.json"] {
        match read(&work.0, file, soon()) {
            Read::Unreadable(failure) => println!("reading {file}: {failure:?}"),
            other => panic!("{file}: {other:?}"),
        }
    }
    for free in [present, absent] {
        let failure = failed(free.write(b"new", soon()));
        println!("writing: {failure:?}");
        assert!(!failure.replaced);
    }
}

#[test]
fn a_left_partial_file_is_overwritten_and_one_in_use_is_left_alone() {
    bounded(|| {
        let work = Work::new();
        let partial = work.path("a.json.utai-partial");
        fs::write(&partial, "torn by a crash, and longer than the new content").unwrap();
        slot(&work, "a.json").write(b"new", soon()).unwrap();
        assert_eq!(fs::read(work.path("a.json")).unwrap(), b"new");
        assert_eq!(work.names(), ["a.json"]);
        let free = slot(&work, "a.json");
        fs::write(&partial, "of a second writer").unwrap();
        let second = OpenOptions::new()
            .write(true)
            .share_mode(NO_WRITER)
            .open(&partial)
            .unwrap();
        assert_eq!(failed(free.write(b"two", soon())).os_error, 32);
        drop(second);
        assert_eq!(fs::read(work.path("a.json")).unwrap(), b"new");
        assert_eq!(fs::read(&partial).unwrap(), b"of a second writer");
    });
}

#[test]
fn nobody_else_writes_to_the_partial_file_of_a_write() {
    bounded(|| {
        let work = Work::new();
        fs::write(work.path("a.json"), "old").unwrap();
        let free = slot(&work, "a.json");
        let held = hold(&work.path("a.json"), NO_DELETE);
        let writer = thread::spawn(move || free.write(b"new", patiently()));
        let partial = work.path("a.json.utai-partial");
        while !partial.exists() {
            thread::sleep(Duration::from_millis(5));
        }
        // This second writer shares everything, so only the first one can refuse it.
        let second = OpenOptions::new()
            .write(true)
            .share_mode(SHARED)
            .open(&partial);
        drop(held);
        writer.join().unwrap().unwrap();
        assert_eq!(second.unwrap_err().raw_os_error(), Some(32));
        assert_eq!(fs::read(work.path("a.json")).unwrap(), b"new");
    });
}

/// A second writer has the partial file for most of the time, and then the target stays held.
#[test]
fn all_steps_of_a_write_share_one_deadline() {
    bounded(|| {
        let work = Work::new();
        fs::write(work.path("a.json"), "old").unwrap();
        let free = slot(&work, "a.json");
        let _target = hold(&work.path("a.json"), NO_DELETE);
        let second = File::create(work.path("a.json.utai-partial")).unwrap();
        let begun = Instant::now();
        let writer = thread::spawn(move || free.write(b"new", begun + PATIENCE));
        thread::sleep(Duration::from_millis(800));
        drop(second);
        assert!(failed(writer.join().unwrap()).waited.is_some());
        // A new second for the rename would end after 1.8 s at the earliest.
        let whole = begun.elapsed();
        assert!(whole < Duration::from_millis(1700), "{whole:?}");
    });
}

#[test]
fn a_file_whose_content_the_caller_wrote_replaces_the_target() {
    bounded(|| {
        let work = Work::new();
        let (temp, target) = (work.path("temp"), work.path("a.wav"));
        // Once without and once with a target.
        for content in ["first", "second"] {
            let mut file = File::create(&temp).unwrap();
            file.write_all(content.as_bytes()).unwrap();
            replace(&file, &temp, &target, soon()).unwrap();
            assert_eq!(fs::read(&target).unwrap(), content.as_bytes());
            assert_eq!(work.names(), ["a.wav"]);
        }
        let file = File::create(&temp).unwrap();
        let held = hold(&target, NO_DELETE);
        let failure = replace(&file, &temp, &target, soon()).unwrap_err();
        assert!(matches!(failure.os_error, 5 | 32), "{failure:?}");
        assert!(failure.path == target && !failure.replaced && failure.waited.is_some());
        drop((file, held));
        assert_eq!(fs::read(&target).unwrap(), b"second");
        assert_eq!(work.names(), ["a.wav", "temp"]);
    });
}

/// A handle without write access stands for a disk that refuses the flush.
#[test]
fn a_failed_last_flush_says_that_the_file_was_replaced() {
    let work = Work::new();
    fs::write(work.path("temp"), "new").unwrap();
    fs::write(work.path("a.wav"), "old").unwrap();
    let file = File::open(work.path("temp")).unwrap();
    let failure = replace(&file, &work.path("temp"), &work.path("a.wav"), soon()).unwrap_err();
    assert!(failure.replaced && failure.os_error == 5, "{failure:?}");
    assert_eq!(fs::read(work.path("a.wav")).unwrap(), b"new");
}

/// Saves in place as an editor may do: empties the file, writes a little later and keeps it open for a while.
fn save_in_place(path: PathBuf, share: u32, before: u64, after: u64) -> thread::JoinHandle<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .truncate(true)
        .share_mode(share)
        .open(path)
        .unwrap();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(before));
        file.write_all(b"edited by the user").unwrap();
        thread::sleep(Duration::from_millis(after));
    })
}

#[test]
fn a_read_waits_until_an_editor_has_saved() {
    bounded(|| {
        let work = Work::new();
        fs::write(work.path("a.json"), "old").unwrap();
        let editor = save_in_place(work.path("a.json"), NO_DELETE, 200, 50);
        let (text, _) = found(&work, "a.json")
            .parse(|bytes| Ok::<_, ()>(bytes.to_vec()))
            .unwrap();
        assert_eq!(text, b"edited by the user");
        editor.join().unwrap();
    });
}

#[test]
fn an_edit_during_the_wait_of_a_write_is_not_overwritten() {
    bounded(|| {
        let work = Work::new();
        // Windows does not let the rename replace the file of the first editor. The file of the second one is kept only
        // because a file that cannot be compared is not replaced.
        for share in [NO_DELETE, SHARED] {
            fs::write(work.path("a.json"), "old").unwrap();
            let free = slot(&work, "a.json");
            let editor = save_in_place(work.path("a.json"), share, 0, 200);
            let written = free.write(b"old plus one key", patiently());
            assert!(matches!(written, Err(NotWritten::Changed)), "{written:?}");
            editor.join().unwrap();
            assert_eq!(
                fs::read(work.path("a.json")).unwrap(),
                b"edited by the user"
            );
        }
        // A file that appeared after it was absent, and one that is gone, have changed as well.
        let free = slot(&work, "b.json");
        fs::write(work.path("b.json"), "new here").unwrap();
        assert!(matches!(free.write(b"x", soon()), Err(NotWritten::Changed)));
        let free = slot(&work, "b.json");
        fs::remove_file(work.path("b.json")).unwrap();
        assert!(matches!(free.write(b"x", soon()), Err(NotWritten::Changed)));
        assert_eq!(work.names(), ["a.json"]);
    });
}

#[test]
fn a_bad_file_goes_aside_with_its_bytes_unless_it_is_held_or_was_repaired() {
    bounded(|| {
        let work = Work::new();
        let path = work.path("a.json");
        for (number, text) in ["first", "second"].into_iter().enumerate() {
            fs::write(&path, text).unwrap();
            let aside = bad(&work, "a.json").set_aside(soon()).unwrap();
            assert_eq!(aside, work.path(&format!("a.json.corrupt-{}", number + 1)));
            assert_eq!(fs::read(aside).unwrap(), text.as_bytes());
            assert!(matches!(read(&work.0, "a.json", soon()), Read::Absent(_)));
        }
        fs::write(&path, "third").unwrap();
        let file = bad(&work, "a.json");
        let held = hold(&path, NO_DELETE);
        let failure = failed(file.set_aside(soon()));
        assert!(matches!(failure.os_error, 5 | 32), "{failure:?}");
        drop(held);
        let file = bad(&work, "a.json");
        fs::write(&path, "repaired").unwrap();
        assert!(matches!(file.set_aside(soon()), Err(NotWritten::Changed)));
        assert_eq!(fs::read(&path).unwrap(), b"repaired");
        assert_eq!(
            work.names(),
            ["a.json", "a.json.corrupt-1", "a.json.corrupt-2"]
        );
    });
}

#[test]
fn names_that_windows_reads_as_something_else_are_refused() {
    for refused in [
        "",
        "a.",
        "a ",
        ".",
        "..",
        "song:1.wav",
        "a/b",
        "a\\b",
        "a?b",
        "a\u{1}b",
        "CON",
        "nul.txt",
        "NUL.tar.gz",
        "aux .txt",
        "com1",
        "COM\u{b9}.wav",
        "LPT9.x",
    ] {
        assert!(check_name(refused).is_err(), "{refused:?}");
    }
    for taken in [
        "settings.json",
        "a b",
        ".utai",
        "a.con",
        "CONSOLE",
        "COM",
        "COM0",
        "COM10",
        "COM12.wav",
        "\u{97f3}.wav",
    ] {
        assert!(check_name(taken).is_ok(), "{taken:?}");
    }
}

#[test]
fn folders_are_created_below_the_root_but_never_the_root() {
    let work = Work::new();
    slot(&work, "config/deep/a.json")
        .write(b"new", soon())
        .unwrap();
    assert_eq!(fs::read(work.path("config/deep/a.json")).unwrap(), b"new");
    fs::create_dir(work.path("root")).unwrap();
    let Read::Absent(free) = read(&work.path("root"), "config/a.json", soon()) else {
        panic!("the file is absent");
    };
    fs::remove_dir(work.path("root")).unwrap();
    assert_eq!(failed(free.write(b"new", soon())).os_error, 3);
    assert_eq!(work.names(), ["config"]);
}
