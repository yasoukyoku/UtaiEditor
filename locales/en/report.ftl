## The report window: the small window of UtaiEditor for the time without its main window
## (ADR-0002 item 3, ADR-0013 items 13 and 14a).
## tools/ci/gen_report_texts.py copies these texts into the launcher. It takes one line for each text and no
## expression but plain variables. In the text of a button, "&" stands before its access key.

report-away = The UtaiEditor window closed unexpectedly
    .detail = It is opening again.

report-hung = The UtaiEditor window is not responding
    .detail = If it does not recover, UtaiEditor opens it again.

report-slow = UtaiEditor is still opening its window
    .detail = This can take a few minutes the first time, or on a slow drive such as a USB stick.

report-closed = The UtaiEditor window closed unexpectedly
    .detail = Choose "Try again" to open it again.

report-keeps-closing = The UtaiEditor window keeps closing unexpectedly
    .detail = It was opened again { $restarts } times within { $minutes } minutes and closed each time. UtaiEditor has stopped trying.

# "once" stands in place of the detail if only the last start failed, after others that had opened the window.
report-off = UtaiEditor could not open its window
    .detail = It tried { $starts } times and has stopped trying.
    .once = UtaiEditor has stopped trying.

# In place of the detail of the last one or of "report-closed", as long as Windows has not ended the last process of the window.
report-not-gone = The part of UtaiEditor that shows the window has not ended completely yet. Once it has, UtaiEditor tries to open the window again. If this takes too long, exit UtaiEditor and start it again.

# The detail is for a refused start without an error message of its own, and for a launcher that lacks a file of its own.
report-refused = UtaiEditor could not open its window
    .detail = A part of UtaiEditor is missing or was changed. Install or unpack UtaiEditor again. Your projects and settings are not affected.

# The detail is for a failure without an error message of its own.
report-not-started = UtaiEditor could not start
    .detail = Start UtaiEditor again. If it keeps happening, report the problem with the log files.

report-ending = UtaiEditor is closing

# Only while the audio part runs and a window was open before. "exports" is for the time after a Stop, and without core.
report-goes-on = Playback and exports that are running go on.
    .exports = Exports that are running go on.
report-exit-note = Exiting also stops playback and cancels exports that are running.
    .exports = Exiting cancels exports that are running.

report-stop = &Stop playback
# The message is the text of the button, the detail a line of the window.
report-stopped = Playback stopped
    .detail = Playback stopped.
report-stop-failed = Playback did not stop. To silence it, exit UtaiEditor.
report-try-again = &Try again
report-logs = Open the &log folder
report-exit = E&xit UtaiEditor
