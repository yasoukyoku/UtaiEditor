// Generated from protocol/schema/protocol.json by tools/ci/gen_protocol.py. DO NOT EDIT BY HAND.
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::types::*;
use serde::{Serialize, de::DeserializeOwned};
pub trait Method {
    type Params: Serialize + DeserializeOwned;
    type Result: Serialize + DeserializeOwned;
    const NAME: &'static str;
    const NOTIFICATION: bool;
}
/// Candidate: Settled by compatibility and byte-accounting conformance measurements.
pub const SESSION_HELLO: &str = "session.hello";
pub struct SessionHelloMethod;
impl Method for SessionHelloMethod {
    type Params = Hello;
    type Result = HelloResult;
    const NAME: &'static str = SESSION_HELLO;
    const NOTIFICATION: bool = false;
}
pub const TASK_UPDATED: &str = "task.updated";
pub struct TaskUpdatedMethod;
impl Method for TaskUpdatedMethod {
    type Params = TaskUpdated;
    type Result = ();
    const NAME: &'static str = TASK_UPDATED;
    const NOTIFICATION: bool = true;
}
pub const TASK_CANCEL: &str = "task.cancel";
pub struct TaskCancelMethod;
impl Method for TaskCancelMethod {
    type Params = TaskCancel;
    type Result = TaskCancelResult;
    const NAME: &'static str = TASK_CANCEL;
    const NOTIFICATION: bool = false;
}
/// Candidate: Settled by task service integration.
pub const TASK_LIST: &str = "task.list";
pub struct TaskListMethod;
impl Method for TaskListMethod {
    type Params = Empty;
    type Result = TaskListResult;
    const NAME: &'static str = TASK_LIST;
    const NOTIFICATION: bool = false;
}
/// Candidate: Settled by compatibility and byte-accounting conformance measurements.
pub const SESSION_STATS: &str = "session.stats";
pub struct SessionStatsMethod;
impl Method for SessionStatsMethod {
    type Params = Empty;
    type Result = SessionStatsResult;
    const NAME: &'static str = SESSION_STATS;
    const NOTIFICATION: bool = false;
}
pub const SESSION_HEARTBEAT: &str = "session.heartbeat";
pub struct SessionHeartbeatMethod;
impl Method for SessionHeartbeatMethod {
    type Params = Heartbeat;
    type Result = ();
    const NAME: &'static str = SESSION_HEARTBEAT;
    const NOTIFICATION: bool = true;
}
pub const SESSION_SHUTDOWN: &str = "session.shutdown";
pub struct SessionShutdownMethod;
impl Method for SessionShutdownMethod {
    type Params = Shutdown;
    type Result = ();
    const NAME: &'static str = SESSION_SHUTDOWN;
    const NOTIFICATION: bool = true;
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
pub const SESSION_DONE: &str = "session.done";
pub struct SessionDoneMethod;
impl Method for SessionDoneMethod {
    type Params = Empty;
    type Result = ();
    const NAME: &'static str = SESSION_DONE;
    const NOTIFICATION: bool = true;
}
/// Candidate: Settled by oversized-message recovery measurements.
pub const SESSION_PROTOCOL_ERROR: &str = "session.protocolError";
pub struct SessionProtocolErrorMethod;
impl Method for SessionProtocolErrorMethod {
    type Params = ProtocolError;
    type Result = ();
    const NAME: &'static str = SESSION_PROTOCOL_ERROR;
    const NOTIFICATION: bool = true;
}
/// Candidate: Settled by process supervision and restart measurements.
pub const SESSION_EXPECT_BUSY: &str = "session.expectBusy";
pub struct SessionExpectBusyMethod;
impl Method for SessionExpectBusyMethod {
    type Params = ExpectBusy;
    type Result = ();
    const NAME: &'static str = SESSION_EXPECT_BUSY;
    const NOTIFICATION: bool = true;
}
pub const PROC_STARTED: &str = "proc.started";
pub struct ProcStartedMethod;
impl Method for ProcStartedMethod {
    type Params = ProcStarted;
    type Result = ();
    const NAME: &'static str = PROC_STARTED;
    const NOTIFICATION: bool = true;
}
pub const PROC_ENDED: &str = "proc.ended";
pub struct ProcEndedMethod;
impl Method for ProcEndedMethod {
    type Params = ProcEnded;
    type Result = ();
    const NAME: &'static str = PROC_ENDED;
    const NOTIFICATION: bool = true;
}
pub const PROC_RESTARTING: &str = "proc.restarting";
pub struct ProcRestartingMethod;
impl Method for ProcRestartingMethod {
    type Params = ProcRestarting;
    type Result = ();
    const NAME: &'static str = PROC_RESTARTING;
    const NOTIFICATION: bool = true;
}
/// Candidate: One more start of an instance that stays off. Settled by process supervision and restart measurements.
pub const PROC_START_AGAIN: &str = "proc.startAgain";
pub struct ProcStartAgainMethod;
impl Method for ProcStartAgainMethod {
    type Params = ProcStartAgain;
    type Result = Empty;
    const NAME: &'static str = PROC_START_AGAIN;
    const NOTIFICATION: bool = false;
}
/// Candidate: Settled by process supervision and restart measurements.
pub const WORKER_SPAWN: &str = "worker.spawn";
pub struct WorkerSpawnMethod;
impl Method for WorkerSpawnMethod {
    type Params = WorkerSpawn;
    type Result = WorkerSpawnResult;
    const NAME: &'static str = WORKER_SPAWN;
    const NOTIFICATION: bool = false;
}
/// Candidate: Settled by process supervision and restart measurements.
pub const WORKER_KILL: &str = "worker.kill";
pub struct WorkerKillMethod;
impl Method for WorkerKillMethod {
    type Params = WorkerKill;
    type Result = Killed;
    const NAME: &'static str = WORKER_KILL;
    const NOTIFICATION: bool = false;
}
/// Candidate: Settled by process supervision and restart measurements.
pub const APP_PREPARE_QUIT: &str = "app.prepareQuit";
pub struct AppPrepareQuitMethod;
impl Method for AppPrepareQuitMethod {
    type Params = PrepareQuit;
    type Result = PrepareQuitResult;
    const NAME: &'static str = APP_PREPARE_QUIT;
    const NOTIFICATION: bool = false;
}
/// Candidate: Settled by device enumeration and capability measurements.
pub const JOB_PROCESSES: &str = "job.processes";
pub struct JobProcessesMethod;
impl Method for JobProcessesMethod {
    type Params = Empty;
    type Result = JobProcesses;
    const NAME: &'static str = JOB_PROCESSES;
    const NOTIFICATION: bool = false;
}
/// Candidate: Settled by process supervision and restart measurements.
pub const DIAG_JOB_MEMBERS: &str = "diag.jobMembers";
pub struct DiagJobMembersMethod;
impl Method for DiagJobMembersMethod {
    type Params = Empty;
    type Result = JobMembers;
    const NAME: &'static str = DIAG_JOB_MEMBERS;
    const NOTIFICATION: bool = false;
}
/// Candidate: Settled by process supervision and restart measurements.
pub const DIAG_KILL: &str = "diag.kill";
pub struct DiagKillMethod;
impl Method for DiagKillMethod {
    type Params = DiagKill;
    type Result = Killed;
    const NAME: &'static str = DIAG_KILL;
    const NOTIFICATION: bool = false;
}
/// Candidate: Settled by process supervision and restart measurements.
pub const DIAG_INJECT: &str = "diag.inject";
pub struct DiagInjectMethod;
impl Method for DiagInjectMethod {
    type Params = DiagInject;
    type Result = Armed;
    const NAME: &'static str = DIAG_INJECT;
    const NOTIFICATION: bool = false;
}
/// Candidate: Shell A only. Settled by the measurement of the clock paths.
pub const DIAG_CLOCK_MAPPING: &str = "diag.clockMapping";
pub struct DiagClockMappingMethod;
impl Method for DiagClockMappingMethod {
    type Params = Empty;
    type Result = ClockMapping;
    const NAME: &'static str = DIAG_CLOCK_MAPPING;
    const NOTIFICATION: bool = false;
}
/// Candidate: Shell A only. Settled by the measurement of the clock paths.
pub const DIAG_CLOCK_CHANNEL: &str = "diag.clockChannel";
pub struct DiagClockChannelMethod;
impl Method for DiagClockChannelMethod {
    type Params = DiagClockChannel;
    type Result = Empty;
    const NAME: &'static str = DIAG_CLOCK_CHANNEL;
    const NOTIFICATION: bool = false;
}
/// Candidate: The first request on every link of an audio process, which lets core in after it. Core gets it for a Stop that no audio process has taken. Settled by the audio engine prototype and recovery measurements.
pub const TRANSPORT_STOP_ALL: &str = "transport.stopAll";
pub struct TransportStopAllMethod;
impl Method for TransportStopAllMethod {
    type Params = StopAll;
    type Result = Stopped;
    const NAME: &'static str = TRANSPORT_STOP_ALL;
    const NOTIFICATION: bool = false;
}
/// Candidate: Settled by the two shell prototypes and window isolation measurements.
pub const CLOCK_DESCRIBE: &str = "clock.describe";
pub struct ClockDescribeMethod;
impl Method for ClockDescribeMethod {
    type Params = Empty;
    type Result = ClockDescription;
    const NAME: &'static str = CLOCK_DESCRIBE;
    const NOTIFICATION: bool = false;
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
pub const DOC_GET_SNAPSHOT: &str = "doc.getSnapshot";
pub struct DocGetSnapshotMethod;
impl Method for DocGetSnapshotMethod {
    type Params = Empty;
    type Result = DocSnapshot;
    const NAME: &'static str = DOC_GET_SNAPSHOT;
    const NOTIFICATION: bool = false;
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
pub const DOC_GET_RANGE: &str = "doc.getRange";
pub struct DocGetRangeMethod;
impl Method for DocGetRangeMethod {
    type Params = DocRange;
    type Result = DocRangeResult;
    const NAME: &'static str = DOC_GET_RANGE;
    const NOTIFICATION: bool = false;
}
pub const DOC_APPLY: &str = "doc.apply";
pub struct DocApplyMethod;
impl Method for DocApplyMethod {
    type Params = DocApply;
    type Result = DocApplied;
    const NAME: &'static str = DOC_APPLY;
    const NOTIFICATION: bool = false;
}
pub const DOC_CHANGED: &str = "doc.changed";
pub struct DocChangedMethod;
impl Method for DocChangedMethod {
    type Params = DocChanged;
    type Result = ();
    const NAME: &'static str = DOC_CHANGED;
    const NOTIFICATION: bool = true;
}
/// Candidate: Settled by the first page of the product that opens a document.
pub const DOC_RECOVER: &str = "doc.recover";
pub struct DocRecoverMethod;
impl Method for DocRecoverMethod {
    type Params = DocRecover;
    type Result = Revision;
    const NAME: &'static str = DOC_RECOVER;
    const NOTIFICATION: bool = false;
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
pub const DOC_NEW_TEST_PROJECT: &str = "doc.newTestProject";
pub struct DocNewTestProjectMethod;
impl Method for DocNewTestProjectMethod {
    type Params = TestProject;
    type Result = Revision;
    const NAME: &'static str = DOC_NEW_TEST_PROJECT;
    const NOTIFICATION: bool = false;
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
pub const SETTINGS_GET: &str = "settings.get";
pub struct SettingsGetMethod;
impl Method for SettingsGetMethod {
    type Params = SettingsGet;
    type Result = SettingsResult;
    const NAME: &'static str = SETTINGS_GET;
    const NOTIFICATION: bool = false;
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
pub const SETTINGS_SET: &str = "settings.set";
pub struct SettingsSetMethod;
impl Method for SettingsSetMethod {
    type Params = SettingsSet;
    type Result = Empty;
    const NAME: &'static str = SETTINGS_SET;
    const NOTIFICATION: bool = false;
}
/// Candidate: Sent to every window after the answer to settings.set. Settled by the first settings page.
pub const SETTINGS_CHANGED: &str = "settings.changed";
pub struct SettingsChangedMethod;
impl Method for SettingsChangedMethod {
    type Params = SettingsChanged;
    type Result = ();
    const NAME: &'static str = SETTINGS_CHANGED;
    const NOTIFICATION: bool = true;
}
/// Candidate: Settled by a run of the log test page in both shells.
pub const LOG_SOURCES: &str = "log.sources";
pub struct LogSourcesMethod;
impl Method for LogSourcesMethod {
    type Params = Empty;
    type Result = LogSources;
    const NAME: &'static str = LOG_SOURCES;
    const NOTIFICATION: bool = false;
}
/// Candidate: One log request of a session is open at a time; all windows of a shell share its session. Another one gets IPC_TIMEOUT with timeout_ms 0 and may ask again. A page that follows a file asks again; no notification tells it. Settled by a run of the log test page in both shells.
pub const LOG_READ: &str = "log.read";
pub struct LogReadMethod;
impl Method for LogReadMethod {
    type Params = LogRead;
    type Result = LogReadResult;
    const NAME: &'static str = LOG_READ;
    const NOTIFICATION: bool = false;
}
pub const ENGINE_STATUS: &str = "engine.status";
pub struct EngineStatusMethod;
impl Method for EngineStatusMethod {
    type Params = EngineStatus;
    type Result = ();
    const NAME: &'static str = ENGINE_STATUS;
    const NOTIFICATION: bool = true;
}
/// Candidate: The user wants the sound back after engine.status said why it stays off. Settled by the first page of the product that shows it.
pub const ENGINE_START_AGAIN: &str = "engine.startAgain";
pub struct EngineStartAgainMethod;
impl Method for EngineStartAgainMethod {
    type Params = Empty;
    type Result = Empty;
    const NAME: &'static str = ENGINE_START_AGAIN;
    const NOTIFICATION: bool = false;
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
pub const RENDER_PHRASE_STATE: &str = "render.phraseState";
pub struct RenderPhraseStateMethod;
impl Method for RenderPhraseStateMethod {
    type Params = PhraseState;
    type Result = ();
    const NAME: &'static str = RENDER_PHRASE_STATE;
    const NOTIFICATION: bool = true;
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
pub const PRODUCT_READY: &str = "product.ready";
pub struct ProductReadyMethod;
impl Method for ProductReadyMethod {
    type Params = ProductReady;
    type Result = ();
    const NAME: &'static str = PRODUCT_READY;
    const NOTIFICATION: bool = true;
}
/// Candidate: Settled by the two shell prototypes and window isolation measurements.
pub const SHELL_QPC_SYNC: &str = "shell.qpcSync";
pub struct ShellQpcSyncMethod;
impl Method for ShellQpcSyncMethod {
    type Params = Empty;
    type Result = QpcSync;
    const NAME: &'static str = SHELL_QPC_SYNC;
    const NOTIFICATION: bool = false;
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
pub const SHELL_OPEN_WINDOW: &str = "shell.openWindow";
pub struct ShellOpenWindowMethod;
impl Method for ShellOpenWindowMethod {
    type Params = WindowOpen;
    type Result = WindowOpened;
    const NAME: &'static str = SHELL_OPEN_WINDOW;
    const NOTIFICATION: bool = false;
}
/// Candidate: Each page gets it at its start and at every change. Settled by supervision and recovery experiments.
pub const SHELL_CORE_LINK: &str = "shell.coreLink";
pub struct ShellCoreLinkMethod;
impl Method for ShellCoreLinkMethod {
    type Params = CoreLink;
    type Result = ();
    const NAME: &'static str = SHELL_CORE_LINK;
    const NOTIFICATION: bool = true;
}
/// Candidate: The page of the main window gets it once for each other window that the shell closed or could not open again. Settled by supervision and recovery experiments.
pub const SHELL_WINDOW_LOST: &str = "shell.windowLost";
pub struct ShellWindowLostMethod;
impl Method for ShellWindowLostMethod {
    type Params = WindowLost;
    type Result = ();
    const NAME: &'static str = SHELL_WINDOW_LOST;
    const NOTIFICATION: bool = true;
}
/// Candidate: The main window is on the screen. Settled by process supervision and restart measurements.
pub const SHELL_READY: &str = "shell.ready";
pub struct ShellReadyMethod;
impl Method for ShellReadyMethod {
    type Params = Empty;
    type Result = ();
    const NAME: &'static str = SHELL_READY;
    const NOTIFICATION: bool = true;
}
/// Candidate: The windows that are open now, after one was opened, closed or moved, at most once a second. Settled by process supervision and restart measurements.
pub const SHELL_WINDOWS: &str = "shell.windows";
pub struct ShellWindowsMethod;
impl Method for ShellWindowsMethod {
    type Params = ShellWindows;
    type Result = ();
    const NAME: &'static str = SHELL_WINDOWS;
    const NOTIFICATION: bool = true;
}
/// Candidate: What a shell opens again at its start: nothing after the first start of the run. Settled by process supervision and restart measurements.
pub const SHELL_WINDOWS_BEFORE: &str = "shell.windowsBefore";
pub struct ShellWindowsBeforeMethod;
impl Method for ShellWindowsBeforeMethod {
    type Params = Empty;
    type Result = ShellWindows;
    const NAME: &'static str = SHELL_WINDOWS_BEFORE;
    const NOTIFICATION: bool = false;
}
pub const SHELL_PIN_CHECK: &str = "shell.pinCheck";
pub struct ShellPinCheckMethod;
impl Method for ShellPinCheckMethod {
    type Params = PinCheck;
    type Result = ();
    const NAME: &'static str = SHELL_PIN_CHECK;
    const NOTIFICATION: bool = true;
}
pub const SHELL_REFUSED: &str = "shell.refused";
pub struct ShellRefusedMethod;
impl Method for ShellRefusedMethod {
    type Params = ErrorParams;
    type Result = ();
    const NAME: &'static str = SHELL_REFUSED;
    const NOTIFICATION: bool = true;
}
pub const SHELL_RENDERER_GONE: &str = "shell.rendererGone";
pub struct ShellRendererGoneMethod;
impl Method for ShellRendererGoneMethod {
    type Params = RendererGone;
    type Result = ();
    const NAME: &'static str = SHELL_RENDERER_GONE;
    const NOTIFICATION: bool = true;
}
pub const SHELL_UI_AUDIO_EMITTED: &str = "shell.uiAudioEmitted";
pub struct ShellUiAudioEmittedMethod;
impl Method for ShellUiAudioEmittedMethod {
    type Params = UiAudioEmitted;
    type Result = ();
    const NAME: &'static str = SHELL_UI_AUDIO_EMITTED;
    const NOTIFICATION: bool = true;
}
/// Candidate: The report window shows this from now on. Settled by process supervision and restart measurements.
pub const REPORT_SHOW: &str = "report.show";
pub struct ReportShowMethod;
impl Method for ReportShowMethod {
    type Params = ReportShow;
    type Result = ();
    const NAME: &'static str = REPORT_SHOW;
    const NOTIFICATION: bool = true;
}
/// Candidate: There is nothing to say any more, so the window goes once it could be read. The process stays. Settled by process supervision and restart measurements.
pub const REPORT_HIDE: &str = "report.hide";
pub struct ReportHideMethod;
impl Method for ReportHideMethod {
    type Params = Empty;
    type Result = ();
    const NAME: &'static str = REPORT_HIDE;
    const NOTIFICATION: bool = true;
}
/// Candidate: Settled by process supervision and restart measurements.
pub const REPORT_PRESSED: &str = "report.pressed";
pub struct ReportPressedMethod;
impl Method for ReportPressedMethod {
    type Params = ReportPressed;
    type Result = ();
    const NAME: &'static str = REPORT_PRESSED;
    const NOTIFICATION: bool = true;
}
/// Candidate: Settled by process supervision and restart measurements.
pub const APP_QUIT_REQUESTED: &str = "app.quitRequested";
pub struct AppQuitRequestedMethod;
impl Method for AppQuitRequestedMethod {
    type Params = QuitRequested;
    type Result = TaskCancelResult;
    const NAME: &'static str = APP_QUIT_REQUESTED;
    const NOTIFICATION: bool = false;
}
pub const TRANSPORT_COMMAND: &str = "transport.command";
pub struct TransportCommandMethod;
impl Method for TransportCommandMethod {
    type Params = TransportCommand;
    type Result = TransportResult;
    const NAME: &'static str = TRANSPORT_COMMAND;
    const NOTIFICATION: bool = false;
}
pub const TRANSPORT_STATE_CHANGED: &str = "transport.stateChanged";
pub struct TransportStateChangedMethod;
impl Method for TransportStateChangedMethod {
    type Params = TransportChanged;
    type Result = ();
    const NAME: &'static str = TRANSPORT_STATE_CHANGED;
    const NOTIFICATION: bool = true;
}
/// Candidate: About every 100 ms while audio plays, for the time after its end. No window gets it. Settled by the audio engine prototype and recovery measurements.
pub const TRANSPORT_POSITION: &str = "transport.position";
pub struct TransportPositionMethod;
impl Method for TransportPositionMethod {
    type Params = TransportPosition;
    type Result = ();
    const NAME: &'static str = TRANSPORT_POSITION;
    const NOTIFICATION: bool = true;
}
pub const ENGINE_LOAD_PROJECT: &str = "engine.loadProject";
pub struct EngineLoadProjectMethod;
impl Method for EngineLoadProjectMethod {
    type Params = LoadProject;
    type Result = Epoch;
    const NAME: &'static str = ENGINE_LOAD_PROJECT;
    const NOTIFICATION: bool = false;
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
pub const ENGINE_APPLY_EDITS: &str = "engine.applyEdits";
pub struct EngineApplyEditsMethod;
impl Method for EngineApplyEditsMethod {
    type Params = ApplyEdits;
    type Result = AppliedAtBlock;
    const NAME: &'static str = ENGINE_APPLY_EDITS;
    const NOTIFICATION: bool = false;
}
pub const ENGINE_DESCRIBE: &str = "engine.describe";
pub struct EngineDescribeMethod;
impl Method for EngineDescribeMethod {
    type Params = Empty;
    type Result = EngineDescription;
    const NAME: &'static str = ENGINE_DESCRIBE;
    const NOTIFICATION: bool = false;
}
pub const ENGINE_COUNTERS: &str = "engine.counters";
pub struct EngineCountersMethod;
impl Method for EngineCountersMethod {
    type Params = Empty;
    type Result = Counters;
    const NAME: &'static str = ENGINE_COUNTERS;
    const NOTIFICATION: bool = false;
}
pub const ENGINE_GLITCHES: &str = "engine.glitches";
pub struct EngineGlitchesMethod;
impl Method for EngineGlitchesMethod {
    type Params = Counters;
    type Result = ();
    const NAME: &'static str = ENGINE_GLITCHES;
    const NOTIFICATION: bool = true;
}
/// Candidate: Settled by the audio engine prototype and recovery measurements.
pub const ENGINE_GLITCH_EVENTS: &str = "engine.glitchEvents";
pub struct EngineGlitchEventsMethod;
impl Method for EngineGlitchEventsMethod {
    type Params = GlitchEvents;
    type Result = ();
    const NAME: &'static str = ENGINE_GLITCH_EVENTS;
    const NOTIFICATION: bool = true;
}
/// Candidate: Settled by the audio engine prototype and recovery measurements.
pub const AUDITION_START: &str = "audition.start";
pub struct AuditionStartMethod;
impl Method for AuditionStartMethod {
    type Params = AuditionStart;
    type Result = Started;
    const NAME: &'static str = AUDITION_START;
    const NOTIFICATION: bool = false;
}
pub const AUDITION_KEEP_ALIVE: &str = "audition.keepAlive";
pub struct AuditionKeepAliveMethod;
impl Method for AuditionKeepAliveMethod {
    type Params = Owner;
    type Result = ();
    const NAME: &'static str = AUDITION_KEEP_ALIVE;
    const NOTIFICATION: bool = true;
}
pub const AUDITION_STOP: &str = "audition.stop";
pub struct AuditionStopMethod;
impl Method for AuditionStopMethod {
    type Params = VoiceOwner;
    type Result = ();
    const NAME: &'static str = AUDITION_STOP;
    const NOTIFICATION: bool = true;
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
pub const PREVIEW_START: &str = "preview.start";
pub struct PreviewStartMethod;
impl Method for PreviewStartMethod {
    type Params = PreviewStart;
    type Result = ();
    const NAME: &'static str = PREVIEW_START;
    const NOTIFICATION: bool = true;
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
pub const PREVIEW_STOP: &str = "preview.stop";
pub struct PreviewStopMethod;
impl Method for PreviewStopMethod {
    type Params = Owner;
    type Result = ();
    const NAME: &'static str = PREVIEW_STOP;
    const NOTIFICATION: bool = true;
}
pub const EXPORT_START: &str = "export.start";
pub struct ExportStartMethod;
impl Method for ExportStartMethod {
    type Params = ExportStart;
    type Result = TaskId;
    const NAME: &'static str = EXPORT_START;
    const NOTIFICATION: bool = false;
}
pub const EXPORT_RUN: &str = "export.run";
pub struct ExportRunMethod;
impl Method for ExportRunMethod {
    type Params = ExportRun;
    type Result = TaskCancelResult;
    const NAME: &'static str = EXPORT_RUN;
    const NOTIFICATION: bool = false;
}
pub const EXPORT_PROGRESS: &str = "export.progress";
pub struct ExportProgressMethod;
impl Method for ExportProgressMethod {
    type Params = ExportProgress;
    type Result = ();
    const NAME: &'static str = EXPORT_PROGRESS;
    const NOTIFICATION: bool = true;
}
pub const EXPORT_FINISHED: &str = "export.finished";
pub struct ExportFinishedMethod;
impl Method for ExportFinishedMethod {
    type Params = ExportFinished;
    type Result = ();
    const NAME: &'static str = EXPORT_FINISHED;
    const NOTIFICATION: bool = true;
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
pub const DEVICE_LIST: &str = "device.list";
pub struct DeviceListMethod;
impl Method for DeviceListMethod {
    type Params = Empty;
    type Result = DeviceList;
    const NAME: &'static str = DEVICE_LIST;
    const NOTIFICATION: bool = false;
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
pub const DEVICE_SELECT: &str = "device.select";
pub struct DeviceSelectMethod;
impl Method for DeviceSelectMethod {
    type Params = DeviceSelect;
    type Result = Empty;
    const NAME: &'static str = DEVICE_SELECT;
    const NOTIFICATION: bool = false;
}
pub const DEVICE_CHANGED: &str = "device.changed";
pub struct DeviceChangedMethod;
impl Method for DeviceChangedMethod {
    type Params = DeviceChanged;
    type Result = ();
    const NAME: &'static str = DEVICE_CHANGED;
    const NOTIFICATION: bool = true;
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
pub const PEAKS_REQUEST: &str = "peaks.request";
pub struct PeaksRequestMethod;
impl Method for PeaksRequestMethod {
    type Params = PathParams;
    type Result = TaskId;
    const NAME: &'static str = PEAKS_REQUEST;
    const NOTIFICATION: bool = false;
}
pub const PEAKS_READY: &str = "peaks.ready";
pub struct PeaksReadyMethod;
impl Method for PeaksReadyMethod {
    type Params = PeaksReady;
    type Result = ();
    const NAME: &'static str = PEAKS_READY;
    const NOTIFICATION: bool = true;
}
/// Candidate: Settled by import and intermediate-file measurements.
pub const IMPORT_START: &str = "import.start";
pub struct ImportStartMethod;
impl Method for ImportStartMethod {
    type Params = ImportStart;
    type Result = TaskCancelResult;
    const NAME: &'static str = IMPORT_START;
    const NOTIFICATION: bool = false;
}
/// Candidate: Settled by import and intermediate-file measurements.
pub const IMPORT_FINISHED: &str = "import.finished";
pub struct ImportFinishedMethod;
impl Method for ImportFinishedMethod {
    type Params = ImportFinished;
    type Result = ();
    const NAME: &'static str = IMPORT_FINISHED;
    const NOTIFICATION: bool = true;
}
/// Candidate: Settled by device enumeration and capability measurements.
pub const PROBE_ENUMERATE: &str = "probe.enumerate";
pub struct ProbeEnumerateMethod;
impl Method for ProbeEnumerateMethod {
    type Params = Empty;
    type Result = ProbeReport;
    const NAME: &'static str = PROBE_ENUMERATE;
    const NOTIFICATION: bool = false;
}
/// Candidate: Settled by device enumeration and capability measurements.
pub const PROBE_MEASURE: &str = "probe.measure";
pub struct ProbeMeasureMethod;
impl Method for ProbeMeasureMethod {
    type Params = ProbeMeasure;
    type Result = TaskId;
    const NAME: &'static str = PROBE_MEASURE;
    const NOTIFICATION: bool = false;
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
pub const PROBE_COMPLETED: &str = "probe.completed";
pub struct ProbeCompletedMethod;
impl Method for ProbeCompletedMethod {
    type Params = CapabilityCompleted;
    type Result = ();
    const NAME: &'static str = PROBE_COMPLETED;
    const NOTIFICATION: bool = true;
}
/// Candidate: Settled by device enumeration and capability measurements.
pub const GPU_FALLBACK: &str = "gpu.fallback";
pub struct GpuFallbackMethod;
impl Method for GpuFallbackMethod {
    type Params = GpuFallback;
    type Result = ();
    const NAME: &'static str = GPU_FALLBACK;
    const NOTIFICATION: bool = true;
}
/// Candidate: Settled by device enumeration and capability measurements.
pub const HW_SUBSCRIBE: &str = "hw.subscribe";
pub struct HwSubscribeMethod;
impl Method for HwSubscribeMethod {
    type Params = HwSubscribe;
    type Result = SubscriptionId;
    const NAME: &'static str = HW_SUBSCRIBE;
    const NOTIFICATION: bool = false;
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
pub const HW_UNSUBSCRIBE: &str = "hw.unsubscribe";
pub struct HwUnsubscribeMethod;
impl Method for HwUnsubscribeMethod {
    type Params = SubscriptionId;
    type Result = Empty;
    const NAME: &'static str = HW_UNSUBSCRIBE;
    const NOTIFICATION: bool = false;
}
/// Candidate: Settled by device enumeration and capability measurements.
pub const HW_USAGE: &str = "hw.usage";
pub struct HwUsageMethod;
impl Method for HwUsageMethod {
    type Params = HwUsage;
    type Result = ();
    const NAME: &'static str = HW_USAGE;
    const NOTIFICATION: bool = true;
}
pub const METHOD_TABLE: &[(&str, &str, Option<&str>)] = &[
    (SESSION_HELLO, "Hello", Some("HelloResult")),
    (TASK_UPDATED, "TaskUpdated", None),
    (TASK_CANCEL, "TaskCancel", Some("TaskCancelResult")),
    (TASK_LIST, "Empty", Some("TaskListResult")),
    (SESSION_STATS, "Empty", Some("SessionStatsResult")),
    (SESSION_HEARTBEAT, "Heartbeat", None),
    (SESSION_SHUTDOWN, "Shutdown", None),
    (SESSION_DONE, "Empty", None),
    (SESSION_PROTOCOL_ERROR, "ProtocolError", None),
    (SESSION_EXPECT_BUSY, "ExpectBusy", None),
    (PROC_STARTED, "ProcStarted", None),
    (PROC_ENDED, "ProcEnded", None),
    (PROC_RESTARTING, "ProcRestarting", None),
    (PROC_START_AGAIN, "ProcStartAgain", Some("Empty")),
    (WORKER_SPAWN, "WorkerSpawn", Some("WorkerSpawnResult")),
    (WORKER_KILL, "WorkerKill", Some("Killed")),
    (APP_PREPARE_QUIT, "PrepareQuit", Some("PrepareQuitResult")),
    (JOB_PROCESSES, "Empty", Some("JobProcesses")),
    (DIAG_JOB_MEMBERS, "Empty", Some("JobMembers")),
    (DIAG_KILL, "DiagKill", Some("Killed")),
    (DIAG_INJECT, "DiagInject", Some("Armed")),
    (DIAG_CLOCK_MAPPING, "Empty", Some("ClockMapping")),
    (DIAG_CLOCK_CHANNEL, "DiagClockChannel", Some("Empty")),
    (TRANSPORT_STOP_ALL, "StopAll", Some("Stopped")),
    (CLOCK_DESCRIBE, "Empty", Some("ClockDescription")),
    (DOC_GET_SNAPSHOT, "Empty", Some("DocSnapshot")),
    (DOC_GET_RANGE, "DocRange", Some("DocRangeResult")),
    (DOC_APPLY, "DocApply", Some("DocApplied")),
    (DOC_CHANGED, "DocChanged", None),
    (DOC_RECOVER, "DocRecover", Some("Revision")),
    (DOC_NEW_TEST_PROJECT, "TestProject", Some("Revision")),
    (SETTINGS_GET, "SettingsGet", Some("SettingsResult")),
    (SETTINGS_SET, "SettingsSet", Some("Empty")),
    (SETTINGS_CHANGED, "SettingsChanged", None),
    (LOG_SOURCES, "Empty", Some("LogSources")),
    (LOG_READ, "LogRead", Some("LogReadResult")),
    (ENGINE_STATUS, "EngineStatus", None),
    (ENGINE_START_AGAIN, "Empty", Some("Empty")),
    (RENDER_PHRASE_STATE, "PhraseState", None),
    (PRODUCT_READY, "ProductReady", None),
    (SHELL_QPC_SYNC, "Empty", Some("QpcSync")),
    (SHELL_OPEN_WINDOW, "WindowOpen", Some("WindowOpened")),
    (SHELL_CORE_LINK, "CoreLink", None),
    (SHELL_WINDOW_LOST, "WindowLost", None),
    (SHELL_READY, "Empty", None),
    (SHELL_WINDOWS, "ShellWindows", None),
    (SHELL_WINDOWS_BEFORE, "Empty", Some("ShellWindows")),
    (SHELL_PIN_CHECK, "PinCheck", None),
    (SHELL_REFUSED, "ErrorParams", None),
    (SHELL_RENDERER_GONE, "RendererGone", None),
    (SHELL_UI_AUDIO_EMITTED, "UiAudioEmitted", None),
    (REPORT_SHOW, "ReportShow", None),
    (REPORT_HIDE, "Empty", None),
    (REPORT_PRESSED, "ReportPressed", None),
    (
        APP_QUIT_REQUESTED,
        "QuitRequested",
        Some("TaskCancelResult"),
    ),
    (
        TRANSPORT_COMMAND,
        "TransportCommand",
        Some("TransportResult"),
    ),
    (TRANSPORT_STATE_CHANGED, "TransportChanged", None),
    (TRANSPORT_POSITION, "TransportPosition", None),
    (ENGINE_LOAD_PROJECT, "LoadProject", Some("Epoch")),
    (ENGINE_APPLY_EDITS, "ApplyEdits", Some("AppliedAtBlock")),
    (ENGINE_DESCRIBE, "Empty", Some("EngineDescription")),
    (ENGINE_COUNTERS, "Empty", Some("Counters")),
    (ENGINE_GLITCHES, "Counters", None),
    (ENGINE_GLITCH_EVENTS, "GlitchEvents", None),
    (AUDITION_START, "AuditionStart", Some("Started")),
    (AUDITION_KEEP_ALIVE, "Owner", None),
    (AUDITION_STOP, "VoiceOwner", None),
    (PREVIEW_START, "PreviewStart", None),
    (PREVIEW_STOP, "Owner", None),
    (EXPORT_START, "ExportStart", Some("TaskId")),
    (EXPORT_RUN, "ExportRun", Some("TaskCancelResult")),
    (EXPORT_PROGRESS, "ExportProgress", None),
    (EXPORT_FINISHED, "ExportFinished", None),
    (DEVICE_LIST, "Empty", Some("DeviceList")),
    (DEVICE_SELECT, "DeviceSelect", Some("Empty")),
    (DEVICE_CHANGED, "DeviceChanged", None),
    (PEAKS_REQUEST, "PathParams", Some("TaskId")),
    (PEAKS_READY, "PeaksReady", None),
    (IMPORT_START, "ImportStart", Some("TaskCancelResult")),
    (IMPORT_FINISHED, "ImportFinished", None),
    (PROBE_ENUMERATE, "Empty", Some("ProbeReport")),
    (PROBE_MEASURE, "ProbeMeasure", Some("TaskId")),
    (PROBE_COMPLETED, "CapabilityCompleted", None),
    (GPU_FALLBACK, "GpuFallback", None),
    (HW_SUBSCRIBE, "HwSubscribe", Some("SubscriptionId")),
    (HW_UNSUBSCRIBE, "SubscriptionId", Some("Empty")),
    (HW_USAGE, "HwUsage", None),
];
pub fn lookup(name: &str) -> Option<(&'static str, Option<&'static str>)> {
    METHOD_TABLE
        .iter()
        .find(|x| x.0 == name)
        .map(|x| (x.1, x.2))
}
