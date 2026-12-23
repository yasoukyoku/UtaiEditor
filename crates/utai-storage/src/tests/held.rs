// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use std::{
    io::{Seek as _, pipe},
    os::windows::io::OwnedHandle,
    sync::{
        atomic::AtomicBool,
        mpsc::{self, RecvTimeoutError},
    },
};

const NAME: &str = "a.journal";
/// The right to delete a file, which a handle has only if it asks for it.
const DELETE: u32 = 0x0001_0000;

fn open(path: &Path) -> Held {
    Held::open(path, patiently())
        .unwrap()
        .expect("the file is there")
}
fn set_read_only(path: &Path, read_only: bool) {
    let mut rights = fs::metadata(path).unwrap().permissions();
    rights.set_readonly(read_only);
    fs::set_permissions(path, rights).unwrap();
}
/// Tries what another program could do to a file that is held here.
fn others_can_only_read(path: &Path) {
    let before = fs::read(path).unwrap();
    let other = path.with_extension("other");
    fs::write(&other, "of another program").unwrap();
    let written = OpenOptions::new().write(true).share_mode(SHARED).open(path);
    for (what, result) in [
        ("write to it", written.map(drop)),
        ("replace it", fs::rename(&other, path)),
        ("rename it", fs::rename(path, path.with_extension("moved"))),
        ("delete it", fs::remove_file(path)),
    ] {
        let error = result.expect_err(what);
        // 183 is for a read-only target.
        let number = error.raw_os_error();
        assert!(
            matches!(number, Some(5 | 32)) || on_fat() && number == Some(183),
            "{what}: {error:?}"
        );
    }
    fs::remove_file(other).unwrap();
    assert_eq!(fs::read(path).unwrap(), before);
}

/// A flush of a pipe returns only when the other end has read everything. No test that ends a process can show that a
/// flush is missing, because what was written outlives the process.
#[test]
fn an_append_returns_only_after_its_flush() {
    bounded(|| {
        let (mut other_end, pipe) = pipe().unwrap();
        let mut held = Held {
            path: "a pipe".into(),
            file: File::from(OwnedHandle::from(pipe)),
            end: 0,
            waited: None,
        };
        let (send, returned) = mpsc::channel();
        let appending = thread::spawn(move || {
            held.append(b"record\n", soon()).unwrap();
            send.send(held.end()).unwrap();
        });
        let mut bytes = [0; 7];
        // When these have come, the append has written. Only its flush can still wait, for the last byte.
        other_end.read_exact(&mut bytes[..6]).unwrap();
        assert_eq!(
            returned.recv_timeout(Duration::from_millis(300)),
            Err(RecvTimeoutError::Timeout),
            "the append did not wait for its flush"
        );
        other_end.read_exact(&mut bytes[6..]).unwrap();
        assert_eq!(returned.recv_timeout(Duration::from_secs(10)), Ok(7));
        assert_eq!(&bytes, b"record\n");
        appending.join().unwrap();
    });
}

#[test]
fn an_append_goes_behind_the_end_and_a_cut_removes_a_torn_one() {
    let work = Work::new();
    let path = work.path(NAME);
    fs::write(&path, "one\ntwo\nthr").unwrap();
    let mut held = open(&path);
    assert_eq!(held.end(), 11);
    held.cut(8).unwrap();
    // Reading moves the place of the handle. The append must not begin there.
    let mut line = [0; 4];
    held.read_exact(&mut line).unwrap();
    assert_eq!(&line, b"one\n");
    held.append(b"three\n", soon()).unwrap();
    assert_eq!(held.end(), 14);
    held.file.write_all(b"a part of an app").unwrap();
    held.cut(held.end()).unwrap();
    held.append(b"four\n", soon()).unwrap();
    held.rewind().unwrap();
    let mut content = String::new();
    held.read_to_string(&mut content).unwrap();
    assert_eq!(content, "one\ntwo\nthree\nfour\n");
    assert_eq!(fs::read_to_string(&path).unwrap(), content);
}

#[test]
fn a_part_that_another_program_has_locked_is_waited_for() {
    bounded(|| {
        let work = Work::new();
        let path = work.path(NAME);
        fs::write(&path, "one\n").unwrap();
        let mut held = open(&path);
        let other = hold(&path, SHARED);
        other.lock().unwrap();
        let failure = held.append(b"two\n", Instant::now() + PATIENCE);
        let failure = failure.unwrap_err();
        assert!(failure.os_error == 33 && !failure.replaced, "{failure:?}");
        assert!(failure.waited.expect("the append had to wait").tries > 1);
        assert!(held.waited().is_none());
        let error = held.read(&mut [0; 4]).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(33));
        let waited = held.waited().expect("the read had to wait");
        assert!(waited.tries > 1 && waited.os_error == 33, "{waited:?}");
        assert!(held.waited().is_none(), "the same wait again");
        other.unlock().unwrap();
        held.append(b"two\n", soon()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"one\ntwo\n");
    });
}

#[test]
fn others_can_only_read_a_held_file_also_after_it_was_started_anew() {
    bounded(|| {
        let work = Work::new();
        let path = work.path(NAME);
        fs::write(&path, "one\n").unwrap();
        let mut held = Some(open(&path));
        for next in ["two\n", "three\n"] {
            others_can_only_read(&path);
            Held::start(&mut held, &path, next.as_bytes(), None, patiently()).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), next);
        }
        others_can_only_read(&path);
        held.unwrap().append(b"four\n", soon()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"three\nfour\n");
        assert_eq!(work.names(), [NAME]);
    });
}

#[test]
fn a_missing_file_is_absent_and_a_read_only_one_can_still_be_read() {
    bounded(|| {
        let work = Work::new();
        let path = work.path(NAME);
        for open in [Held::open, Held::open_to_read] {
            assert!(open(&path, soon()).unwrap().is_none());
            let without_folder = open(&work.path("gone").join(NAME), soon());
            assert_eq!(without_folder.unwrap_err().os_error, 3);
        }
        fs::write(&path, "one\n").unwrap();
        set_read_only(&path, true);
        assert_eq!(Held::open(&path, soon()).unwrap_err().os_error, 5);
        let mut held = Held::open_to_read(&path, soon()).unwrap().unwrap();
        others_can_only_read(&path);
        assert_eq!(held.append(b"two\n", soon()).unwrap_err().os_error, 5);
        assert_eq!(held.cut(0).unwrap_err().os_error, 5);
        assert_eq!(held.flush().unwrap_err().os_error, 5);
        let mut content = String::new();
        held.rewind().unwrap();
        held.read_to_string(&mut content).unwrap();
        assert_eq!((content.as_str(), held.end()), ("one\n", 4));
        drop(held);
        set_read_only(&path, false);
    });
}

#[test]
fn a_lock_has_one_owner_and_its_folder_is_made_but_never_the_root() {
    bounded(|| {
        let work = Work::new();
        let lock = claim(&work.0, "recovery/lock", soon()).unwrap();
        let failure = claim(&work.0, "recovery/lock", soon()).unwrap_err();
        assert_eq!(failure.os_error, 32);
        others_can_only_read(&work.path("recovery").join("lock"));
        drop(lock);
        claim(&work.0, "recovery/lock", soon()).unwrap();
        let failure = claim(&work.path("gone"), "recovery/lock", soon()).unwrap_err();
        assert_eq!(failure.os_error, 3);
        assert_eq!(work.names(), ["recovery"]);
    });
}

#[test]
fn the_old_file_keeps_its_bytes_under_the_first_free_name() {
    bounded(|| {
        let work = Work::new();
        let path = work.path(NAME);
        let mut held = None;
        Held::start(&mut held, &path, b"0\n", None, patiently()).unwrap();
        for number in 1..=2 {
            let kept = kept_name(&path);
            assert_eq!(kept, work.path(&format!("{NAME}.kept-{number}")));
            let next = format!("{number}\n");
            let started = Held::start(&mut held, &path, next.as_bytes(), Some(&kept), patiently());
            println!("a second name: {started:?}");
            if on_fat() {
                // There are no links, so the old file cannot be kept, and stays where it is.
                assert!(!started.unwrap_err().replaced && held.is_some());
                assert_eq!(fs::read(&path).unwrap(), b"0\n");
                assert_eq!(work.names(), [NAME]);
                return;
            }
            started.unwrap();
            // The append must reach the new file only.
            let journal = held.as_mut().unwrap();
            journal.append(b"record\n", soon()).unwrap();
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                format!("{number}\nrecord\n")
            );
        }
        let kept = |number| fs::read(work.path(&format!("{NAME}.kept-{number}"))).unwrap();
        assert_eq!(kept(1), b"0\n");
        assert_eq!(kept(2), b"1\nrecord\n");
    });
}

/// A handle without write access stands for a disk that refuses the flush, as in
/// `a_failed_last_flush_says_that_the_file_was_replaced`.
#[test]
fn a_failed_last_flush_does_not_take_the_second_name_from_the_old_file() {
    let work = Work::new();
    if on_fat() {
        // There are no links.
        return;
    }
    let (path, temp, kept) = (work.path(NAME), work.path("temp"), work.path("kept"));
    fs::write(&path, "old").unwrap();
    fs::write(&temp, "new").unwrap();
    let mut held = Some(open(&path));
    let file = File::open(&temp).unwrap();
    let put = crate::held::put_in_place(&mut held, &file, &temp, &path, Some(&kept), soon());
    let failure = put.unwrap_err();
    assert!(failure.replaced && failure.os_error == 5, "{failure:?}");
    assert!(held.is_none());
    assert_eq!(fs::read(&path).unwrap(), b"new");
    assert_eq!(fs::read(&kept).unwrap(), b"old");
}

/// The partial file is held at first, so that the rename has to be repeated, and the other file comes in between.
#[test]
fn a_file_that_comes_to_a_free_name_meanwhile_is_not_replaced() {
    bounded(|| {
        let work = Work::new();
        let (path, temp) = (work.path(NAME), work.path("temp"));
        fs::write(&temp, "new").unwrap();
        let file = hold(&temp, NO_DELETE);
        let comes = thread::spawn({
            let path = path.clone();
            move || {
                thread::sleep(Duration::from_millis(100));
                fs::write(&path, "of another program").unwrap();
            }
        });
        let put = crate::held::put_in_place(&mut None, &file, &temp, &path, None, patiently());
        comes.join().unwrap();
        let failure = put.unwrap_err();
        assert!(failure.os_error == 80 && !failure.replaced, "{failure:?}");
        assert_eq!(fs::read(&path).unwrap(), b"of another program");
    });
}

/// Another program stands in the way of each step in turn. A flush that fails is missing, because no program can cause it;
/// the test above has the last one.
#[test]
fn a_start_anew_that_fails_at_any_step_leaves_a_whole_file_and_no_second_name() {
    bounded(|| {
        let work = Work::new();
        let path = work.path(NAME);
        let partial = work.path("a.journal.utai-partial");
        let kept = work.path("a.journal.kept-1");
        fs::write(&path, "old").unwrap();
        for keep in [None, Some(kept.as_path())] {
            if keep.is_some() && on_fat() {
                continue;
            }
            let mut held = Some(open(&path));
            let start = |held: &mut Option<Held>| {
                let failure = Held::start(held, &path, b"new", keep, soon()).unwrap_err();
                println!("{failure:?}");
                failure
            };
            let nothing_changed = |failure: Failure, os_errors: &[i32]| {
                assert!(os_errors.contains(&failure.os_error), "{failure:?}");
                assert!(!failure.replaced);
                assert_eq!(fs::read(&path).unwrap(), b"old");
                assert_eq!(work.names(), [NAME]);
            };

            // The partial file cannot be opened.
            let other = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .share_mode(NO_WRITER)
                .open(&partial)
                .unwrap();
            let failure = start(&mut held);
            drop(other);
            fs::remove_file(&partial).unwrap();
            nothing_changed(failure, &[32]);

            // It cannot be written.
            fs::write(&partial, "").unwrap();
            let other = hold(&partial, SHARED);
            other.lock().unwrap();
            let failure = start(&mut held);
            drop(other);
            nothing_changed(failure, &[33]);

            // The old file cannot get a second name.
            if keep.is_some() {
                fs::write(&kept, "of another program").unwrap();
                let failure = start(&mut held);
                assert_eq!(fs::read(&kept).unwrap(), b"of another program");
                fs::remove_file(&kept).unwrap();
                nothing_changed(failure, &[183]);
            }
            assert!(held.is_some(), "the old file was closed too early");

            // The new file cannot get the first name.
            let other = hold(&path, NO_DELETE);
            let failure = start(&mut held);
            nothing_changed(failure, &[5, 32]);
            assert!(held.is_none());
            drop(other);
            held = Some(open(&path));
            set_read_only(&path, true);
            let failure = start(&mut held);
            nothing_changed(failure, if on_fat() { &[5, 183] } else { &[5] });
            set_read_only(&path, false);

            // It has the name, but it cannot be opened again.
            fs::write(&partial, "").unwrap();
            let other = OpenOptions::new()
                .access_mode(DELETE)
                .share_mode(SHARED)
                .open(&partial)
                .unwrap();
            held = Some(open(&path));
            let failure = start(&mut held);
            assert!(held.is_none());
            drop(other);
            assert!(failure.replaced && failure.os_error == 32, "{failure:?}");
            assert_eq!(fs::read(&path).unwrap(), b"new");
            if keep.is_some() {
                assert_eq!(fs::read(&kept).unwrap(), b"old");
                fs::remove_file(&kept).unwrap();
            }

            // Nobody has read the file that is there now.
            let failure = Held::start(&mut held, &path, b"old", None, soon()).unwrap_err();
            assert!(failure.os_error == 80 && !failure.replaced, "{failure:?}");
            assert_eq!(fs::read(&path).unwrap(), b"new");
            assert_eq!(work.names(), [NAME]);

            // With nobody in the way the next one succeeds.
            held = Some(open(&path));
            Held::start(&mut held, &path, b"old", None, patiently()).unwrap();
            assert_eq!(fs::read(&path).unwrap(), b"old");
            assert_eq!(work.names(), [NAME]);
        }
    });
}

#[test]
fn a_reader_always_finds_a_whole_file_while_it_is_started_anew() {
    bounded(|| {
        // Small, so that the reader comes back often enough to meet a moment without the file.
        const SIZE: usize = 1000;
        static DONE: AtomicBool = AtomicBool::new(false);
        let work = Work::new();
        let path = work.path(NAME);
        let mut held = None;
        Held::start(&mut held, &path, &[0; SIZE], None, patiently()).unwrap();
        let reader = thread::spawn({
            let path = path.clone();
            move || {
                let mut reads = 0;
                while !DONE.load(Ordering::Relaxed) {
                    match fs::read(&path) {
                        Ok(bytes) => {
                            assert_eq!(bytes.len(), SIZE);
                            assert!(bytes.iter().all(|byte| *byte == bytes[0]));
                            reads += 1;
                        }
                        Err(error) => {
                            assert!(matches!(error.raw_os_error(), Some(5 | 32)), "{error:?}");
                        }
                    }
                    if on_fat() {
                        // There a file that is open cannot be replaced.
                        thread::sleep(Duration::from_millis(1));
                    }
                }
                reads
            }
        });
        let kept = kept_name(&path);
        for round in 1..=100 {
            let keep = (!on_fat()).then_some(kept.as_path());
            Held::start(&mut held, &path, &[round; SIZE], keep, patiently()).unwrap();
            if keep.is_some() {
                fs::remove_file(&kept).unwrap();
            }
        }
        DONE.store(true, Ordering::Relaxed);
        println!("{} reads", reader.join().unwrap());
    });
}
