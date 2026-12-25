// Generated from protocol/schema/protocol.json by tools/ci/gen_protocol.py. DO NOT EDIT BY HAND.
// SPDX-License-Identifier: MIT OR Apache-2.0
import type * as T from "./types.js";
interface Definitions {
  // Candidate: Settled by compatibility and byte-accounting conformance measurements.
"session.hello": {params:T.Hello; result:T.HelloResult; notification:false};
"task.updated": {params:T.TaskUpdated; result:void; notification:true};
"task.cancel": {params:T.TaskCancel; result:T.TaskCancelResult; notification:false};
  // Candidate: Settled by task service integration.
"task.list": {params:T.Empty; result:T.TaskListResult; notification:false};
  // Candidate: Settled by compatibility and byte-accounting conformance measurements.
"session.stats": {params:T.Empty; result:T.SessionStatsResult; notification:false};
"session.heartbeat": {params:T.Heartbeat; result:void; notification:true};
"session.shutdown": {params:T.Shutdown; result:void; notification:true};
  // Candidate: The draft omits this shape; this minimal definition is settled by service integration.
"session.done": {params:T.Empty; result:void; notification:true};
  // Candidate: Settled by oversized-message recovery measurements.
"session.protocolError": {params:T.ProtocolError; result:void; notification:true};
  // Candidate: Settled by process supervision and restart measurements.
"session.expectBusy": {params:T.ExpectBusy; result:void; notification:true};
"proc.started": {params:T.ProcStarted; result:void; notification:true};
"proc.ended": {params:T.ProcEnded; result:void; notification:true};
"proc.restarting": {params:T.ProcRestarting; result:void; notification:true};
  // Candidate: One more start of an instance that stays off. Settled by process supervision and restart measurements.
"proc.startAgain": {params:T.ProcStartAgain; result:T.Empty; notification:false};
  // Candidate: Settled by process supervision and restart measurements.
"worker.spawn": {params:T.WorkerSpawn; result:T.WorkerSpawnResult; notification:false};
  // Candidate: Settled by process supervision and restart measurements.
"worker.kill": {params:T.WorkerKill; result:T.Killed; notification:false};
  // Candidate: Settled by process supervision and restart measurements.
"app.prepareQuit": {params:T.PrepareQuit; result:T.PrepareQuitResult; notification:false};
  // Candidate: Settled by device enumeration and capability measurements.
"job.processes": {params:T.Empty; result:T.JobProcesses; notification:false};
  // Candidate: Settled by process supervision and restart measurements.
"diag.jobMembers": {params:T.Empty; result:T.JobMembers; notification:false};
  // Candidate: Settled by process supervision and restart measurements.
"diag.kill": {params:T.DiagKill; result:T.Killed; notification:false};
  // Candidate: Settled by process supervision and restart measurements.
"diag.inject": {params:T.DiagInject; result:T.Armed; notification:false};
  // Candidate: Shell A only. Settled by the measurement of the clock paths.
"diag.clockMapping": {params:T.Empty; result:T.ClockMapping; notification:false};
  // Candidate: Shell A only. Settled by the measurement of the clock paths.
"diag.clockChannel": {params:T.DiagClockChannel; result:T.Empty; notification:false};
  // Candidate: The first request on every link of an audio process, which lets core in after it. Core gets it for a Stop that no audio process has taken. Settled by the audio engine prototype and recovery measurements.
"transport.stopAll": {params:T.StopAll; result:T.Stopped; notification:false};
  // Candidate: Settled by the two shell prototypes and window isolation measurements.
"clock.describe": {params:T.Empty; result:T.ClockDescription; notification:false};
  // Candidate: The draft omits this shape; this minimal definition is settled by service integration.
"doc.getSnapshot": {params:T.Empty; result:T.DocSnapshot; notification:false};
  // Candidate: The draft omits this shape; this minimal definition is settled by service integration.
"doc.getRange": {params:T.DocRange; result:T.DocRangeResult; notification:false};
"doc.apply": {params:T.DocApply; result:T.DocApplied; notification:false};
"doc.changed": {params:T.DocChanged; result:void; notification:true};
  // Candidate: Settled by the first page of the product that opens a document.
"doc.recover": {params:T.DocRecover; result:T.Revision; notification:false};
  // Candidate: The draft omits this shape; this minimal definition is settled by service integration.
"doc.newTestProject": {params:T.TestProject; result:T.Revision; notification:false};
  // Candidate: The draft omits this shape; this minimal definition is settled by service integration.
"settings.get": {params:T.SettingsGet; result:T.SettingsResult; notification:false};
  // Candidate: The draft omits this shape; this minimal definition is settled by service integration.
"settings.set": {params:T.SettingsSet; result:T.Empty; notification:false};
  // Candidate: Sent to every window after the answer to settings.set. Settled by the first settings page.
"settings.changed": {params:T.SettingsChanged; result:void; notification:true};
  // Candidate: Settled by a run of the log test page in both shells.
"log.sources": {params:T.Empty; result:T.LogSources; notification:false};
  // Candidate: One log request of a session is open at a time; all windows of a shell share its session. Another one gets IPC_TIMEOUT with timeout_ms 0 and may ask again. A page that follows a file asks again; no notification tells it. Settled by a run of the log test page in both shells.
"log.read": {params:T.LogRead; result:T.LogReadResult; notification:false};
"engine.status": {params:T.EngineStatus; result:void; notification:true};
  // Candidate: The user wants the sound back after engine.status said why it stays off. Settled by the first page of the product that shows it.
"engine.startAgain": {params:T.Empty; result:T.Empty; notification:false};
  // Candidate: The draft omits this shape; this minimal definition is settled by service integration.
"render.phraseState": {params:T.PhraseState; result:void; notification:true};
  // Candidate: The draft omits this shape; this minimal definition is settled by service integration.
"product.ready": {params:T.ProductReady; result:void; notification:true};
  // Candidate: Settled by the two shell prototypes and window isolation measurements.
"shell.qpcSync": {params:T.Empty; result:T.QpcSync; notification:false};
  // Candidate: The draft omits this shape; this minimal definition is settled by service integration.
"shell.openWindow": {params:T.WindowOpen; result:T.WindowOpened; notification:false};
  // Candidate: Each page gets it at its start and at every change. Settled by supervision and recovery experiments.
"shell.coreLink": {params:T.CoreLink; result:void; notification:true};
  // Candidate: The page of the main window gets it once for each other window that the shell closed or could not open again. Settled by supervision and recovery experiments.
"shell.windowLost": {params:T.WindowLost; result:void; notification:true};
  // Candidate: The main window is on the screen. Settled by process supervision and restart measurements.
"shell.ready": {params:T.Empty; result:void; notification:true};
  // Candidate: The windows that are open now, after one was opened, closed or moved, at most once a second. Settled by process supervision and restart measurements.
"shell.windows": {params:T.ShellWindows; result:void; notification:true};
  // Candidate: What a shell opens again at its start: nothing after the first start of the run. Settled by process supervision and restart measurements.
"shell.windowsBefore": {params:T.Empty; result:T.ShellWindows; notification:false};
"shell.pinCheck": {params:T.PinCheck; result:void; notification:true};
"shell.refused": {params:T.ErrorParams; result:void; notification:true};
"shell.rendererGone": {params:T.RendererGone; result:void; notification:true};
"shell.uiAudioEmitted": {params:T.UiAudioEmitted; result:void; notification:true};
  // Candidate: The report window shows this from now on. Settled by process supervision and restart measurements.
"report.show": {params:T.ReportShow; result:void; notification:true};
  // Candidate: There is nothing to say any more, so the window goes once it could be read. The process stays. Settled by process supervision and restart measurements.
"report.hide": {params:T.Empty; result:void; notification:true};
  // Candidate: Settled by process supervision and restart measurements.
"report.pressed": {params:T.ReportPressed; result:void; notification:true};
  // Candidate: Settled by process supervision and restart measurements.
"app.quitRequested": {params:T.QuitRequested; result:T.TaskCancelResult; notification:false};
"transport.command": {params:T.TransportCommand; result:T.TransportResult; notification:false};
"transport.stateChanged": {params:T.TransportChanged; result:void; notification:true};
  // Candidate: About every 100 ms while audio plays, for the time after its end. No window gets it. Settled by the audio engine prototype and recovery measurements.
"transport.position": {params:T.TransportPosition; result:void; notification:true};
"engine.loadProject": {params:T.LoadProject; result:T.Epoch; notification:false};
  // Candidate: The draft omits this shape; this minimal definition is settled by service integration.
"engine.applyEdits": {params:T.ApplyEdits; result:T.AppliedAtBlock; notification:false};
"engine.describe": {params:T.Empty; result:T.EngineDescription; notification:false};
"engine.counters": {params:T.Empty; result:T.Counters; notification:false};
"engine.glitches": {params:T.Counters; result:void; notification:true};
  // Candidate: Settled by the audio engine prototype and recovery measurements.
"engine.glitchEvents": {params:T.GlitchEvents; result:void; notification:true};
  // Candidate: Settled by the audio engine prototype and recovery measurements.
"audition.start": {params:T.AuditionStart; result:T.Started; notification:false};
"audition.keepAlive": {params:T.Owner; result:void; notification:true};
"audition.stop": {params:T.VoiceOwner; result:void; notification:true};
  // Candidate: The draft omits this shape; this minimal definition is settled by service integration.
"preview.start": {params:T.PreviewStart; result:void; notification:true};
  // Candidate: The draft omits this shape; this minimal definition is settled by service integration.
"preview.stop": {params:T.Owner; result:void; notification:true};
"export.start": {params:T.ExportStart; result:T.TaskId; notification:false};
"export.run": {params:T.ExportRun; result:T.TaskCancelResult; notification:false};
"export.progress": {params:T.ExportProgress; result:void; notification:true};
"export.finished": {params:T.ExportFinished; result:void; notification:true};
  // Candidate: The draft omits this shape; this minimal definition is settled by service integration.
"device.list": {params:T.Empty; result:T.DeviceList; notification:false};
  // Candidate: The draft omits this shape; this minimal definition is settled by service integration.
"device.select": {params:T.DeviceSelect; result:T.Empty; notification:false};
"device.changed": {params:T.DeviceChanged; result:void; notification:true};
  // Candidate: The draft omits this shape; this minimal definition is settled by service integration.
"peaks.request": {params:T.PathParams; result:T.TaskId; notification:false};
"peaks.ready": {params:T.PeaksReady; result:void; notification:true};
  // Candidate: Settled by import and intermediate-file measurements.
"import.start": {params:T.ImportStart; result:T.TaskCancelResult; notification:false};
  // Candidate: Settled by import and intermediate-file measurements.
"import.finished": {params:T.ImportFinished; result:void; notification:true};
  // Candidate: Settled by device enumeration and capability measurements.
"probe.enumerate": {params:T.Empty; result:T.ProbeReport; notification:false};
  // Candidate: Settled by device enumeration and capability measurements.
"probe.measure": {params:T.ProbeMeasure; result:T.TaskId; notification:false};
  // Candidate: The draft omits this shape; this minimal definition is settled by service integration.
"probe.completed": {params:T.CapabilityCompleted; result:void; notification:true};
  // Candidate: Settled by device enumeration and capability measurements.
"gpu.fallback": {params:T.GpuFallback; result:void; notification:true};
  // Candidate: Settled by device enumeration and capability measurements.
"hw.subscribe": {params:T.HwSubscribe; result:T.SubscriptionId; notification:false};
  // Candidate: The draft omits this shape; this minimal definition is settled by service integration.
"hw.unsubscribe": {params:T.SubscriptionId; result:T.Empty; notification:false};
  // Candidate: Settled by device enumeration and capability measurements.
"hw.usage": {params:T.HwUsage; result:void; notification:true};
}
export type MethodTable = {[M in keyof Definitions]: Definitions[M]};
export type RequestMethod = {[M in keyof MethodTable]: MethodTable[M]["notification"] extends false ? M : never}[keyof MethodTable];
export type NotificationMethod = Exclude<keyof MethodTable,RequestMethod>;
export type ParamsOf<M extends keyof MethodTable> = MethodTable[M]["params"];
export type ResultOf<M extends keyof MethodTable> = MethodTable[M]["result"];
export const SESSION_HELLO = "session.hello" as const;
export const TASK_UPDATED = "task.updated" as const;
export const TASK_CANCEL = "task.cancel" as const;
export const TASK_LIST = "task.list" as const;
export const SESSION_STATS = "session.stats" as const;
export const SESSION_HEARTBEAT = "session.heartbeat" as const;
export const SESSION_SHUTDOWN = "session.shutdown" as const;
export const SESSION_DONE = "session.done" as const;
export const SESSION_PROTOCOL_ERROR = "session.protocolError" as const;
export const SESSION_EXPECT_BUSY = "session.expectBusy" as const;
export const PROC_STARTED = "proc.started" as const;
export const PROC_ENDED = "proc.ended" as const;
export const PROC_RESTARTING = "proc.restarting" as const;
export const PROC_START_AGAIN = "proc.startAgain" as const;
export const WORKER_SPAWN = "worker.spawn" as const;
export const WORKER_KILL = "worker.kill" as const;
export const APP_PREPARE_QUIT = "app.prepareQuit" as const;
export const JOB_PROCESSES = "job.processes" as const;
export const DIAG_JOB_MEMBERS = "diag.jobMembers" as const;
export const DIAG_KILL = "diag.kill" as const;
export const DIAG_INJECT = "diag.inject" as const;
export const DIAG_CLOCK_MAPPING = "diag.clockMapping" as const;
export const DIAG_CLOCK_CHANNEL = "diag.clockChannel" as const;
export const TRANSPORT_STOP_ALL = "transport.stopAll" as const;
export const CLOCK_DESCRIBE = "clock.describe" as const;
export const DOC_GET_SNAPSHOT = "doc.getSnapshot" as const;
export const DOC_GET_RANGE = "doc.getRange" as const;
export const DOC_APPLY = "doc.apply" as const;
export const DOC_CHANGED = "doc.changed" as const;
export const DOC_RECOVER = "doc.recover" as const;
export const DOC_NEW_TEST_PROJECT = "doc.newTestProject" as const;
export const SETTINGS_GET = "settings.get" as const;
export const SETTINGS_SET = "settings.set" as const;
export const SETTINGS_CHANGED = "settings.changed" as const;
export const LOG_SOURCES = "log.sources" as const;
export const LOG_READ = "log.read" as const;
export const ENGINE_STATUS = "engine.status" as const;
export const ENGINE_START_AGAIN = "engine.startAgain" as const;
export const RENDER_PHRASE_STATE = "render.phraseState" as const;
export const PRODUCT_READY = "product.ready" as const;
export const SHELL_QPC_SYNC = "shell.qpcSync" as const;
export const SHELL_OPEN_WINDOW = "shell.openWindow" as const;
export const SHELL_CORE_LINK = "shell.coreLink" as const;
export const SHELL_WINDOW_LOST = "shell.windowLost" as const;
export const SHELL_READY = "shell.ready" as const;
export const SHELL_WINDOWS = "shell.windows" as const;
export const SHELL_WINDOWS_BEFORE = "shell.windowsBefore" as const;
export const SHELL_PIN_CHECK = "shell.pinCheck" as const;
export const SHELL_REFUSED = "shell.refused" as const;
export const SHELL_RENDERER_GONE = "shell.rendererGone" as const;
export const SHELL_UI_AUDIO_EMITTED = "shell.uiAudioEmitted" as const;
export const REPORT_SHOW = "report.show" as const;
export const REPORT_HIDE = "report.hide" as const;
export const REPORT_PRESSED = "report.pressed" as const;
export const APP_QUIT_REQUESTED = "app.quitRequested" as const;
export const TRANSPORT_COMMAND = "transport.command" as const;
export const TRANSPORT_STATE_CHANGED = "transport.stateChanged" as const;
export const TRANSPORT_POSITION = "transport.position" as const;
export const ENGINE_LOAD_PROJECT = "engine.loadProject" as const;
export const ENGINE_APPLY_EDITS = "engine.applyEdits" as const;
export const ENGINE_DESCRIBE = "engine.describe" as const;
export const ENGINE_COUNTERS = "engine.counters" as const;
export const ENGINE_GLITCHES = "engine.glitches" as const;
export const ENGINE_GLITCH_EVENTS = "engine.glitchEvents" as const;
export const AUDITION_START = "audition.start" as const;
export const AUDITION_KEEP_ALIVE = "audition.keepAlive" as const;
export const AUDITION_STOP = "audition.stop" as const;
export const PREVIEW_START = "preview.start" as const;
export const PREVIEW_STOP = "preview.stop" as const;
export const EXPORT_START = "export.start" as const;
export const EXPORT_RUN = "export.run" as const;
export const EXPORT_PROGRESS = "export.progress" as const;
export const EXPORT_FINISHED = "export.finished" as const;
export const DEVICE_LIST = "device.list" as const;
export const DEVICE_SELECT = "device.select" as const;
export const DEVICE_CHANGED = "device.changed" as const;
export const PEAKS_REQUEST = "peaks.request" as const;
export const PEAKS_READY = "peaks.ready" as const;
export const IMPORT_START = "import.start" as const;
export const IMPORT_FINISHED = "import.finished" as const;
export const PROBE_ENUMERATE = "probe.enumerate" as const;
export const PROBE_MEASURE = "probe.measure" as const;
export const PROBE_COMPLETED = "probe.completed" as const;
export const GPU_FALLBACK = "gpu.fallback" as const;
export const HW_SUBSCRIBE = "hw.subscribe" as const;
export const HW_UNSUBSCRIBE = "hw.unsubscribe" as const;
export const HW_USAGE = "hw.usage" as const;
/** The type names of each params and result, for project() in runtime.ts; a notification has no result. */
export const METHOD_TYPES: {readonly [M in keyof MethodTable]: readonly [params: string, result: string | null]} = {
"session.hello": ["Hello", "HelloResult"],
"task.updated": ["TaskUpdated", null],
"task.cancel": ["TaskCancel", "TaskCancelResult"],
"task.list": ["Empty", "TaskListResult"],
"session.stats": ["Empty", "SessionStatsResult"],
"session.heartbeat": ["Heartbeat", null],
"session.shutdown": ["Shutdown", null],
"session.done": ["Empty", null],
"session.protocolError": ["ProtocolError", null],
"session.expectBusy": ["ExpectBusy", null],
"proc.started": ["ProcStarted", null],
"proc.ended": ["ProcEnded", null],
"proc.restarting": ["ProcRestarting", null],
"proc.startAgain": ["ProcStartAgain", "Empty"],
"worker.spawn": ["WorkerSpawn", "WorkerSpawnResult"],
"worker.kill": ["WorkerKill", "Killed"],
"app.prepareQuit": ["PrepareQuit", "PrepareQuitResult"],
"job.processes": ["Empty", "JobProcesses"],
"diag.jobMembers": ["Empty", "JobMembers"],
"diag.kill": ["DiagKill", "Killed"],
"diag.inject": ["DiagInject", "Armed"],
"diag.clockMapping": ["Empty", "ClockMapping"],
"diag.clockChannel": ["DiagClockChannel", "Empty"],
"transport.stopAll": ["StopAll", "Stopped"],
"clock.describe": ["Empty", "ClockDescription"],
"doc.getSnapshot": ["Empty", "DocSnapshot"],
"doc.getRange": ["DocRange", "DocRangeResult"],
"doc.apply": ["DocApply", "DocApplied"],
"doc.changed": ["DocChanged", null],
"doc.recover": ["DocRecover", "Revision"],
"doc.newTestProject": ["TestProject", "Revision"],
"settings.get": ["SettingsGet", "SettingsResult"],
"settings.set": ["SettingsSet", "Empty"],
"settings.changed": ["SettingsChanged", null],
"log.sources": ["Empty", "LogSources"],
"log.read": ["LogRead", "LogReadResult"],
"engine.status": ["EngineStatus", null],
"engine.startAgain": ["Empty", "Empty"],
"render.phraseState": ["PhraseState", null],
"product.ready": ["ProductReady", null],
"shell.qpcSync": ["Empty", "QpcSync"],
"shell.openWindow": ["WindowOpen", "WindowOpened"],
"shell.coreLink": ["CoreLink", null],
"shell.windowLost": ["WindowLost", null],
"shell.ready": ["Empty", null],
"shell.windows": ["ShellWindows", null],
"shell.windowsBefore": ["Empty", "ShellWindows"],
"shell.pinCheck": ["PinCheck", null],
"shell.refused": ["ErrorParams", null],
"shell.rendererGone": ["RendererGone", null],
"shell.uiAudioEmitted": ["UiAudioEmitted", null],
"report.show": ["ReportShow", null],
"report.hide": ["Empty", null],
"report.pressed": ["ReportPressed", null],
"app.quitRequested": ["QuitRequested", "TaskCancelResult"],
"transport.command": ["TransportCommand", "TransportResult"],
"transport.stateChanged": ["TransportChanged", null],
"transport.position": ["TransportPosition", null],
"engine.loadProject": ["LoadProject", "Epoch"],
"engine.applyEdits": ["ApplyEdits", "AppliedAtBlock"],
"engine.describe": ["Empty", "EngineDescription"],
"engine.counters": ["Empty", "Counters"],
"engine.glitches": ["Counters", null],
"engine.glitchEvents": ["GlitchEvents", null],
"audition.start": ["AuditionStart", "Started"],
"audition.keepAlive": ["Owner", null],
"audition.stop": ["VoiceOwner", null],
"preview.start": ["PreviewStart", null],
"preview.stop": ["Owner", null],
"export.start": ["ExportStart", "TaskId"],
"export.run": ["ExportRun", "TaskCancelResult"],
"export.progress": ["ExportProgress", null],
"export.finished": ["ExportFinished", null],
"device.list": ["Empty", "DeviceList"],
"device.select": ["DeviceSelect", "Empty"],
"device.changed": ["DeviceChanged", null],
"peaks.request": ["PathParams", "TaskId"],
"peaks.ready": ["PeaksReady", null],
"import.start": ["ImportStart", "TaskCancelResult"],
"import.finished": ["ImportFinished", null],
"probe.enumerate": ["Empty", "ProbeReport"],
"probe.measure": ["ProbeMeasure", "TaskId"],
"probe.completed": ["CapabilityCompleted", null],
"gpu.fallback": ["GpuFallback", null],
"hw.subscribe": ["HwSubscribe", "SubscriptionId"],
"hw.unsubscribe": ["SubscriptionId", "Empty"],
"hw.usage": ["HwUsage", null],
};
