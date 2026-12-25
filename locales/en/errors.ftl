## Error messages (ADR-0013 item 14, ADR-0016 item 15).
## Every code in protocol/schema/error-codes.tsv and crates/utai-errors/codes.tsv has a message
## here with the id error-<code in lower case, underscores as hyphens> and an .action attribute.

error-protocol-version-mismatch = The { $component } part of UtaiEditor uses protocol version { $actual_version }, but version { $expected_version } is required.
    .action = Reinstall UtaiEditor so that all of its parts come from the same release.

error-protocol-capability-missing = The { $component } part of UtaiEditor lacks the capability "{ $capability }", which this action needs.
    .action = Reinstall UtaiEditor so that all of its parts come from the same release.

error-ipc-message-too-large = A message between parts of UtaiEditor was { $size_bytes } bytes, over the limit of { $limit_bytes } bytes, and was not delivered.
    .action = Try the action again. If it keeps happening, save your work, restart UtaiEditor and report the problem with the log files.

error-ipc-peer-gone = The connection to the { $component } part of UtaiEditor was lost.
    .action = Wait a moment for it to restart. If this message stays, save your work and restart UtaiEditor.

error-ipc-timeout = The { $component } part of UtaiEditor did not answer within { $timeout_ms } ms.
    .action = Try again. If it keeps happening, save your work, restart UtaiEditor and report the problem with the log files.

error-ipc-frame-malformed = A malformed message from the { $component } part of UtaiEditor was discarded.
    .action = If this keeps happening, save your work, restart UtaiEditor and report the problem with the log files.

error-ipc-method-not-found = The { $component } part of UtaiEditor does not support the request "{ $method }".
    .action = Reinstall UtaiEditor so that all of its parts come from the same release.

error-ipc-connection-failed = UtaiEditor could not connect to its { $component } part (system error { $os_error }).
    .action = Save your work and restart UtaiEditor. If it keeps happening, report the problem with the log files.

error-ui-audio-emitted = A UtaiEditor window tried to play sound. Windows are always muted, so nothing was heard.
    .action = Report the problem with the log files. Playback through the audio engine is not affected.

error-ui-audio-api-access = A UtaiEditor window tried to use the blocked browser feature { $api }.
    .action = Report the problem with the log files. Playback through the audio engine is not affected.

error-shell-pin-check-failed = UtaiEditor did not start its window because the web engine is not set up the way UtaiEditor ships it ({ $check }).
    .action = Start UtaiEditor again. If the message comes back, install or unpack UtaiEditor again. If that does not help, report the problem with the log files. Your projects and settings are not affected.

error-shell-runtime-missing = UtaiEditor did not start its window because the web engine that belongs to it is missing or incomplete: { $path }
    .action = Install or unpack UtaiEditor again. Your projects and settings are not affected.

error-shell-runtime-acl-failed = UtaiEditor could not give its web engine access to { $path } (system error { $os_error }). Windows may not let the window open.
    .action = If no window opens, close UtaiEditor, copy its whole folder into a folder that belongs to you and start the copy. Your settings and voicebanks are inside that folder, so copy all of it.

error-shell-window-failed = UtaiEditor could not open a window.
    .action = Try again. If it keeps happening, save your work, restart UtaiEditor and report the problem with the log files.

error-storage-cannot-read = UtaiEditor cannot read { $path } (system error { $os_error }). Another program may be using the file, security software may block it, or you may lack permission.
    .action = Close programs that may be using the file, check its permissions and try again.

error-storage-corrupt = { $path } is damaged and cannot be loaded.
    .action = Restore the file from a backup if you have one. The details are in the log files.

error-storage-format-newer = { $path } was written by a newer version of UtaiEditor (file format { $format }). This version cannot use the file and leaves it as it is.
    .action = Use the newer version of UtaiEditor. To start afresh with this version, rename the file first.

error-guardian-peer-refused = A program (process { $pid }) tried to connect to UtaiEditor as its { $role } part and was refused, because UtaiEditor did not start it or it did not identify itself correctly.
    .action = No action is needed. If this keeps happening, report the problem with the log files.

error-proc-start-failed = UtaiEditor could not start its { $role } part ({ $call } failed with system error { $os_error }).
    .action = If you can still save your work, save it. Then restart UtaiEditor. If it keeps happening, check whether security software blocks UtaiEditor, and report the problem with the log files.

error-proc-call-failed = UtaiEditor could not manage its parts ({ $call } failed with system error { $os_error }).
    .action = Save your work and restart UtaiEditor. If it keeps happening, report the problem with the log files.

error-proc-restart-budget-spent = { $component ->
        [audio] The sound stopped again and again and is off now. You can go on editing.
       *[other] The { $component } part of UtaiEditor was started again { $restarts } times within { $minutes } minutes and stopped each time. It stays off now.
    }
    .action = { $component ->
        [audio] Choose "Start the sound again". If it stops each time you press Play, choose another output device in Windows first.
       *[other] If you can still save your work, save it. Then restart UtaiEditor. The details are in the log files.
    }

error-proc-never-ready = { $component ->
        [audio] The sound could not be started { $starts } times in a row and is off now. You can go on editing.
       *[other] The { $component } part of UtaiEditor failed to start { $starts } times in a row and stays off.
    }
    .action = { $component ->
        [audio] Choose "Start the sound again". If that does not help, save your work and restart UtaiEditor. If it keeps happening, check whether security software blocks UtaiEditor, and report the problem with the log files.
       *[other] If you can still save your work, save it. Then restart UtaiEditor.
    }

error-proc-not-ending = { $component ->
        [audio] The sound stopped responding, and Windows has not ended it completely yet. After that, UtaiEditor tries to start it again. You can go on editing.
       *[other] The { $component } part of UtaiEditor stopped responding, and Windows has not ended it completely yet.
    }
    .action = { $component ->
        [audio] If the sound does not come back, save your work and restart UtaiEditor. If it happens again, restart Windows.
       *[other] If you can still save your work, save it. Then restart UtaiEditor. If it happens again, restart Windows.
    }

error-proc-stays-off = { $component ->
        [audio] The sound stopped and is off now. You can go on editing.
       *[other] The { $component } part of UtaiEditor stopped and is not started again.
    }
    .action = { $component ->
        [audio] Choose "Start the sound again". If it stops each time you press Play, choose another output device in Windows first.
       *[other] If you can still save your work, save it. Then restart UtaiEditor.
    }

error-crash-channel-path-too-long = If a part of UtaiEditor crashes, the details cannot be saved, because the path of the data folder is too long: { $path } has { $bytes } bytes, and at most { $limit } are possible.
    .action = You can keep working. To have crash details for a report, close UtaiEditor, move the data folder to a shorter path and start UtaiEditor again. If the data folder is inside the folder of UtaiEditor, move that whole folder.

error-crash-channel-failed = UtaiEditor could not prepare the saving of crash details ({ $call } failed with system error { $os_error }).
    .action = You can keep working. Restart UtaiEditor to try again. If it keeps happening, check that UtaiEditor may write to its data folder, and report the problem with the log files.

error-crash-dump-failed = UtaiEditor could not save the details of a crash or an error in its { $role } part ({ $call } failed with system error { $os_error }).
    .action = Check that the disk has free space. If it happens again, report the problem with the log files.

error-diag-target-not-in-job = Diagnostics: process { $pid } does not belong to this UtaiEditor, so it was not ended.
    .action = Name a process that this UtaiEditor started. This message appears only in diagnostic builds.

error-diag-target-mismatch = Diagnostics: no running process has the id { $pid } together with the given start time, so nothing was ended.
    .action = Request the current list of processes and use the start time it gives. This message appears only in diagnostic builds.

error-diag-exit-code-invalid = Diagnostics: "{ $exit_code }" is not a valid exit code, so nothing was ended.
    .action = Give the exit code as a decimal number, or as 0x followed by up to eight hexadecimal digits. This message appears only in diagnostic builds.

error-core-peer-refused = The core process refused a connection from a { $role } process ({ $pid }).
    .action = Only the windows and tools of this UtaiEditor connect to the core process. If this keeps happening, restart UtaiEditor. The details are in the log files.

error-doc-command-invalid = The project could not be changed or read: "{ $op }" is not valid.
    .action = Try the edit again. If it keeps failing, the details are in the log files.

error-doc-target-not-found = The project no longer contains the item that this edit or request refers to ({ $target }).
    .action = Reload the view and try again.

error-doc-template-unsupported = Diagnostics: this build cannot create the test project "{ $template }".
    .action = Use a test project that this build supports. This message appears only in diagnostic builds.

error-journal-write-failed = Your last change was not made, because UtaiEditor could not save it to { $path } (system error { $os_error }).
    .action = Make room on the drive, close programs that may be using the file and check its permissions. Then make the change again.

error-journal-not-kept = UtaiEditor could not do what you chose, because it could not keep { $path } under another name (system error { $os_error }). The file is as it was.
    .action = Close programs that may be using the file, check its permissions and the free space on the drive, and try again. If that does not help, move the file to another folder yourself and start a new project. Do not delete the file: your work is in it.

error-journal-not-replayed = A part of UtaiEditor stopped { $starts } times in a row while it opened your project or shortly after, so UtaiEditor did not open the project again by itself. Your work is still in { $path }.
    .action = Try again, or start a new project. If you start a new one, UtaiEditor keeps the file with your earlier work under another name. The details are in the log files.

error-export-path-invalid = Cannot export to "{ $path }" because it is not a complete file path, the path is too long, or Windows does not allow the file name.
    .action = Choose the destination file again in the export dialog.

error-export-range-empty = There is nothing to export: the project or the chosen range contains no audio.
    .action = Add audio to the project or choose a longer range, then export again.

error-export-failed = The export failed, and the audio engine gave no reason.
    .action = Try the export again. If it keeps failing, the details are in the log files.

error-export-interrupted = The export to { $path } stopped before it was finished, because UtaiEditor or a part of it ended. No new file was written.
    .action = Export again.

error-export-lost = UtaiEditor can no longer tell how the export to { $path } ended.
    .action = Check the file. If it is missing or old, export again.

error-storage-cannot-write = UtaiEditor cannot write { $path } (system error { $os_error }). The folder may not exist, the disk may be full, another program may be using the file, security software may block it, or you may lack permission.
    .action = Check that the folder exists and the disk has free space, close programs that may be using the file, check its permissions and try again.

error-export-format-unsupported = This version cannot export { $format } files with { $bit_depth }-bit { $sample_format } samples.
    .action = Choose WAV with 16, 24 or 32-bit integer samples or 32-bit floating-point samples, then export again.

error-export-too-large = The export would be larger than { $limit_bytes } bytes, the limit of a WAV file.
    .action = Export a shorter range or choose a lower bit depth, then export again.

error-audio-peer-refused = The audio process refused a connection from a { $role } process ({ $pid }).
    .action = Only the core process of this UtaiEditor connects to the audio process. If this keeps happening, restart UtaiEditor. The details are in the log files.

error-audio-output-unavailable = Playback cannot start: no audio output is open.
    .action = Check that an output device is connected and enabled in Windows, then press Play again. The details are in the log files.

error-audio-no-project = The audio engine has not loaded the current state of the project, so it cannot export.
    .action = Export again. If it keeps happening, save your work, restart UtaiEditor and report the problem with the log files.

error-audio-clip-beyond-source = A clip reaches past the end of { $path }, which has { $source_frames } sample frames.
    .action = Shorten the clip or move its start inside the file, then try again.

error-decode-corrupt = { $path } is damaged or is not a valid audio file.
    .action = Replace the file with an undamaged copy, or export it again from the program that made it.

error-decode-unsupported-format = UtaiEditor cannot play { $path }: this version does not support its encoding, sample format or number of channels.
    .action = Convert the file to a mono or stereo PCM WAV file, then add it again.

error-decode-rate-mismatch = { $path } has a sample rate of { $file_rate_hz } Hz, but the project uses { $project_rate_hz } Hz. This version cannot convert it yet.
    .action = Convert the file to { $project_rate_hz } Hz, or use a project with the file's sample rate.

error-audio-output-open-failed = The audio output could not be opened (step { $step }, error { $hresult }).
    .action = Check that the output device is connected and enabled in Windows and that no other program is using it exclusively, then press Play again. The details are in the log files.

error-audio-output-lost = Playback was interrupted: the audio output was lost (error { $hresult }).
    .action = Check that the output device is still connected and enabled in Windows, then press Play again. The details are in the log files.

error-audio-core-away = Playback was paused because a part of UtaiEditor was away for more than { $seconds } seconds.
    .action = Press Play to go on.

error-audio-restarting = The sound stopped unexpectedly. UtaiEditor is bringing it back.
    .action = Wait a moment.

error-audio-load-ended = The sound stopped { $times } times while UtaiEditor prepared this project for playback, so it is not prepared again for now. You can go on editing.
    .action = Remove or replace the audio file that you added last, then choose "Start the sound again".
