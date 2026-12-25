# ADR-0036: Programs and plugins that the user already has are used in place

- Status: Accepted
- Date: 2026-12-25

## Context

ADR-0004 item 6 lets third-party native code in by one path: the component manager installs it after it has checked every file against a pinned hash. That fits components that we list. It does not fit the two kinds of native code that users bring themselves:

- UTAU users keep their own resamplers and wavtools (ADR-0009 item 4). Many of these are closed freeware that we may not distribute (ADR-0009 item 23). A program that a user brings can be one that we have never seen, so there is no hash to check it against.
- CLAP and VST3 plugins have standard folders, most of them outside ours ([entry.h](https://github.com/free-audio/clap/blob/main/include/clap/entry.h), [Plug-in Locations](https://steinbergmedia.github.io/vst3_dev_portal/pages/Technical+Documentation/Locations+Format/Plugin+Locations.html)). The installers of their makers put them there, often with a licence that is bound to the machine (inferred). A copy in our own folder would often not work (inferred).

So under ADR-0004 item 6 neither can be used where it is.

Such a file is a program like any other. It runs with the rights of the user: it can read the files of the user, use the network and write outside our folders. Keeping it in a process of its own contains its crashes, not its intentions (ADR-0004, Alternatives considered). Looking for plugins can already run their code: a host loads a CLAP file to learn which plugins are in it (`entry.h`), and the file with which a VST3 plugin can say so without being loaded is optional ([moduleinfo.json](https://steinbergmedia.github.io/vst3_dev_portal/pages/Technical+Documentation/VST+Module+Architecture/ModuleInfo-JSON.html)).

A project, a score or a voicebank from a stranger can name a program or a plugin. If a name were enough to start it, opening a file would run code. Even looking for the named file can do harm: with a path on the network, Windows connects to another machine (inferred).

A check of a file says nothing about what is at its place a moment later. Measured on Windows 11: a program that is replaced after the check runs. A program that is running, and a library that is loaded, can be renamed, and another file can take its place. A file that is held open so that others may only read it can be neither written nor replaced, and its folder cannot be renamed, but the program can still be started, or the library loaded. If the path leads through a junction that is set anew, the old path starts another file, and the final path of the open handle still starts the right one.

The owner decided on 2026-12-25 that such files are used where they are. The user is asked once for each file, before its first use, and is told its name, its place, that it has no signature if that is so, that it can read files and that it can use the network. Its hash is recorded, and a changed file is asked about again. Before the user agrees, the file is neither run nor loaded.

## Decision

1. Supersedes ADR-0004 item 6. Third-party native code, and all other third-party code of tier C (ADR-0004 item 5), enters only through the plugin trust flow. It has two ways:
   - Installed: only the component manager installs a component (ADR-0004 item 10). Every file is checked against its pinned hash before installation (ADR-0004 item 7), and the signature state of every installed component is recorded. What the user confirms before the installation, and whether unsigned components are accepted, is open in ADR-0004.
   - In place: an external resampler or wavtool (ADR-0009), or a CLAP or VST3 plugin, that the user already has is used where it is, as items 2 to 8 say. Nothing is installed, so what ADR-0004 items 7, 10 and 11 say about installed components does not apply to it. A plugin that is a folder counts as one file here. Whether a script, such as a batch file, can be used in this way is open; until that is settled, it is refused (see Open questions).

   Either way, the code runs only out of process, in processes inside the guardian's job (ADR-0002, ADR-0004 item 5). Importing a model or a voicebank never installs or runs native code: resampler executables, DLLs inside .oudep packages and ONNX Runtime custom-operator libraries are refused on that path (ADR-0012).
2. The application asks the user once for each file in place, before its first use. The question names the file and its folder and says so if the file has no signature. It says in plain words that the file can read the files of the user and can use the network (owner decision, 2026-12-25). Only a clear yes is an agreement; closing the question is not.
3. Before the user has agreed, no code of the file runs: it is neither started nor loaded, also not to find out what it is (owner decision, 2026-12-25). Until then the application reads it only as data, such as its name, size, signature and hash. A file that only a project, a score, a voicebank or a package has named is not even opened (item 7).
4. The application looks for plugins only in folders that the user has named. It offers the standard folders of both formats and the folders in `CLAP_PATH` as suggestions. It first lists the files that it has found, and the user answers for each file by itself.
5. The agreement is stored in a file of its own in `config/` (ADR-0014 item 1), with the place of the file and the SHA-256 of its content. For a plugin that is a folder, the hash covers the relative path and the content of every file in it, so a file that is changed, added, removed or renamed gives another hash. A folder with a file that cannot be read has no agreement. While the stored agreements cannot be read, no file has one; what happens to an unreadable file of ours is set in ADR-0014 items 10 and 11.
6. A file with another content, or at another place, has no agreement yet, and the user is asked again. What counts as another place for a file inside the app root or the data root is open (see Open questions). The process that starts or loads the file makes the check. It opens the file so that nobody can write, replace or delete it, compares the hash through this handle, and starts or loads the file by the final path of the handle while the handle is open. As long as the handle stays open, the file needs no new check. A plugin that is a folder is checked before every load, with all its files held in this way.
7. A project, a score, a voicebank or a package never gives this agreement, and opening one never brings up the question. The application looks up the named file among the agreements:
   - If there is none for it, no process starts for it and its path is not opened. The place that needs the file says that the user has not agreed to it, shows the path, and lets the user start the question from there.
   - If there is one, but the file is missing or changed, no process starts for it, and the place that needs the file gives the reason.
8. Core stores the agreements, as it does the settings, and asks the user through the interface (ADR-0002). Where nobody can be asked, as in a run without a window, a file without an agreement is not used.

## Consequences

- Users can work with the resamplers and plugins that they have, and we distribute none of them.
- Opening a file from a stranger never starts a resampler, a wavtool or a plugin that the user has not agreed to, and it does not put a question before the user that a quick yes would answer.
- An update of a plugin leads to one question for this plugin. Many plugins updated at once lead to many questions; the list of item 4 has to stay usable then.
- Harder: the same file at another place is asked about again.
- Harder: a plugin that writes into its own folder is asked about again after every such change. How many plugins do this is not known.
- Harder: while the application holds a file open (item 6), an updater cannot replace it.
- Harder: such a file does not move with our folders, and it can write outside them. The single folder of ADR-0014 does not hold for it (ADR-0014 items 1c and 17a).
- Risk: an agreement is not a sandbox. The code can do all that the user can do.
- Risk: the hash covers the file, or the folder of a plugin, and not what it loads from elsewhere, such as a library beside a resampler. A changed library beside an unchanged program is not noticed by item 6. Nor is a library that is put into the folder of a plugin between the check and the load. For the cache of rendered notes, ADR-0009 item 13 decides what is hashed.
- Risk: a resampler or a plugin that the user has agreed to gets data from the files of strangers, such as the flags of a note or the saved state of a plugin. A fault in it can be used that way.
- Risk: whoever passes on the whole app root passes on the agreements too. They hold only for the same content at the same place, so nothing runs by them that the first user has not agreed to.
- Risk: antivirus software may block or remove such a file. The message then names antivirus software as a likely cause and carries the error code of the system (ADR-0014 item 16).

## Alternatives considered

- Only installed components, as before. Rejected by the owner's decision: closed resamplers and commercial plugins could not be used (inferred).
- Copying the file into the components folder. Rejected: many plugins find their data and their licence by their place (inferred), and a copy does not get the updates of the original.
- One agreement for a whole folder. Not chosen: whatever is put into that folder later would run without a question.
- Searching the standard folders without asking, as both formats describe it for a host. Not chosen: the user would get a list, and a question for each entry that is used, from folders that they have not named.
- Only signed files. Rejected: most resamplers have no signature (inferred). The question says so instead.
- An agreement that belongs to the content alone, at any place. Not chosen: the same program beside other libraries can behave in another way.
- The agreements in the data root. Not chosen: the data root can be copied and passed on without the application, as a library of voicebanks and models. The agreements would go with it, and a program in that library would run at the same path without a question.

## Open questions

- What the question looks like, and how the list of item 4 stays usable when there are many files, so that nobody agrees blindly. Whether the question also says that the file can write outside our folders, and that a plugin does not travel with a portable copy of the application.
- What the question says about a signature that is broken, has expired or is not trusted by Windows, whether it names the signer, and which files of a plugin folder it looks at.
- Whether a refusal is remembered. Whether an agreement can be withdrawn in the settings, and what happens to a project that is open then. Whether the agreement to an older content stays when the user agrees to a newer one.
- Whether a script, such as a batch file, can be used as a resampler or wavtool. Some users have such wrappers (inferred). But a batch file can take text from a score as a command: in a measurement, a flag of a note wrote a file, although the batch file was started directly and without a shell. And the hash of a script does not cover the programs that it calls.
- Whether libraries beside a resampler are shown to the user or included in the check.
- The exact form of the hash of a plugin folder: the order and the spelling of the paths, and what a link inside the folder counts as.
- Whether a file inside the app root or the data root keeps its agreement when that folder moves or its drive gets another letter (ADR-0014 item 3).
- What a project keeps of a file that is missing or not agreed to, such as its name and the state of a plugin, whose form is open in ADR-0008. What is heard, and what an export does, while a plugin cannot be used. For a resampler or a wavtool, ADR-0009 items 8 and 9 have the answer: a failure that is reported, and never silence.
- Whether a path that the user gives on the command line counts as an agreement in a run without a window (item 8).
