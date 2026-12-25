## Error messages (ADR-0013 item 14, ADR-0016 item 15).
## Every code in protocol/schema/error-codes.tsv and crates/utai-errors/codes.tsv has a message
## here with the id error-<code in lower case, underscores as hyphens> and an .action attribute.

error-protocol-version-mismatch = UtaiEditor 的组成部分“{ $component }”使用的协议版本是 { $actual_version }，但需要的是 { $expected_version }。
    .action = 请重新安装 UtaiEditor，使所有组成部分都来自同一个版本。

error-protocol-capability-missing = UtaiEditor 的组成部分“{ $component }”缺少此操作所需的功能“{ $capability }”。
    .action = 请重新安装 UtaiEditor，使所有组成部分都来自同一个版本。

error-ipc-message-too-large = UtaiEditor 各组成部分之间的一条消息有 { $size_bytes } 字节，超过了 { $limit_bytes } 字节的上限，没有送达。
    .action = 请再试一次。如果反复出现，请保存工作、重新启动 UtaiEditor，并附上日志文件报告问题。

error-ipc-peer-gone = 与 UtaiEditor 的组成部分“{ $component }”的连接已断开。
    .action = 请稍等它重新启动。如果这条消息一直不消失，请保存工作并重新启动 UtaiEditor。

error-ipc-timeout = UtaiEditor 的组成部分“{ $component }”在 { $timeout_ms } 毫秒内没有响应。
    .action = 请再试一次。如果反复出现，请保存工作、重新启动 UtaiEditor，并附上日志文件报告问题。

error-ipc-frame-malformed = 从 UtaiEditor 的组成部分“{ $component }”收到一条格式错误的消息，已丢弃。
    .action = 如果反复出现，请保存工作、重新启动 UtaiEditor，并附上日志文件报告问题。

error-ipc-method-not-found = UtaiEditor 的组成部分“{ $component }”不支持请求“{ $method }”。
    .action = 请重新安装 UtaiEditor，使所有组成部分都来自同一个版本。

error-ipc-connection-failed = 无法连接到 UtaiEditor 的组成部分“{ $component }”（系统错误 { $os_error }）。
    .action = 请保存工作并重新启动 UtaiEditor。如果反复出现，请附上日志文件报告问题。

error-ui-audio-emitted = UtaiEditor 的一个窗口试图发出声音。窗口始终处于静音状态，所以没有声音播出。
    .action = 请附上日志文件报告问题。通过音频引擎的播放不受影响。

error-ui-audio-api-access = UtaiEditor 的一个窗口试图使用已被禁止的浏览器功能 { $api }。
    .action = 请附上日志文件报告问题。通过音频引擎的播放不受影响。

error-shell-pin-check-failed = 网页引擎的设置与 UtaiEditor 自带的不一致（{ $check }），因此没有启动窗口。
    .action = 请重新启动 UtaiEditor。如果仍然出现这条信息，请重新安装或重新解压 UtaiEditor。如果还是不行，请附上日志文件报告问题。您的工程和设置不受影响。

error-shell-runtime-missing = UtaiEditor 自带的网页引擎缺失或不完整，因此没有启动窗口：{ $path }
    .action = 请重新安装或重新解压 UtaiEditor。您的工程和设置不受影响。

error-shell-runtime-acl-failed = UtaiEditor 无法让自带的网页引擎访问 { $path }（系统错误 { $os_error }）。Windows 可能因此不让窗口打开。
    .action = 如果窗口没有打开，请关闭 UtaiEditor，把它的整个文件夹复制到属于您自己的文件夹里，再从复制出来的那份启动。您的设置和声库都在这个文件夹里，请完整复制。

error-shell-window-failed = 无法打开窗口。
    .action = 请再试一次。如果反复出现，请保存工作、重新启动 UtaiEditor，并附上日志文件报告问题。

error-storage-cannot-read = 无法读取 { $path }（系统错误 { $os_error }）。该文件可能正被其他程序使用、被安全软件拦截，或者您没有访问权限。
    .action = 请关闭可能正在使用该文件的程序，检查访问权限，然后再试一次。

error-storage-corrupt = { $path } 已损坏，无法载入。
    .action = 如果有备份，请从备份恢复该文件。详细信息在日志文件中。

error-storage-format-newer = { $path } 是由较新版本的 UtaiEditor 写入的（文件格式 { $format }）。当前版本无法使用该文件，会让它保持原样。
    .action = 请使用较新版本的 UtaiEditor。如果想用当前版本重新开始，请先重命名该文件。

error-guardian-peer-refused = 一个不是由 UtaiEditor 启动、或没有正确表明身份的程序（进程 { $pid }）试图以组成部分“{ $role }”的身份连接，连接已被拒绝。
    .action = 无需操作。如果反复出现，请附上日志文件报告问题。

error-proc-start-failed = 无法启动 UtaiEditor 的组成部分“{ $role }”（{ $call } 失败，系统错误 { $os_error }）。
    .action = 如果还能保存工作，请先保存，然后重新启动 UtaiEditor。如果反复出现，请检查安全软件是否拦截了 UtaiEditor，并附上日志文件报告问题。

error-proc-call-failed = UtaiEditor 无法管理它的组成部分（{ $call } 失败，系统错误 { $os_error }）。
    .action = 请保存工作并重新启动 UtaiEditor。如果反复出现，请附上日志文件报告问题。

error-proc-restart-budget-spent = { $component ->
        [audio] 声音反复中断，现已关闭。您可以继续编辑。
       *[other] UtaiEditor 的组成部分“{ $component }”在 { $minutes } 分钟内被重新启动了 { $restarts } 次，但每次都再次停止。现在它已停止运行，不会再自动启动。
    }
    .action = { $component ->
        [audio] 请选择“重新启动声音”。如果每次播放都会中断，请先在 Windows 中选择其他输出设备。
       *[other] 如果还能保存工作，请先保存，然后重新启动 UtaiEditor。详细信息在日志文件中。
    }

error-proc-never-ready = { $component ->
        [audio] 声音连续 { $starts } 次无法启动，现已关闭。您可以继续编辑。
       *[other] UtaiEditor 的组成部分“{ $component }”连续 { $starts } 次启动失败。现在它已停用，不会再自动启动。
    }
    .action = { $component ->
        [audio] 请选择“重新启动声音”。如果仍然不行，请保存工作并重新启动 UtaiEditor。如果反复出现，请检查安全软件是否拦截了 UtaiEditor，并附上日志文件报告问题。
       *[other] 如果还能保存工作，请先保存，然后重新启动 UtaiEditor。
    }

error-proc-not-ending = { $component ->
        [audio] 声音部分已停止响应，Windows 还没有完全结束它。结束后，UtaiEditor 会尝试重新启动声音。您可以继续编辑。
       *[other] UtaiEditor 的组成部分“{ $component }”已停止响应，Windows 还没有完全结束它。
    }
    .action = { $component ->
        [audio] 如果声音没有恢复，请保存工作并重新启动 UtaiEditor。如果再次出现，请重新启动 Windows。
       *[other] 如果还能保存工作，请先保存，然后重新启动 UtaiEditor。如果再次出现，请重新启动 Windows。
    }

error-proc-stays-off = { $component ->
        [audio] 声音中断，现已关闭。您可以继续编辑。
       *[other] UtaiEditor 的组成部分“{ $component }”已停止运行，不会再自动启动。
    }
    .action = { $component ->
        [audio] 请选择“重新启动声音”。如果每次播放都会中断，请先在 Windows 中选择其他输出设备。
       *[other] 如果还能保存工作，请先保存，然后重新启动 UtaiEditor。
    }

error-crash-channel-path-too-long = 数据文件夹的路径太长，UtaiEditor 的组成部分如果崩溃，将无法保存崩溃详情：{ $path } 有 { $bytes } 字节，而上限是 { $limit } 字节。
    .action = 您可以继续工作。如需保留崩溃详情用于报告，请关闭 UtaiEditor，把数据文件夹移到更短的路径，然后重新启动。如果数据文件夹在 UtaiEditor 的文件夹里，请移动 UtaiEditor 的整个文件夹。

error-crash-channel-failed = UtaiEditor 无法为保存崩溃详情做好准备（{ $call } 失败，系统错误 { $os_error }）。
    .action = 您可以继续工作。请重新启动 UtaiEditor 再试一次。如果反复出现，请检查 UtaiEditor 能否写入数据文件夹，并附上日志文件报告问题。

error-crash-dump-failed = 无法保存 UtaiEditor 的组成部分“{ $role }”的崩溃或错误详情（{ $call } 失败，系统错误 { $os_error }）。
    .action = 请检查磁盘是否有剩余空间。如果再次出现，请附上日志文件报告问题。

error-diag-target-not-in-job = 诊断：进程 { $pid } 不属于这个 UtaiEditor，因此没有结束它。
    .action = 请指定由这个 UtaiEditor 启动的进程。这条消息只在诊断版本中出现。

error-diag-target-mismatch = 诊断：没有正在运行的进程同时符合 ID { $pid } 与给定的启动时间，因此没有结束任何进程。
    .action = 请先获取当前的进程列表，并使用其中给出的启动时间。这条消息只在诊断版本中出现。

error-diag-exit-code-invalid = 诊断：“{ $exit_code }”不是有效的退出代码，因此没有结束任何进程。
    .action = 请用十进制数，或用 0x 加最多八位十六进制数给出退出代码。这条消息只在诊断版本中出现。

error-core-peer-refused = 核心进程拒绝了来自 { $role } 进程（{ $pid }）的连接。
    .action = 只有这个 UtaiEditor 的窗口和工具才能连接核心进程。如果反复出现，请重新启动 UtaiEditor。详细信息在日志文件中。

error-doc-command-invalid = 无法修改或读取工程：“{ $op }”无效。
    .action = 请再编辑一次。如果反复失败，详细信息在日志文件中。

error-doc-target-not-found = 工程中已经没有这次编辑或请求所指的项目（{ $target }）。
    .action = 请刷新视图后再试一次。

error-doc-template-unsupported = 诊断：这个版本无法创建测试工程“{ $template }”。
    .action = 请使用这个版本支持的测试工程。这条消息只在诊断版本中出现。

error-journal-write-failed = UtaiEditor 无法把刚才的修改保存到 { $path }（系统错误 { $os_error }），所以这次修改没有生效。
    .action = 请腾出磁盘空间，关闭可能正在使用该文件的程序，检查访问权限，然后重新修改一次。

error-journal-not-kept = UtaiEditor 无法用另一个名称保留 { $path }（系统错误 { $os_error }），所以没能执行您选择的操作。该文件保持原样。
    .action = 请关闭可能正在使用该文件的程序，检查访问权限和磁盘剩余空间，然后再试一次。如果仍然不行，请自行把该文件移到其他文件夹，再新建工程。您的工作就在这个文件里，请不要删除它。

error-journal-not-replayed = 在打开您的工程时或刚打开之后，UtaiEditor 的某个组成部分连续 { $starts } 次停止运行，所以 UtaiEditor 没有再自动打开这个工程。您之前的工作仍在 { $path } 中。
    .action = 请再试一次，或者新建工程。如果新建工程，之前工作的文件会以另一个名称保留下来。详细信息在日志文件中。

error-export-path-invalid = 无法导出到“{ $path }”，因为这不是完整的文件路径、路径太长，或者 Windows 不允许使用这个文件名。
    .action = 请在导出对话框中重新选择目标文件。

error-export-range-empty = 没有可导出的内容：工程或所选范围内没有音频。
    .action = 请向工程添加音频或选择更长的范围，然后再导出。

error-export-failed = 导出失败，音频引擎没有给出原因。
    .action = 请再导出一次。如果反复失败，详细信息在日志文件中。

error-export-interrupted = 由于 UtaiEditor 或它的某个组成部分已退出，导出到 { $path } 的操作没有完成就中断了。没有生成新文件。
    .action = 请重新导出。

error-export-lost = UtaiEditor 已经无法确定导出到 { $path } 的结果。
    .action = 请检查该文件。如果文件不存在，或者还是旧的，请重新导出。

error-storage-cannot-write = 无法写入 { $path }（系统错误 { $os_error }）。文件夹可能不存在、磁盘可能已满、该文件可能正被其他程序使用、被安全软件拦截，或者您没有访问权限。
    .action = 请确认文件夹存在、磁盘有剩余空间，关闭可能正在使用该文件的程序，检查访问权限，然后再试一次。

error-export-format-unsupported = 当前版本无法导出采样为 { $bit_depth } 位 { $sample_format } 的 { $format } 文件。
    .action = 请选择 WAV，采样格式选 16、24、32 位整数或 32 位浮点，然后再导出。

error-export-too-large = 导出的文件将超过 WAV 文件的上限 { $limit_bytes } 字节。
    .action = 请缩短导出范围或选择更低的位深，然后再导出。

error-audio-peer-refused = 音频进程拒绝了来自 { $role } 进程（{ $pid }）的连接。
    .action = 只有这个 UtaiEditor 的核心进程才能连接音频进程。如果反复出现，请重新启动 UtaiEditor。详细信息在日志文件中。

error-audio-output-unavailable = 无法开始播放：没有已打开的音频输出。
    .action = 请确认输出设备已连接并在 Windows 中启用，然后再按一次播放。详细信息在日志文件中。

error-audio-no-project = 音频引擎尚未载入工程的最新状态，无法导出。
    .action = 请再导出一次。如果反复出现，请保存工作、重新启动 UtaiEditor，并附上日志文件报告问题。

error-audio-clip-beyond-source = 有片段超出了 { $path } 的末尾（该文件共 { $source_frames } 个采样帧）。
    .action = 请缩短该片段，或把它的起点移到文件范围之内，然后再试一次。

error-decode-corrupt = { $path } 已损坏，或者不是有效的音频文件。
    .action = 请换成未损坏的副本，或用制作它的程序重新导出。

error-decode-unsupported-format = 无法播放 { $path }：当前版本不支持它的编码方式、采样格式或声道数。
    .action = 请把文件转换为单声道或立体声的 PCM WAV 文件，然后重新添加。

error-decode-rate-mismatch = { $path } 的采样率是 { $file_rate_hz } Hz，而工程使用 { $project_rate_hz } Hz。当前版本还不能转换。
    .action = 请把文件转换为 { $project_rate_hz } Hz，或使用与该文件采样率相同的工程。

error-audio-output-open-failed = 无法打开音频输出（步骤 { $step }，错误 { $hresult }）。
    .action = 请确认输出设备已连接并在 Windows 中启用，且没有其他程序独占使用它，然后再按一次播放。详细信息在日志文件中。

error-audio-output-lost = 音频输出已丢失，播放已中断（错误 { $hresult }）。
    .action = 请确认输出设备仍然连接并在 Windows 中启用，然后再按一次播放。详细信息在日志文件中。

error-audio-core-away = UtaiEditor 的一个组成部分停止工作超过 { $seconds } 秒，因此播放已暂停。
    .action = 按“播放”即可从暂停的位置继续。

error-audio-restarting = 声音意外中断，UtaiEditor 正在恢复。
    .action = 请稍等。

error-audio-load-ended = 准备播放此工程时声音中断了 { $times } 次，因此暂时不再准备。您可以继续编辑。
    .action = 请删除或替换最后添加的音频文件，然后选择“重新启动声音”。
