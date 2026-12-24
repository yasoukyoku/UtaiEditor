# File storage

`crates/utai-storage` holds the rules of ADR-0014, items 10 to 12, 14 and 16, for the files that UtaiEditor writes. It
uses the standard library only, has no `unsafe` code and depends on no other crate. The audio engine commits exports with
`replace` and opens the user's audio with `retry`, as the guardian does with the file that names the current version;
core, the guardian and shell A use `check_name`. Core keeps the
settings with `read`, `Slot::write` and `Bad::set_aside` ([core.md](core.md), "Settings"), and the command journal with
`claim` and `Held` ([core.md](core.md), "The command journal"). The records of exports are read with `read` and written
with `Slot::write` ([core.md](core.md), "Records of exports"). Core writes the mark of the
journal beside this crate, in place and without a flush, because it only has to outlive the process (ADR-0014 item 12b),
and removes it with `retry`.

Each statement below about Windows is marked: **measured** (Windows 11 build 26300, NTFS, Rust 1.100.1; most of it is
repeated by the tests of the crate), **documented** (by Microsoft), **inferred** or **not known**. What is measured on
NTFS is a promise for NTFS only.

## Reading: ok, absent, unreadable

`read(root, file, until)` reads `root/file`. `root` is a folder that is there whenever its drive is, such as the app root.

- `Found`: the bytes, which only a parser gets. A parse that succeeds gives the value and a `Slot`, the right to write
  the file. A parse that fails gives a `Bad` file, without that right.
- `Absent`, with a `Slot`: the file is not there, and `root` is. Windows gives the same error 3 for a missing folder and
  for a missing drive (measured), so the crate looks at `root` after an error 2 or 3.
- `Unreadable`, with the path and the OS error: everything else, a drive that is gone included. There is no `Slot`, so
  nothing can be written over the file (ADR-0014 item 11). A `Slot` cannot be made outside the crate.

A file that somebody has open for writing counts as held, not as read: an editor may empty a file and then fill it, and
what is read in between is neither the old nor the new content.

A file that antivirus software has removed looks absent. Windows does not tell the difference.

## Writing: the old file or the new one

`Slot::write` creates missing folders below the root, never the root itself, and then:

1. opens `<name>.utai-partial` beside the file; same volume, so the rename never copies. The name is always the same: a
   crash leaves at most this one file, and the next write overwrites it. A second writer gets error 32 and waits. If the
   name is a second one of another file, the content of that file is lost;
2. writes and flushes the content, so that it is on the disk before the name points to it;
3. renames the partial file over the file, while its handle is still open, so that there is no moment in which it is
   closed and has not got its name. A program that shares writing can open it all the same (measured); the rename then
   waits for that program if it does not share deletion;
4. flushes again, because the new name is metadata, which Windows caches until a flush (documented: "File Caching").

A write that fails before the rename changes nothing and removes its partial file, unless another program holds that
one; the next write overwrites it. When only the last flush fails, the new content is already there and
`Failure::replaced` says so.

Microsoft's page "Alternatives to using Transactional NTFS" gives the same order for replacing a document and says for the
last step: "One method to do this is with the ReplaceFile API". The crate renames instead, because `ReplaceFile` fails when
there is no target (measured), and when it fails with error 1176, "the replaced file no longer exists" unless a backup
name was given (documented: `ReplaceFileW`): the old content is gone and the new one is not in its place.

Between two tries of the rename an editor can save the file. So every try first compares the file with what was read,
and `write` answers `Changed`, without writing, when it differs; the caller reads again. Between the comparison and the
rename a few microseconds remain in which an edit can be lost.

`replace(file, temp, target, until)` is steps 3 and 4 for a file whose content the caller has written and flushed, with
no comparison.

What the rename does to the target (measured on NTFS):

| Target | Result |
| --- | --- |
| absent, or not open anywhere | replaced; there is no moment without a file |
| open in a program that shares it for deletion | replaced at once; that program goes on reading the old content |
| open in a program that does not | error 5 or 32 after the deadline; untouched |
| read-only, or a folder | error 5 after the deadline; untouched. The write protection is not overridden: somebody set it |
| a hard link | this name gets the new file; the other names keep the old one |
| a symbolic link | inferred: the link is replaced and the file that it names is untouched. The test of it runs where the account may create such links, and says so where it may not |
| owner, rights, creation time and further streams of the old file | those of the new file (inferred) |

Other places:

- **FAT32 and exFAT** (measured on virtual disks, on Windows 11 build 26300 and Windows 10 build 19045, with the same
  answers): our open file is renamed over the target as on NTFS, and a reader that opens the file again and again never
  meets a missing or half-written one. Two answers differ. A target that another program has open is refused with error 5
  after the deadline, also when that program shares it for deletion. A read-only target is refused with error 183 instead
  of 5. Neither file system has hard or symbolic links. Exports to a USB stick depend on this rename; a real stick was not
  tried.
- **Network drives: not known** under load. `MoveFileExW` and `FlushFileBuffers` are supported over SMB 3.0 (documented).
- **A drive that is gone**: error 3 at the first step, and nothing is created (measured with a letter that no drive has,
  and with a disk that is detached between a read and a write).
- **A full disk**: error 112, and the old file stays (measured on NTFS, FAT32 and exFAT). On NTFS the space of a deleted
  file can come back later. On Windows 11 writes were still refused for 50 seconds after a deletion once, and for at most
  33 ms in 16 other runs (measured); why is not known. So a user who makes room may have to wait before a save succeeds.

`tools/ci/run_storage_volumes.py` runs the tests of the crate on virtual disks with NTFS, FAT32 and exFAT in CI, fills
each of them and detaches it between a read and a write ([ci.md](ci.md)). On every file system the tests ask that a write
that fails leaves the old content and no partial file, and that a reader never meets a missing or half-written file. On
FAT32 and exFAT they accept four things that they do not accept on NTFS, and print what happened:

- a target that is open and shared for deletion is refused;
- a read-only target is refused with error 183 instead of 5;
- no hard or symbolic link can be made, so that nothing is tested about links, and a start anew that has to keep the old
  file (below) fails and leaves it where it is;
- fewer than four writes get past a reader that opens the file again and again for half a second.

Another test that fails there corrects the rows above; it is not loosened.

After a power loss: once `write` or `replace` has returned, content and name are on the disk as far as Windows controls it
(documented); a disk may ignore a flush (documented: `CreateFileW`). That a power loss *during* the rename leaves the old
or the new file is believed, not promised by any page that we know. No test covers it, since only a drill that cuts the
power could.

## A file that is appended to

`Held` is a file that one process keeps open and adds records to. An append does not go through a partial file and a
rename: that would write the whole file again for each record. It does not need to, because it changes nothing that is
there already. What can go wrong is only that a part of the new record stands behind the end. So:

- `append` writes behind the end in one call and flushes. When it returns, the record is on the disk as far as Windows
  controls it. A small append takes about 0.3 ms (measured on one fast drive: a median of 0.24 and 0.31 ms in two runs
  of 2,000, 9 ms at worst). A file opened with `FILE_FLAG_WRITE_THROUGH` was four times as fast without a flush, but
  Microsoft speaks of the cache of the drive only for that flag together with unbuffered writes (documented:
  `CreateFileW`).
- After an append that failed, a part of the record can be in the file, or all of it. The caller cuts the file back with
  `cut(end())`, which flushes too. After an append that the end of the process or a power loss interrupted, whoever
  reads the file finds the unfinished record and cuts it off. `append` does not cut by itself, because only the caller
  can say what follows when the cut fails as well.
- If a cut or its flush fails, nobody can tell what the file has. The file is opened again and read before anything more
  is written.
- A process can end between the write and the flush. The record can then be read like any other, but a power loss can
  still take it away. So whoever opens the file calls `flush` before it counts what it read as recorded.

That an append spares the bytes before it when it shares their sector and the power fails is assumed, as SQLite does. No
test covers it. That `append` flushes is tested with a pipe, whose flush returns only when the other end has read
everything; ending a process shows nothing, because what was written outlives it.

What another program can do with the file while it is held (measured on NTFS):

| It tries to | Result |
| --- | --- |
| read it | works if it lets others write; otherwise it gets error 32 |
| write to it, rename it, delete it or replace it | error 5 or 32 |
| rename or delete its folder | error 5 or 32 |
| lock a part of it | works. An append or a read of that part gets error 33, and `Held` repeats it until the deadline, a read for up to `PATIENCE`. A flush and a cut go on |
| map it into memory | works. An append goes on; a cut gets error 1224 until the mapping is gone |

The file is never opened with `FILE_SHARE_DELETE`: another program could then delete it, and appends and flushes would go
on without an error into a file that has no name any more (measured). `Held::open` gives nothing for a file that is not
there, and a failure with error 3 when its folder or drive is not. `Held::open_to_read` is for a file that cannot be
opened for writing, such as a read-only one.

**The lock.** `claim(root, file, until)` opens a file of its own that one handle at a time can have, and makes missing
folders below the root, as `Slot::write` does. A start anew closes the held file for some milliseconds, and in that time
a second process could open it: it did in 6 of 405 starts (measured). So whoever writes in the folder has the lock first,
and keeps it. The lock file is never renamed or deleted.

**Starting anew.** `Held::start` puts a new file in the place of the old one, with the steps of an atomic write: partial
file, flush, rename, flush. Then it opens the new file. The old one is closed only just before the rename, because
Windows replaces no file that is open without `FILE_SHARE_DELETE`. The handle of the partial file has to share deletion
for its own rename, so appends do not go through it. With a name from `kept_name`, `<name>.kept-<n>` with the first free
number, the old file gets that name as a hard link before the rename and keeps it.

If the caller has no old file, the new one is the first of its name: core makes a journal in this way, and also a file for
a document that no other file has any more, under a free name from `kept_name`. A file that came to the name meanwhile was
read by nobody, so it stays, and `start` fails with error 80. It looks right before each try of the rename. In the moment
between the two, some microseconds, a file can still be replaced.

| What fails | The name has | The caller has |
| --- | --- | --- |
| the partial file or its flush, or the second name | the old file | the old file, still open |
| the rename | the old file, and the second name is removed again | nothing: opens the file again |
| the last flush, or opening the new file; `Failure::replaced` is true | the new file; the old one has the second name, if one was asked for | the same |

So the name always has a whole file. NTFS removes the second name also while a reader keeps the file from being replaced
(measured). If the process ends between the link and the rename, the second name stays: it is one more name of the same
file, and the next one gets the next number.

## Bad files

`Bad::set_aside` renames the file to `<name>.corrupt-<n>` with the first free number. The content stays as it is, and the
next read finds the file absent. It compares as `write` does, so a file that was repaired in the meantime stays, with the
answer `Changed`.

## Waiting for other programs

`retry` repeats a call after the errors 5, 32 and 33, every 20 ms until a deadline, and at least once. All steps of one
operation share the deadline, which is `PATIENCE` (1 s) from its start. These numbers are not measured to be right: in
1,560 renames straight after writing, with Microsoft Defender on, none was refused (measured on one machine), which says
that a hold is rare there, not how long one lasts elsewhere. `Waited` gives the number of tries, the time and the last
error.

Error 5 also means a missing right or a read-only file, where waiting is useless. It is repeated because a rename reports a
target that is held with 5 (measured). Errors 2 and 3 are not repeated: for a file that may be missing they are the
normal answer, and waiting would cost a second at each first start.

`retry` sleeps, so it belongs on a thread that no other work waits for. There are two exceptions. The dispatcher of the
audio engine removes the temporary files of the exports that still run when audio ends, and waits up to one second when
one is held. The dispatcher of core reads and writes the settings; after a wait in vain it tries only once per request
for 5 seconds, so that many requests do not add up.

Windows does not say who holds a file. The texts of `STORAGE_CANNOT_READ` and `STORAGE_CANNOT_WRITE` therefore name
security software as one possible cause among others (ADR-0014 item 16). The caller logs each wait as `storage.held`, and
a source file that is not there as `storage.missing` ([audio.md](audio.md)): this shows whether one second is enough on
real machines, and whether error 2 should be repeated for files that must be there. A `Held` gives the last wait of its
opening or of a read with `waited`. A `read` or a `claim` that waited and then succeeded does not say so, so that such a
wait is in no log.

## What does not go through the crate

ADR-0014 says that all disk access goes through it. These places do not, on purpose:

- **Log files** are only appended to, with one write for each line. Each log deletes the oldest file of its chain after
  the first as it rolls (the ring of a chain), the guardian deletes the runs that its limits no longer keep file by
  file, and core reads them shared for reading, writing and deletion ([logs.md](logs.md), ADR-0014 item 16a). Reading
  them has the outcomes of item 10 and tries a file that another program holds again as item 16 says, through `retry`:
  absent, or unreadable with the OS error and the wait, which core logs as `storage.held`.
- **Crash records and dumps** in `logs/crash` are written and deleted by the guardian itself, with rules of their own
  ([crash-capture.md](crash-capture.md#what-stays-in-the-crash-folder)).
- **The folders for logs and temporary files** are made with `create_dir_all` by the guardian, core, the audio engine and
  shell A. They lie below the app root, from which the programs themselves run, so its drive is there. Once the data root
  can be moved to another drive, they have to be made only below a root that is there, as `Slot::write` does.
- **The content of an export** is a stream of any size, which the engine writes itself. Its temporary name is made by core
  and removed by the engine, or by core when no engine works on the export any more. Core removes that file, and the
  record of an export, through a handle that shows first that it is a plain file with one name, with `retry` around it
  ([core.md](core.md), "Records of exports"). The recording of the output in a diagnostic build is such a stream too,
  without a rename.
- **The content of the user's audio** is read by the decoder from the file that `retry` opened. An error in the middle is
  not repeated.
- **Access rights** of the shell's runtime folder are not file content.
- **The guardian's plan and the files of the UI** are part of the installed program, which nobody writes while it runs. The
  guardian opens the plan once; a scanner that holds it at that moment stops the start with `STORAGE_CANNOT_READ`. An
  open through `retry` is still to be done.

## Names

`check_name` refuses a file name that Windows reads as something else (ADR-0014 item 14): the device names of Microsoft's
list (documented: "Naming Files, Paths, and Namespaces") with any extension and in any case, a name that ends with a dot
or a space, a character that is not allowed, which covers the colon of a stream, and an empty name. It goes by the text
alone: on Windows 11 `CON.wav` is an ordinary file (measured), on Windows 10 it opens the device, so a test that tries
the name on a new machine hides the mistake. Its callers are core for the target of an export, which the user chooses,
the guardian for the instance names of its plan, which become names of log files, and for the folder of the current
version, and shell A for the files of the UI.

`tools/ci/check_reserved_names.py` holds the names in the repository and in a package to a stricter rule: it refuses
`COM0` and `LPT0` too, which Microsoft's list does not have.

## Items of ADR-0014 without code

| Item | Why there is none |
| --- | --- |
| 13, recursive delete with an ownership marker | Nothing that the product installs can be removed yet; the code comes with the first component that can. Two results of a trial for it: the marker has to be deleted last but one and the folder last, and a folder that is empty and has lost its marker has to be removable, or a delete that was interrupted between these two steps can never go on. `remove_dir_all` on the whole folder may delete the marker first |
| 15, models from bytes or through wide-character calls | no model is loaded yet |

Items 5, 18a, 19 and 19a, writes outside the two roots and in the registry, are checked by
`tools/ci/check_outside_writes.py` ([ci.md](ci.md), "Writes outside the app root").
