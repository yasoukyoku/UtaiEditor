# Generated from protocol/schema/protocol.json by tools/ci/gen_protocol.py. DO NOT EDIT BY HAND.
# SPDX-License-Identifier: MIT OR Apache-2.0
from . import types as T
# Candidate: Settled by compatibility and byte-accounting conformance measurements.
SESSION_HELLO = "session.hello"
TASK_UPDATED = "task.updated"
TASK_CANCEL = "task.cancel"
# Candidate: Settled by task service integration.
TASK_LIST = "task.list"
# Candidate: Settled by compatibility and byte-accounting conformance measurements.
SESSION_STATS = "session.stats"
SESSION_HEARTBEAT = "session.heartbeat"
SESSION_SHUTDOWN = "session.shutdown"
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
SESSION_DONE = "session.done"
# Candidate: Settled by oversized-message recovery measurements.
SESSION_PROTOCOL_ERROR = "session.protocolError"
# Candidate: Settled by process supervision and restart measurements.
SESSION_EXPECT_BUSY = "session.expectBusy"
PROC_STARTED = "proc.started"
PROC_ENDED = "proc.ended"
PROC_RESTARTING = "proc.restarting"
# Candidate: One more start of an instance that stays off. Settled by process supervision and restart measurements.
PROC_START_AGAIN = "proc.startAgain"
# Candidate: Settled by process supervision and restart measurements.
WORKER_SPAWN = "worker.spawn"
# Candidate: Settled by process supervision and restart measurements.
WORKER_KILL = "worker.kill"
# Candidate: Settled by process supervision and restart measurements.
APP_PREPARE_QUIT = "app.prepareQuit"
# Candidate: Settled by device enumeration and capability measurements.
JOB_PROCESSES = "job.processes"
# Candidate: Settled by process supervision and restart measurements.
DIAG_JOB_MEMBERS = "diag.jobMembers"
# Candidate: Settled by process supervision and restart measurements.
DIAG_KILL = "diag.kill"
# Candidate: Settled by process supervision and restart measurements.
DIAG_INJECT = "diag.inject"
# Candidate: Shell A only. Settled by the measurement of the clock paths.
DIAG_CLOCK_MAPPING = "diag.clockMapping"
# Candidate: Shell A only. Settled by the measurement of the clock paths.
DIAG_CLOCK_CHANNEL = "diag.clockChannel"
# Candidate: The first request on every link of an audio process, which lets core in after it. Core gets it for a Stop that no audio process has taken. Settled by the audio engine prototype and recovery measurements.
TRANSPORT_STOP_ALL = "transport.stopAll"
# Candidate: Settled by the two shell prototypes and window isolation measurements.
CLOCK_DESCRIBE = "clock.describe"
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
DOC_GET_SNAPSHOT = "doc.getSnapshot"
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
DOC_GET_RANGE = "doc.getRange"
DOC_APPLY = "doc.apply"
DOC_CHANGED = "doc.changed"
# Candidate: Settled by the first page of the product that opens a document.
DOC_RECOVER = "doc.recover"
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
DOC_NEW_TEST_PROJECT = "doc.newTestProject"
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
SETTINGS_GET = "settings.get"
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
SETTINGS_SET = "settings.set"
# Candidate: Sent to every window after the answer to settings.set. Settled by the first settings page.
SETTINGS_CHANGED = "settings.changed"
# Candidate: Settled by a run of the log test page in both shells.
LOG_SOURCES = "log.sources"
# Candidate: One log request of a session is open at a time; all windows of a shell share its session. Another one gets IPC_TIMEOUT with timeout_ms 0 and may ask again. A page that follows a file asks again; no notification tells it. Settled by a run of the log test page in both shells.
LOG_READ = "log.read"
ENGINE_STATUS = "engine.status"
# Candidate: The user wants the sound back after engine.status said why it stays off. Settled by the first page of the product that shows it.
ENGINE_START_AGAIN = "engine.startAgain"
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
RENDER_PHRASE_STATE = "render.phraseState"
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
PRODUCT_READY = "product.ready"
# Candidate: Settled by the two shell prototypes and window isolation measurements.
SHELL_QPC_SYNC = "shell.qpcSync"
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
SHELL_OPEN_WINDOW = "shell.openWindow"
# Candidate: Each page gets it at its start and at every change. Settled by supervision and recovery experiments.
SHELL_CORE_LINK = "shell.coreLink"
# Candidate: The page of the main window gets it once for each other window that the shell closed or could not open again. Settled by supervision and recovery experiments.
SHELL_WINDOW_LOST = "shell.windowLost"
# Candidate: The main window is on the screen. Settled by process supervision and restart measurements.
SHELL_READY = "shell.ready"
# Candidate: The windows that are open now, after one was opened, closed or moved, at most once a second. Settled by process supervision and restart measurements.
SHELL_WINDOWS = "shell.windows"
# Candidate: What a shell opens again at its start: nothing after the first start of the run. Settled by process supervision and restart measurements.
SHELL_WINDOWS_BEFORE = "shell.windowsBefore"
SHELL_PIN_CHECK = "shell.pinCheck"
SHELL_REFUSED = "shell.refused"
SHELL_RENDERER_GONE = "shell.rendererGone"
SHELL_UI_AUDIO_EMITTED = "shell.uiAudioEmitted"
# Candidate: The report window shows this from now on. Settled by process supervision and restart measurements.
REPORT_SHOW = "report.show"
# Candidate: There is nothing to say any more, so the window goes once it could be read. The process stays. Settled by process supervision and restart measurements.
REPORT_HIDE = "report.hide"
# Candidate: Settled by process supervision and restart measurements.
REPORT_PRESSED = "report.pressed"
# Candidate: Settled by process supervision and restart measurements.
APP_QUIT_REQUESTED = "app.quitRequested"
TRANSPORT_COMMAND = "transport.command"
TRANSPORT_STATE_CHANGED = "transport.stateChanged"
# Candidate: About every 100 ms while audio plays, for the time after its end. No window gets it. Settled by the audio engine prototype and recovery measurements.
TRANSPORT_POSITION = "transport.position"
ENGINE_LOAD_PROJECT = "engine.loadProject"
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
ENGINE_APPLY_EDITS = "engine.applyEdits"
ENGINE_DESCRIBE = "engine.describe"
ENGINE_COUNTERS = "engine.counters"
ENGINE_GLITCHES = "engine.glitches"
# Candidate: Settled by the audio engine prototype and recovery measurements.
ENGINE_GLITCH_EVENTS = "engine.glitchEvents"
# Candidate: Settled by the audio engine prototype and recovery measurements.
AUDITION_START = "audition.start"
AUDITION_KEEP_ALIVE = "audition.keepAlive"
AUDITION_STOP = "audition.stop"
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
PREVIEW_START = "preview.start"
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
PREVIEW_STOP = "preview.stop"
EXPORT_START = "export.start"
EXPORT_RUN = "export.run"
EXPORT_PROGRESS = "export.progress"
EXPORT_FINISHED = "export.finished"
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
DEVICE_LIST = "device.list"
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
DEVICE_SELECT = "device.select"
DEVICE_CHANGED = "device.changed"
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
PEAKS_REQUEST = "peaks.request"
PEAKS_READY = "peaks.ready"
# Candidate: Settled by import and intermediate-file measurements.
IMPORT_START = "import.start"
# Candidate: Settled by import and intermediate-file measurements.
IMPORT_FINISHED = "import.finished"
# Candidate: Settled by device enumeration and capability measurements.
PROBE_ENUMERATE = "probe.enumerate"
# Candidate: Settled by device enumeration and capability measurements.
PROBE_MEASURE = "probe.measure"
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
PROBE_COMPLETED = "probe.completed"
# Candidate: Settled by device enumeration and capability measurements.
GPU_FALLBACK = "gpu.fallback"
# Candidate: Settled by device enumeration and capability measurements.
HW_SUBSCRIBE = "hw.subscribe"
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
HW_UNSUBSCRIBE = "hw.unsubscribe"
# Candidate: Settled by device enumeration and capability measurements.
HW_USAGE = "hw.usage"
METHODS = {
SESSION_HELLO: (T.Hello, T.HelloResult),
TASK_UPDATED: (T.TaskUpdated, None),
TASK_CANCEL: (T.TaskCancel, T.TaskCancelResult),
TASK_LIST: (T.Empty, T.TaskListResult),
SESSION_STATS: (T.Empty, T.SessionStatsResult),
SESSION_HEARTBEAT: (T.Heartbeat, None),
SESSION_SHUTDOWN: (T.Shutdown, None),
SESSION_DONE: (T.Empty, None),
SESSION_PROTOCOL_ERROR: (T.ProtocolError, None),
SESSION_EXPECT_BUSY: (T.ExpectBusy, None),
PROC_STARTED: (T.ProcStarted, None),
PROC_ENDED: (T.ProcEnded, None),
PROC_RESTARTING: (T.ProcRestarting, None),
PROC_START_AGAIN: (T.ProcStartAgain, T.Empty),
WORKER_SPAWN: (T.WorkerSpawn, T.WorkerSpawnResult),
WORKER_KILL: (T.WorkerKill, T.Killed),
APP_PREPARE_QUIT: (T.PrepareQuit, T.PrepareQuitResult),
JOB_PROCESSES: (T.Empty, T.JobProcesses),
DIAG_JOB_MEMBERS: (T.Empty, T.JobMembers),
DIAG_KILL: (T.DiagKill, T.Killed),
DIAG_INJECT: (T.DiagInject, T.Armed),
DIAG_CLOCK_MAPPING: (T.Empty, T.ClockMapping),
DIAG_CLOCK_CHANNEL: (T.DiagClockChannel, T.Empty),
TRANSPORT_STOP_ALL: (T.StopAll, T.Stopped),
CLOCK_DESCRIBE: (T.Empty, T.ClockDescription),
DOC_GET_SNAPSHOT: (T.Empty, T.DocSnapshot),
DOC_GET_RANGE: (T.DocRange, T.DocRangeResult),
DOC_APPLY: (T.DocApply, T.DocApplied),
DOC_CHANGED: (T.DocChanged, None),
DOC_RECOVER: (T.DocRecover, T.Revision),
DOC_NEW_TEST_PROJECT: (T.TestProject, T.Revision),
SETTINGS_GET: (T.SettingsGet, T.SettingsResult),
SETTINGS_SET: (T.SettingsSet, T.Empty),
SETTINGS_CHANGED: (T.SettingsChanged, None),
LOG_SOURCES: (T.Empty, T.LogSources),
LOG_READ: (T.LogRead, T.LogReadResult),
ENGINE_STATUS: (T.EngineStatus, None),
ENGINE_START_AGAIN: (T.Empty, T.Empty),
RENDER_PHRASE_STATE: (T.PhraseState, None),
PRODUCT_READY: (T.ProductReady, None),
SHELL_QPC_SYNC: (T.Empty, T.QpcSync),
SHELL_OPEN_WINDOW: (T.WindowOpen, T.WindowOpened),
SHELL_CORE_LINK: (T.CoreLink, None),
SHELL_WINDOW_LOST: (T.WindowLost, None),
SHELL_READY: (T.Empty, None),
SHELL_WINDOWS: (T.ShellWindows, None),
SHELL_WINDOWS_BEFORE: (T.Empty, T.ShellWindows),
SHELL_PIN_CHECK: (T.PinCheck, None),
SHELL_REFUSED: (T.ErrorParams, None),
SHELL_RENDERER_GONE: (T.RendererGone, None),
SHELL_UI_AUDIO_EMITTED: (T.UiAudioEmitted, None),
REPORT_SHOW: (T.ReportShow, None),
REPORT_HIDE: (T.Empty, None),
REPORT_PRESSED: (T.ReportPressed, None),
APP_QUIT_REQUESTED: (T.QuitRequested, T.TaskCancelResult),
TRANSPORT_COMMAND: (T.TransportCommand, T.TransportResult),
TRANSPORT_STATE_CHANGED: (T.TransportChanged, None),
TRANSPORT_POSITION: (T.TransportPosition, None),
ENGINE_LOAD_PROJECT: (T.LoadProject, T.Epoch),
ENGINE_APPLY_EDITS: (T.ApplyEdits, T.AppliedAtBlock),
ENGINE_DESCRIBE: (T.Empty, T.EngineDescription),
ENGINE_COUNTERS: (T.Empty, T.Counters),
ENGINE_GLITCHES: (T.Counters, None),
ENGINE_GLITCH_EVENTS: (T.GlitchEvents, None),
AUDITION_START: (T.AuditionStart, T.Started),
AUDITION_KEEP_ALIVE: (T.Owner, None),
AUDITION_STOP: (T.VoiceOwner, None),
PREVIEW_START: (T.PreviewStart, None),
PREVIEW_STOP: (T.Owner, None),
EXPORT_START: (T.ExportStart, T.TaskId),
EXPORT_RUN: (T.ExportRun, T.TaskCancelResult),
EXPORT_PROGRESS: (T.ExportProgress, None),
EXPORT_FINISHED: (T.ExportFinished, None),
DEVICE_LIST: (T.Empty, T.DeviceList),
DEVICE_SELECT: (T.DeviceSelect, T.Empty),
DEVICE_CHANGED: (T.DeviceChanged, None),
PEAKS_REQUEST: (T.PathParams, T.TaskId),
PEAKS_READY: (T.PeaksReady, None),
IMPORT_START: (T.ImportStart, T.TaskCancelResult),
IMPORT_FINISHED: (T.ImportFinished, None),
PROBE_ENUMERATE: (T.Empty, T.ProbeReport),
PROBE_MEASURE: (T.ProbeMeasure, T.TaskId),
PROBE_COMPLETED: (T.CapabilityCompleted, None),
GPU_FALLBACK: (T.GpuFallback, None),
HW_SUBSCRIBE: (T.HwSubscribe, T.SubscriptionId),
HW_UNSUBSCRIBE: (T.SubscriptionId, T.Empty),
HW_USAGE: (T.HwUsage, None),
}
