## Error messages (ADR-0013 item 14, ADR-0016 item 15).
## Every code in protocol/schema/error-codes.tsv and crates/utai-errors/codes.tsv has a message
## here with the id error-<code in lower case, underscores as hyphens> and an .action attribute.

error-protocol-version-mismatch = UtaiEditor の構成要素「{ $component }」のプロトコルのバージョンは { $actual_version } ですが、{ $expected_version } が必要です。
    .action = すべての構成要素が同じリリースのものになるよう、UtaiEditor を再インストールしてください。

error-protocol-capability-missing = UtaiEditor の構成要素「{ $component }」には、この操作に必要な機能「{ $capability }」がありません。
    .action = すべての構成要素が同じリリースのものになるよう、UtaiEditor を再インストールしてください。

error-ipc-message-too-large = UtaiEditor の構成要素間のメッセージが { $size_bytes } バイトあり、上限の { $limit_bytes } バイトを超えたため、届けられませんでした。
    .action = もう一度操作してください。繰り返し起こる場合は、作業を保存して UtaiEditor を再起動し、ログファイルを添えて問題を報告してください。

error-ipc-peer-gone = UtaiEditor の構成要素「{ $component }」との接続が切れました。
    .action = 再起動するまで少しお待ちください。このメッセージが消えない場合は、作業を保存して UtaiEditor を再起動してください。

error-ipc-timeout = UtaiEditor の構成要素「{ $component }」から { $timeout_ms } ミリ秒以内に応答がありませんでした。
    .action = もう一度試してください。繰り返し起こる場合は、作業を保存して UtaiEditor を再起動し、ログファイルを添えて問題を報告してください。

error-ipc-frame-malformed = UtaiEditor の構成要素「{ $component }」から届いた不正な形式のメッセージを破棄しました。
    .action = 繰り返し起こる場合は、作業を保存して UtaiEditor を再起動し、ログファイルを添えて問題を報告してください。

error-ipc-method-not-found = UtaiEditor の構成要素「{ $component }」は、要求「{ $method }」に対応していません。
    .action = すべての構成要素が同じリリースのものになるよう、UtaiEditor を再インストールしてください。

error-ipc-connection-failed = UtaiEditor の構成要素「{ $component }」に接続できませんでした（システムエラー { $os_error }）。
    .action = 作業を保存して UtaiEditor を再起動してください。繰り返し起こる場合は、ログファイルを添えて問題を報告してください。

error-ui-audio-emitted = UtaiEditor のウィンドウが音を出そうとしました。ウィンドウは常にミュートされているため、何も聞こえていません。
    .action = ログファイルを添えて問題を報告してください。オーディオエンジンによる再生には影響ありません。

error-ui-audio-api-access = UtaiEditor のウィンドウが、ブロックされているブラウザー機能 { $api } を使おうとしました。
    .action = ログファイルを添えて問題を報告してください。オーディオエンジンによる再生には影響ありません。

error-shell-pin-check-failed = Web エンジンの設定が UtaiEditor に付属する状態と異なるため、ウィンドウを起動しませんでした（{ $check }）。
    .action = UtaiEditor をもう一度起動してください。同じメッセージが出る場合は、UtaiEditor をインストールし直すか、展開し直してください。それでも直らない場合は、ログファイルを添えて問題を報告してください。プロジェクトと設定には影響ありません。

error-shell-runtime-missing = UtaiEditor に付属する Web エンジンが見つからないか、不完全なため、ウィンドウを起動しませんでした：{ $path }
    .action = UtaiEditor をインストールし直すか、展開し直してください。プロジェクトと設定には影響ありません。

error-shell-runtime-acl-failed = UtaiEditor は付属の Web エンジンに { $path } へのアクセスを許可できませんでした（システムエラー { $os_error }）。このため、Windows がウィンドウを開かせない可能性があります。
    .action = ウィンドウが開かない場合は、UtaiEditor を終了し、そのフォルダー全体をご自身のフォルダーにコピーして、コピーした方を起動してください。設定と音源もそのフォルダーに入っているため、必ず全体をコピーしてください。

error-shell-window-failed = ウィンドウを開けませんでした。
    .action = もう一度試してください。繰り返し起こる場合は、作業を保存して UtaiEditor を再起動し、ログファイルを添えて問題を報告してください。

error-storage-cannot-read = { $path } を読み込めません（システムエラー { $os_error }）。他のプログラムがファイルを使用しているか、セキュリティソフトがブロックしているか、アクセス権がない可能性があります。
    .action = ファイルを使用している可能性のあるプログラムを閉じ、アクセス権を確認してから、もう一度試してください。

error-storage-corrupt = { $path } は破損しているため、読み込めません。
    .action = バックアップがあれば、そこからファイルを復元してください。詳しい情報はログファイルにあります。

error-storage-format-newer = { $path } は、より新しいバージョンの UtaiEditor で書き込まれています（ファイル形式 { $format }）。このバージョンではこのファイルを使用できないため、変更せずにそのまま残します。
    .action = 新しいバージョンの UtaiEditor を使用してください。このバージョンで新しく始める場合は、先にこのファイルの名前を変更してください。

error-guardian-peer-refused = UtaiEditor が起動していないか、正しく名乗らなかったプログラム（プロセス { $pid }）が、構成要素「{ $role }」として接続しようとしたため、接続を拒否しました。
    .action = 操作は必要ありません。繰り返し起こる場合は、ログファイルを添えて問題を報告してください。

error-proc-start-failed = UtaiEditor の構成要素「{ $role }」を起動できませんでした（{ $call } がシステムエラー { $os_error } で失敗しました）。
    .action = 作業をまだ保存できる場合は保存してから、UtaiEditor を再起動してください。繰り返し起こる場合は、セキュリティソフトが UtaiEditor をブロックしていないか確認し、ログファイルを添えて問題を報告してください。

error-proc-call-failed = UtaiEditor が構成要素を管理できませんでした（{ $call } がシステムエラー { $os_error } で失敗しました）。
    .action = 作業を保存して UtaiEditor を再起動してください。繰り返し起こる場合は、ログファイルを添えて問題を報告してください。

error-proc-restart-budget-spent = { $component ->
        [audio] 音が何度も止まったため、現在は音が出ません。編集は続けられます。
       *[other] UtaiEditor の構成要素「{ $component }」は { $minutes } 分以内に { $restarts } 回再起動されましたが、そのたびに停止しました。現在は停止したままです。
    }
    .action = { $component ->
        [audio] 「音をもう一度開始」を選んでください。再生のたびに止まる場合は、先に Windows で別の出力デバイスを選んでください。
       *[other] 作業をまだ保存できる場合は保存してから、UtaiEditor を再起動してください。詳しい情報はログファイルにあります。
    }

error-proc-never-ready = { $component ->
        [audio] 音を { $starts } 回続けて開始できなかったため、現在は音が出ません。編集は続けられます。
       *[other] UtaiEditor の構成要素「{ $component }」は { $starts } 回続けて起動に失敗しました。現在は停止したままです。
    }
    .action = { $component ->
        [audio] 「音をもう一度開始」を選んでください。それでも直らない場合は、作業を保存して UtaiEditor を再起動してください。繰り返し起こる場合は、セキュリティソフトが UtaiEditor をブロックしていないか確認し、ログファイルを添えて問題を報告してください。
       *[other] 作業をまだ保存できる場合は保存してから、UtaiEditor を再起動してください。
    }

error-proc-not-ending = { $component ->
        [audio] 音の処理が応答しなくなり、Windows による終了がまだ完了していません。完了すると、UtaiEditor は音をもう一度開始しようとします。編集は続けられます。
       *[other] UtaiEditor の構成要素「{ $component }」が応答しなくなり、Windows による終了がまだ完了していません。
    }
    .action = { $component ->
        [audio] 音が戻らない場合は、作業を保存して UtaiEditor を再起動してください。再び起こる場合は、Windows を再起動してください。
       *[other] 作業をまだ保存できる場合は保存してから、UtaiEditor を再起動してください。再び起こる場合は、Windows を再起動してください。
    }

error-proc-stays-off = { $component ->
        [audio] 音が止まり、現在は音が出ません。編集は続けられます。
       *[other] UtaiEditor の構成要素「{ $component }」が停止しました。自動的に再起動されることはありません。
    }
    .action = { $component ->
        [audio] 「音をもう一度開始」を選んでください。再生のたびに止まる場合は、先に Windows で別の出力デバイスを選んでください。
       *[other] 作業をまだ保存できる場合は保存してから、UtaiEditor を再起動してください。
    }

error-crash-channel-path-too-long = データフォルダーのパスが長すぎるため、UtaiEditor の構成要素がクラッシュしても、その詳細を保存できません。{ $path } は { $bytes } バイトですが、上限は { $limit } バイトです。
    .action = 作業は続けられます。報告用にクラッシュの詳細を残すには、UtaiEditor を終了し、データフォルダーをより短いパスに移してから、もう一度起動してください。データフォルダーが UtaiEditor のフォルダーの中にある場合は、UtaiEditor のフォルダー全体を移してください。

error-crash-channel-failed = UtaiEditor はクラッシュの詳細を保存する準備ができませんでした（{ $call } がシステムエラー { $os_error } で失敗しました）。
    .action = 作業は続けられます。もう一度試すには UtaiEditor を再起動してください。繰り返し起こる場合は、UtaiEditor がデータフォルダーに書き込めるか確認し、ログファイルを添えて問題を報告してください。

error-crash-dump-failed = UtaiEditor の構成要素「{ $role }」で起きたクラッシュまたはエラーの詳細を保存できませんでした（{ $call } がシステムエラー { $os_error } で失敗しました）。
    .action = ディスクに空きがあるか確認してください。再び起こる場合は、ログファイルを添えて問題を報告してください。

error-diag-target-not-in-job = 診断：プロセス { $pid } はこの UtaiEditor に属していないため、終了しませんでした。
    .action = この UtaiEditor が起動したプロセスを指定してください。このメッセージは診断用ビルドでのみ表示されます。

error-diag-target-mismatch = 診断：ID { $pid } と指定された開始時刻の両方に一致する実行中のプロセスがないため、何も終了しませんでした。
    .action = 現在のプロセス一覧を取得し、そこに示された開始時刻を指定してください。このメッセージは診断用ビルドでのみ表示されます。

error-diag-exit-code-invalid = 診断：「{ $exit_code }」は有効な終了コードではないため、何も終了しませんでした。
    .action = 終了コードは 10 進数、または 0x に続く 8 桁までの 16 進数で指定してください。このメッセージは診断用ビルドでのみ表示されます。

error-core-peer-refused = コアプロセスが { $role } プロセス（{ $pid }）からの接続を拒否しました。
    .action = コアプロセスに接続できるのは、この UtaiEditor のウィンドウとツールだけです。繰り返し起きる場合は UtaiEditor を再起動してください。詳しい情報はログファイルにあります。

error-doc-command-invalid = プロジェクトを変更または読み取りできませんでした：「{ $op }」が正しくありません。
    .action = もう一度編集してください。繰り返し失敗する場合、詳しい情報はログファイルにあります。

error-doc-target-not-found = この編集または要求が対象とする項目（{ $target }）は、プロジェクトにもうありません。
    .action = 表示を再読み込みしてから、もう一度試してください。

error-doc-template-unsupported = 診断：このビルドではテストプロジェクト「{ $template }」を作成できません。
    .action = このビルドが対応しているテストプロジェクトを使ってください。このメッセージは診断用ビルドでのみ表示されます。

error-journal-write-failed = 直前の変更を { $path } に保存できなかったため、変更は反映されませんでした（システムエラー { $os_error }）。
    .action = ディスクの空き容量を増やし、ファイルを使用している可能性のあるプログラムを閉じ、アクセス権を確認してから、もう一度変更してください。

error-journal-not-kept = { $path } を別の名前で残すことができなかったため、選択した操作を実行できませんでした（システムエラー { $os_error }）。ファイルは元のままです。
    .action = ファイルを使用している可能性のあるプログラムを閉じ、アクセス権とディスクの空き容量を確認してから、もう一度試してください。それでもうまくいかない場合は、このファイルを自分で別のフォルダーに移してから、新しいプロジェクトを作成してください。作業の内容が入っているので、ファイルは削除しないでください。

error-journal-not-replayed = プロジェクトを開いている途中、または開いた直後に、UtaiEditor の一部が { $starts } 回続けて停止しました。そのため、UtaiEditor はプロジェクトを自動では開き直していません。これまでの作業は { $path } に残っています。
    .action = もう一度試すか、新しいプロジェクトを作成してください。新しく作成する場合、これまでの作業が入ったファイルは別の名前で残ります。詳しい情報はログファイルにあります。

error-export-path-invalid = 「{ $path }」には書き出せません。完全なファイルパスではないか、パスが長すぎるか、Windows で使えないファイル名です。
    .action = 書き出しダイアログで出力先のファイルを選び直してください。

error-export-range-empty = 書き出す内容がありません：プロジェクトまたは選択した範囲にオーディオがありません。
    .action = プロジェクトにオーディオを追加するか、範囲を広げてから、もう一度書き出してください。

error-export-failed = 書き出しに失敗しました。オーディオエンジンから理由は示されませんでした。
    .action = もう一度書き出してください。繰り返し失敗する場合、詳しい情報はログファイルにあります。

error-export-interrupted = UtaiEditor またはその構成要素が終了したため、{ $path } への書き出しは完了する前に中断されました。新しいファイルは作成されていません。
    .action = もう一度書き出してください。

error-export-lost = { $path } への書き出しがどう終わったのか、UtaiEditor では確認できなくなりました。
    .action = ファイルを確認してください。ファイルがないか、古いままの場合は、もう一度書き出してください。

error-storage-cannot-write = { $path } に書き込めません（システムエラー { $os_error }）。フォルダーが存在しないか、ディスクがいっぱいか、他のプログラムがファイルを使用しているか、セキュリティソフトがブロックしているか、アクセス権がない可能性があります。
    .action = フォルダーがあり、ディスクに空きがあるか確認し、ファイルを使用している可能性のあるプログラムを閉じ、アクセス権を確認してから、もう一度試してください。

error-export-format-unsupported = このバージョンでは、{ $bit_depth } ビットの { $sample_format } サンプルの { $format } ファイルを書き出せません。
    .action = WAV を選び、16、24、32 ビット整数か 32 ビット浮動小数点のサンプルにしてから、もう一度書き出してください。

error-export-too-large = 書き出すファイルが WAV ファイルの上限 { $limit_bytes } バイトを超えます。
    .action = 範囲を短くするか、ビット深度を下げてから、もう一度書き出してください。

error-audio-peer-refused = オーディオプロセスが { $role } プロセス（{ $pid }）からの接続を拒否しました。
    .action = オーディオプロセスに接続できるのは、この UtaiEditor のコアプロセスだけです。繰り返し起きる場合は UtaiEditor を再起動してください。詳しい情報はログファイルにあります。

error-audio-output-unavailable = 再生を開始できません：開いているオーディオ出力がありません。
    .action = 出力デバイスが接続され、Windows で有効になっているか確認してから、もう一度再生してください。詳しい情報はログファイルにあります。

error-audio-no-project = オーディオエンジンにプロジェクトの最新の状態が読み込まれていないため、書き出せません。
    .action = もう一度書き出してください。繰り返し起こる場合は、作業を保存して UtaiEditor を再起動し、ログファイルを添えて問題を報告してください。

error-audio-clip-beyond-source = クリップが { $path } の終わりを越えています（このファイルは { $source_frames } サンプルフレームです）。
    .action = クリップを短くするか、開始位置をファイルの範囲内に移してから、もう一度試してください。

error-decode-corrupt = { $path } は破損しているか、正しいオーディオファイルではありません。
    .action = 破損していないコピーに差し替えるか、作成したプログラムからもう一度書き出してください。

error-decode-unsupported-format = { $path } を再生できません：このバージョンはその符号化方式、サンプル形式またはチャンネル数に対応していません。
    .action = ファイルをモノラルまたはステレオの PCM WAV ファイルに変換してから、もう一度追加してください。

error-decode-rate-mismatch = { $path } のサンプルレートは { $file_rate_hz } Hz ですが、プロジェクトは { $project_rate_hz } Hz です。このバージョンはまだ変換できません。
    .action = ファイルを { $project_rate_hz } Hz に変換するか、ファイルと同じサンプルレートのプロジェクトを使ってください。

error-audio-output-open-failed = オーディオ出力を開けませんでした（ステップ { $step }、エラー { $hresult }）。
    .action = 出力デバイスが接続され、Windows で有効になっていて、他のプログラムが排他的に使用していないか確認してから、もう一度再生してください。詳しい情報はログファイルにあります。

error-audio-output-lost = オーディオ出力が失われたため、再生を中断しました（エラー { $hresult }）。
    .action = 出力デバイスが接続されたまま Windows で有効になっているか確認してから、もう一度再生してください。詳しい情報はログファイルにあります。

error-audio-core-away = UtaiEditor の一部が { $seconds } 秒を超えて停止していたため、再生を一時停止しました。
    .action = 続きを再生するには、再生を押してください。

error-audio-restarting = 音が突然止まりました。UtaiEditor が元に戻しています。
    .action = 少しお待ちください。

error-audio-load-ended = このプロジェクトの再生を準備しているときに音が { $times } 回止まったため、準備を見合わせています。編集は続けられます。
    .action = 最後に追加したオーディオファイルを削除するか差し替えてから、「音をもう一度開始」を選んでください。
