## The report window: the small window of UtaiEditor for the time without its main window
## (ADR-0002 item 3, ADR-0013 items 13 and 14a).
## tools/ci/gen_report_texts.py copies these texts into the launcher. It takes one line for each text and no
## expression but plain variables. In the text of a button, "&" stands before its access key.

report-away = UtaiEditor 的窗口意外关闭了
    .detail = 正在重新打开窗口。

report-hung = UtaiEditor 的窗口没有响应
    .detail = 如果它没有恢复，UtaiEditor 会重新打开窗口。

report-slow = UtaiEditor 还在打开窗口
    .detail = 第一次启动时，或者从 U 盘等较慢的磁盘启动时，可能需要几分钟。

report-closed = UtaiEditor 的窗口意外关闭了
    .detail = 选择“再试一次”可重新打开窗口。

report-keeps-closing = UtaiEditor 的窗口反复意外关闭
    .detail = { $minutes } 分钟内重新打开了 { $restarts } 次，每次都又关闭了，因此不再自动打开。

# "once" stands in place of the detail if only the last start failed, after others that had opened the window.
report-off = UtaiEditor 无法打开窗口
    .detail = 已经试了 { $starts } 次，不再自动重试。
    .once = UtaiEditor 不再自动打开窗口。

# In place of the detail of the last one or of "report-closed", as long as Windows has not ended the last process of the window.
report-not-gone = UtaiEditor 中负责显示窗口的部分还没有完全结束。结束后，UtaiEditor 会再次尝试打开窗口。如果等待太久，请退出 UtaiEditor，然后重新启动。

# The detail is for a refused start without an error message of its own, and for a launcher that lacks a file of its own.
report-refused = UtaiEditor 无法打开窗口
    .detail = UtaiEditor 的一部分缺失或被更改。请重新安装或重新解压 UtaiEditor。您的工程和设置不受影响。

# The detail is for a failure without an error message of its own.
report-not-started = UtaiEditor 无法启动
    .detail = 请重新启动 UtaiEditor。如果反复出现，请附上日志文件报告问题。

report-ending = UtaiEditor 正在退出

# Only while the audio part runs and a window was open before. "exports" is for the time after a Stop, and without core.
report-goes-on = 正在播放的声音和正在进行的导出会继续。
    .exports = 正在进行的导出会继续。
report-exit-note = 退出后，播放会停止，正在进行的导出会取消。
    .exports = 退出后，正在进行的导出会取消。

report-stop = 停止播放(&S)
# The message is the text of the button, the detail a line of the window.
report-stopped = 播放已停止
    .detail = 播放已停止。
report-stop-failed = 播放没有停下来。要让声音停止，请退出 UtaiEditor。
report-try-again = 再试一次(&T)
report-logs = 打开日志文件夹(&L)
report-exit = 退出 UtaiEditor(&X)
