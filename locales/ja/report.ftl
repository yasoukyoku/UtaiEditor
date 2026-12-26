## The report window: the small window of UtaiEditor for the time without its main window
## (ADR-0002 item 3, ADR-0013 items 13 and 14a).
## tools/ci/gen_report_texts.py copies these texts into the launcher. It takes one line for each text and no
## expression but plain variables. In the text of a button, "&" stands before its access key.

report-away = UtaiEditor のウィンドウが予期せず閉じました
    .detail = ウィンドウを開き直しています。

report-hung = UtaiEditor のウィンドウが応答していません
    .detail = 回復しない場合は、ウィンドウを開き直します。

report-slow = UtaiEditor はまだウィンドウを開いているところです
    .detail = 初回の起動時や、USB メモリーなどの低速なドライブから起動した場合は、数分かかることがあります。

report-closed = UtaiEditor のウィンドウが予期せず閉じました
    .detail = 「もう一度試す」を選ぶと、ウィンドウを開き直します。

report-keeps-closing = UtaiEditor のウィンドウが繰り返し閉じてしまいます
    .detail = { $minutes } 分以内に { $restarts } 回開き直しましたが、そのたびに閉じたため、自動で開くのをやめました。

# "once" stands in place of the detail if only the last start failed, after others that had opened the window.
report-off = UtaiEditor のウィンドウを開けませんでした
    .detail = { $starts } 回試しましたが開けなかったため、自動で開くのをやめました。
    .once = ウィンドウを自動で開くのをやめました。

# In place of the detail of the last one or of "report-closed", as long as Windows has not ended the last process of the window.
report-not-gone = ウィンドウを表示する処理がまだ完全には終了していません。この処理が終わると、UtaiEditor はもう一度ウィンドウを開こうとします。時間がかかりすぎる場合は、UtaiEditor を終了して、もう一度起動してください。

# The detail is for a refused start without an error message of its own, and for a launcher that lacks a file of its own.
report-refused = UtaiEditor のウィンドウを開けませんでした
    .detail = UtaiEditor の一部が見つからないか、変更されています。UtaiEditor をインストールし直すか、展開し直してください。プロジェクトと設定には影響ありません。

# The detail is for a failure without an error message of its own.
report-not-started = UtaiEditor を起動できませんでした
    .detail = UtaiEditor をもう一度起動してください。繰り返し起こる場合は、ログファイルを添えて問題を報告してください。

report-ending = UtaiEditor を終了しています

# Only while the audio part runs and a window was open before. "exports" is for the time after a Stop, and without core.
report-goes-on = 再生中の音と実行中の書き出しは、そのまま続きます。
    .exports = 実行中の書き出しは、そのまま続きます。
report-exit-note = 終了すると、再生中の音は止まり、実行中の書き出しは取り消されます。
    .exports = 終了すると、実行中の書き出しは取り消されます。

report-stop = 再生を停止(&S)
# The message is the text of the button, the detail a line of the window.
report-stopped = 再生を停止しました
    .detail = 再生を停止しました。
report-stop-failed = 再生を停止できませんでした。音を止めるには、UtaiEditor を終了してください。
report-try-again = もう一度試す(&T)
report-logs = ログのフォルダーを開く(&L)
report-exit = UtaiEditor を終了(&X)
