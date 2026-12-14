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
    .action = Remove WebView2 policies and environment variables that other software or an administrator has set, then start UtaiEditor again. The details are in the log files.

error-shell-runtime-missing = UtaiEditor did not start its window because the web engine that belongs to it is missing or incomplete: { $path }
    .action = Install or unpack UtaiEditor again. Your projects and settings are not affected.

error-shell-window-failed = UtaiEditor could not open a window.
    .action = Try again. If it keeps happening, save your work, restart UtaiEditor and report the problem with the log files.

error-storage-cannot-read = UtaiEditor cannot read { $path } (system error { $os_error }). Another program may be using the file, security software may block it, or you may lack permission.
    .action = Close programs that may be using the file, check its permissions and try again.

error-storage-corrupt = { $path } is damaged and cannot be loaded.
    .action = Restore the file from a backup if you have one. The details are in the log files.

error-guardian-peer-refused = A program (process { $pid }) tried to connect to UtaiEditor as its { $role } part and was refused, because UtaiEditor did not start it or it did not identify itself correctly.
    .action = No action is needed. If this keeps happening, report the problem with the log files.

error-proc-start-failed = UtaiEditor could not start its { $role } part ({ $call } failed with system error { $os_error }).
    .action = Restart UtaiEditor. If it keeps happening, check whether security software blocks UtaiEditor, and report the problem with the log files.

error-proc-call-failed = UtaiEditor could not manage its parts ({ $call } failed with system error { $os_error }).
    .action = Save your work and restart UtaiEditor. If it keeps happening, report the problem with the log files.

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

error-export-path-invalid = Cannot export to "{ $path }" because it is not a complete file path.
    .action = Choose the destination file again in the export dialog.

error-export-range-empty = There is nothing to export: the project or the chosen range contains no audio.
    .action = Add audio to the project or choose a longer range, then export again.

error-export-failed = The export failed, and the audio engine gave no reason.
    .action = Try the export again. If it keeps failing, the details are in the log files.
