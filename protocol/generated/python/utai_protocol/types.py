# Generated from protocol/schema/protocol.json by tools/ci/gen_protocol.py. DO NOT EDIT BY HAND.
# SPDX-License-Identifier: MIT OR Apache-2.0
from __future__ import annotations
from typing import Literal, NotRequired, TypedDict
type JsonValue = None | bool | int | float | str | list[JsonValue] | dict[str, JsonValue]
class ProtocolVersion(TypedDict):
    major: int
    minor: int
Role = Literal['guardian', 'core', 'audio', 'shell', 'report', 'probe', 'worker', 'test'] | str
# Candidate: Settled by compatibility and byte-accounting conformance measurements.
class Hello(TypedDict):
    protocol: ProtocolVersion
    role: Role
    instance: str
    pid: int
    processStartTime: str
    buildId: str
    capabilities: list[str]
    maxMessageBytes: int
    qpcFrequency: int
class ErrorObject(TypedDict):
    code: str
    params: dict[str, JsonValue]
    englishDetail: str
TaskKind = Literal['export', 'capability', 'peaks', 'testRender', 'import']
TaskState = Literal['running', 'completed', 'failed', 'cancelled', 'lost']
ProgressUnit = Literal['frames', 'steps']
class Progress(TypedDict):
    done: int
    total: NotRequired[int]
    unit: ProgressUnit
class WorkerDiagnostic(TypedDict):
    role: Role
    pid: int
    exitCode: NotRequired[str]
    exitCodeName: NotRequired[str]
    endClass: NotRequired[EndClass]
    lastLogLines: list[str]
    dumpPath: NotRequired[str]
    noDumpReason: NotRequired[DumpAbsence]
class Task(TypedDict):
    taskId: str
    kind: TaskKind
    state: TaskState
    progress: Progress
    startedAt: str
    endedAt: NotRequired[str]
    error: NotRequired[ErrorObject]
    diagnostic: NotRequired[WorkerDiagnostic]
class TaskUpdated(TypedDict):
    task: Task
class TaskCancel(TypedDict):
    taskId: str
class TaskCancelResult(TypedDict):
    accepted: bool
class Empty(TypedDict):
    pass
# Candidate: The draft omits the list result; use a tasks array pending task service integration.
class TaskListResult(TypedDict):
    tasks: list[Task]
class MethodStats(TypedDict):
    msgsIn: int
    bytesIn: int
    msgsOut: int
    bytesOut: int
    maxBytes: int
# Candidate: Settled by compatibility and byte-accounting conformance measurements.
class SessionStatsResult(TypedDict):
    sinceQpc: int
    byMethod: dict[str, MethodStats]
# Candidate: Settled by compatibility and byte-accounting conformance measurements.
class HelloResult(TypedDict):
    protocol: ProtocolVersion
    role: Role
    instance: str
    pid: int
    processStartTime: str
    buildId: str
    capabilities: list[str]
    maxMessageBytes: int
    qpcFrequency: int
    # Candidate: 128 random bits encoded as 32 lowercase hexadecimal characters.
    runId: str
class Busy(TypedDict):
    reason: str
    untilQpc: int
class Heartbeat(TypedDict):
    seq: int
    sentQpc: int
    busy: NotRequired[Busy]
class Shutdown(TypedDict):
    reason: str
    deadlineMs: int
# Candidate: Settled by oversized-message recovery measurements.
class ProtocolError(TypedDict):
    error: ErrorObject
# Candidate: Settled by process supervision and restart measurements.
class ExpectBusy(TypedDict):
    reason: str
    expectedMs: int
class ProcStarted(TypedDict):
    role: Role
    instance: str
    pid: int
    processStartTime: str
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
class ProcEnded(TypedDict):
    role: Role
    instance: str
    pid: NotRequired[int]
    exitCode: NotRequired[str]
    exitCodeName: NotRequired[str]
    endClass: NotRequired[EndClass]
    dumpPath: NotRequired[str]
    noDumpReason: NotRequired[DumpAbsence]
    stdioLogPath: NotRequired[str]
    lastLogLines: list[str]
    taskId: NotRequired[str]
    error: NotRequired[ErrorObject]
# Candidate: The six end classes of ADR-0028 item 1; errorExit is an exit code that is neither 0 nor a crash. Wire labels are settled by exit-classification measurements.
EndClass = Literal['cleanExit', 'pythonError', 'nativeCrash', 'hang', 'silentExit', 'errorExit']
# Candidate: Settled by process supervision and restart measurements.
Lifecycle = Literal['Spawned', 'InJob', 'Running', 'Ready', 'ShuttingDown', 'Ended']
# Candidate: Settled by process supervision and restart measurements.
class ProcRestarting(TypedDict):
    role: Role
    instance: str
    attempt: int
    budgetRemaining: int
    backoffMs: int
# Candidate: Settled by process supervision and restart measurements.
class ProcStartAgain(TypedDict):
    instance: str
# Candidate: Settled by process supervision and restart measurements.
class WorkerSpawn(TypedDict):
    kind: Role
    lane: NotRequired[Lane]
    args: list[str]
    env: dict[str, str]
    nestedJob: bool
class WorkerSpawnResult(TypedDict):
    pid: int
    processStartTime: str
    pipeName: str
class WorkerKill(TypedDict):
    pid: int
    processStartTime: str
    reason: str
class Killed(TypedDict):
    killed: bool
QuitReason = Literal['userQuit', 'update']
class PrepareQuit(TypedDict):
    reason: QuitReason
    deadlineMs: int
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
class PrepareQuitResult(TypedDict):
    journalFlushed: bool
    runningTasks: list[Task]
class ProcessIdentity(TypedDict):
    pid: int
    processStartTime: str
    role: Role
# Candidate: Settled by device enumeration and capability measurements.
class JobProcesses(TypedDict):
    processes: list[ProcessIdentity]
class JobMember(TypedDict):
    pid: int
    processStartTime: str
    inOurJob: bool
    inAnyJob: bool
    imageName: NotRequired[str]
    privateBytes: NotRequired[int]
    errors: list[ErrorObject]
class JobMemberSkip(TypedDict):
    pid: int
    error: ErrorObject
# Candidate: Includes per-member query errors and skipped identities; settled by process supervision and sampling measurements.
class JobMembers(TypedDict):
    members: list[JobMember]
    skipped: list[JobMemberSkip]
class DiagKill(TypedDict):
    pid: int
    processStartTime: str
    exitCode: NotRequired[str]
Fault = Literal['accessViolation', 'fastFail']
# Candidate: Command-line test modes are settled by crash and supervision experiments.
TestChildMode = Literal['accessViolation', 'fastFail', 'abort', 'heapCorruption', 'stackOverflow', 'purecall', 'cppException', 'missingDll', 'busyLoop', 'holdLock', 'longNativeCall', 'floodStdout', 'spawnGrandchild', 'clockWriter']
class DiagInject(TypedDict):
    fault: Fault
# Candidate: Settled by the measurement of the clock paths.
class ClockMapping(TypedDict):
    handle: str
    writerPid: int
# Candidate: Settled by the measurement of the clock paths.
class DiagClockChannel(TypedDict):
    channel: str
class Armed(TypedDict):
    armed: bool
class StopAll(TypedDict):
    stops: int
class Stopped(TypedDict):
    stopped: bool
# Candidate: Settled by the two shell prototypes and window isolation measurements.
class ClockDescription(TypedDict):
    layoutVersion: int
    recordBytes: int
    sectionName: str
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
class DocSnapshot(TypedDict):
    revision: int
    tracks: list[TrackSummary]
    setAside: NotRequired[DocSetAside]
# Candidate: damaged: a part of the file cannot be read, and the document lacks the changes from there on. altered: the file was not as core had written it, and the document lacks nothing. replaced: another document was in the place of the file, and that one is the document now; keptAs has the one from before. before and new: the user chose it with doc.recover; keptAs has all that there was. Settled by the first page of the product that opens a document.
DocSetAsideReason = Literal['damaged', 'altered', 'replaced', 'before', 'new']
# Candidate: A file whose content is not the document, the name under which it was kept, and the reason in English. Settled by the first page of the product that opens a document.
class DocSetAside(TypedDict):
    reason: DocSetAsideReason
    path: str
    keptAs: NotRequired[str]
    detail: str
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
class TrackSummary(TypedDict):
    trackId: str
    name: str
RangeKind = Literal['notes', 'pitch']
class DocRange(TypedDict):
    trackId: str
    kind: RangeKind
    tickStart: int
    tickEnd: int
    cursor: NotRequired[str]
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
class DocItem(TypedDict):
    id: str
    tick: int
    lengthTicks: NotRequired[int]
    value: NotRequired[float]
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
class DocRangeResult(TypedDict):
    items: list[DocItem]
    nextCursor: NotRequired[str]
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
class DocCommand(TypedDict):
    op: str
    targetId: NotRequired[str]
    fields: dict[str, JsonValue]
class DocApply(TypedDict):
    clientSeq: int
    command: DocCommand
# Candidate: committed is always true: core answers once the command is recorded as ADR-0007 item 10a says. Whether the field is needed beside revision is settled by the first page that sends commands.
class DocApplied(TypedDict):
    revision: int
    committed: bool
class DocChanged(TypedDict):
    revision: int
    changes: NotRequired[list[DocCommand]]
    refetch: NotRequired[bool]
# Candidate: again: core opens the file once more. before: core leaves out the record at which it ended while it opened the file, or the last one if it ended after that, with all that follows (a record can hold several changes), and keeps the file with all of it under another name; only if JOURNAL_NOT_REPLAYED has the parameter before with true. new: core keeps the file under another name and goes on with an empty document. Settled by the first page of the product that opens a document.
DocRecoverChoice = Literal['again', 'before', 'new']
# Candidate: The choice of the user while there is no document. Settled by the first page of the product that opens a document.
class DocRecover(TypedDict):
    choice: DocRecoverChoice
TestTemplate = Literal['notes5000', 'clickTrack', 'wavPlayback', 'stems32', 'stems1GB']
class TestProject(TypedDict):
    template: TestTemplate
    seed: int
    params: dict[str, JsonValue]
class Revision(TypedDict):
    revision: int
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
class SettingsGet(TypedDict):
    key: NotRequired[str]
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
class SettingsSet(TypedDict):
    key: str
    value: JsonValue
# Candidate: One setting as the file now has it. Settled by the first settings page.
class SettingsChanged(TypedDict):
    key: str
    value: JsonValue
# Candidate: A settings file whose content was bad, the name under which it was kept, and the reason in English, without a value of the user. Settled by the first settings page.
class SettingsSetAside(TypedDict):
    path: str
    keptAs: str
    detail: str
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
class SettingsResult(TypedDict):
    values: dict[str, JsonValue]
    setAside: NotRequired[SettingsSetAside]
# Candidate: A chain of JSON events, or of the captured text of a child. Settled by a run of the log test page in both shells.
LogKind = Literal['events', 'text']
# Candidate: One chain of log files. Settled by a run of the log test page in both shells.
class LogSource(TypedDict):
    source: str
    instance: str
    run: str
    kind: LogKind
    files: int
    bytes: int
    modified: NotRequired[str]
# Candidate: The log folder and its chains. Settled by a run of the log test page in both shells.
class LogSources(TypedDict):
    folder: str
    run: str
    sources: list[LogSource]
    omitted: int
# Candidate: A page of one log file, forwards or backwards; not both offsets. Settled by a run of the log test page in both shells.
class LogRead(TypedDict):
    source: str
    fromOffset: NotRequired[int]
    beforeOffset: NotRequired[int]
    maxBytes: int
# Candidate: Settled by a run of the log test page in both shells.
class LogReadResult(TypedDict):
    startOffset: int
    lines: list[str]
    nextOffset: int
    eof: bool
    unfinishedBytes: int
    previous: NotRequired[str]
    next: NotRequired[str]
EngineState = Literal['running', 'restarting', 'down']
class EngineStatus(TypedDict):
    state: EngineState
    epoch: NotRequired[int]
    error: NotRequired[ErrorObject]
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
class PhraseState(TypedDict):
    phraseId: str
    state: TaskState
    error: NotRequired[ErrorObject]
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
class ProductReady(TypedDict):
    phraseId: str
    contentHash: str
    path: str
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
class QpcSync(TypedDict):
    qpc: int
    qpcFrequency: int
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
class WindowOpen(TypedDict):
    kind: str
    params: dict[str, JsonValue]
# Candidate: Settled by the two shell prototypes and window isolation measurements.
class WindowOpened(TypedDict):
    windowId: str
    ownerToken: str
ShellEngine = Literal['webview2', 'electron']
Hive = Literal['HKLM', 'HKCU']
PolicyEffect = Literal['runtimeFolder', 'userDataFolder', 'browserArgs', 'none']
# Candidate: Settled by the two shell prototypes and window isolation measurements.
class Policy(TypedDict):
    hive: Hive
    name: str
    value: JsonValue
    affects: PolicyEffect
# Candidate: Settled by the two shell prototypes and window isolation measurements.
class PinCheck(TypedDict):
    engine: ShellEngine
    loadedVersion: str
    bundledVersion: str
    loadedModulePaths: NotRequired[list[str]]
    crashDumpFolder: str
    userDataFolder: str
    expectedUserDataFolder: str
    policies: list[Policy]
    ok: bool
    error: NotRequired[ErrorObject]
class ErrorParams(TypedDict):
    error: ErrorObject
RendererAction = Literal['reload', 'recreate', 'none']
class RendererGone(TypedDict):
    windowId: str
    kind: str
    reason: NotRequired[str]
    pid: NotRequired[int]
    exitCode: NotRequired[str]
    action: RendererAction
    serviceName: NotRequired[str]
    name: NotRequired[str]
# Candidate: A shell that has had no connection to core yet says starting; one that has lost it, or that the guardian has told that core stays off, says away. Settled by supervision and recovery experiments.
CoreLinkState = Literal['starting', 'up', 'away']
# Candidate: The error is the last cause for which there is no connection, or that of core's proc.ended once core stays off. Settled by supervision and recovery experiments.
class CoreLink(TypedDict):
    state: CoreLinkState
    error: NotRequired[ErrorObject]
# Candidate: Settled by supervision and recovery experiments.
class WindowLost(TypedDict):
    windowId: str
    error: ErrorObject
# Candidate: In pixels of the whole desktop. Settled by process supervision and restart measurements.
class WindowPlace(TypedDict):
    x: int
    y: int
    width: int
    height: int
    maximized: bool
# Candidate: Settled by process supervision and restart measurements.
class ShellWindowState(TypedDict):
    number: int
    kind: str
    params: dict[str, JsonValue]
    place: NotRequired[WindowPlace]
# Candidate: Settled by process supervision and restart measurements.
class ShellWindows(TypedDict):
    windows: list[ShellWindowState]
    next: int
# Candidate: Use the shared error object with the UI audio invariant code; settled by shell invariant tests.
class UiAudioEmitted(TypedDict):
    windowId: str
    error: ErrorObject
class QuitRequested(TypedDict):
    source: str
# Candidate: What the report window tells about the interface (docs/dev/report-window.md). Settled by process supervision and restart measurements.
ReportState = Literal['away', 'hung', 'slow', 'closed', 'keepsClosing', 'off', 'refused', 'ending']
# Candidate: How far a Stop of the playback from the report window is. none: it cannot be asked for. Settled by process supervision and restart measurements.
ReportStop = Literal['none', 'offered', 'asked', 'stopped', 'failed']
# Candidate: Settled by process supervision and restart measurements.
class ReportShow(TypedDict):
    number: int
    state: ReportState
    stop: ReportStop
    tryAgain: bool
    goesOn: bool
    audioRuns: bool
    error: NotRequired[ErrorObject]
    restarts: NotRequired[int]
    minutes: NotRequired[int]
    starts: NotRequired[int]
    place: NotRequired[WindowPlace]
# Candidate: close is the close box of the window in a state that stays until the user does something. Settled by process supervision and restart measurements.
ReportButton = Literal['stop', 'tryAgain', 'exit', 'close']
# Candidate: Settled by process supervision and restart measurements.
class ReportPressed(TypedDict):
    number: int
    button: ReportButton
TransportState = Literal['stopped', 'playing', 'paused', 'held']
TransportOp = Literal['play', 'pause', 'stop', 'seek', 'setLoop']
class FrameRange(TypedDict):
    startFrame: int
    endFrame: int
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
class Loop(TypedDict):
    enabled: bool
    startFrame: int
    endFrame: int
class Hold(TypedDict):
    error: ErrorObject
    progress: NotRequired[Progress]
class TransportChanged(TypedDict):
    seq: int
    state: TransportState
    frame: int
    epoch: int
    hold: NotRequired[Hold]
    stops: int
# Candidate: Settled by the audio engine prototype and recovery measurements.
class TransportPosition(TypedDict):
    epoch: int
    frame: int
class TransportCommand(TypedDict):
    seq: int
    op: TransportOp
    frame: NotRequired[int]
    loop: NotRequired[Loop]
    stops: NotRequired[int]
class TransportResult(TypedDict):
    seq: int
    accepted: bool
    state: TransportState
class Clip(TypedDict):
    clipId: str
    sourcePath: str
    sourceStartFrame: int
    timelineStartFrame: int
    lengthFrames: int
    gainDb: float
    fadeInFrames: int
    fadeOutFrames: int
class Track(TypedDict):
    trackId: str
    gainDb: float
    pan: float
    mute: bool
    clips: list[Clip]
# Candidate: Buses, sends and inserts are reserved empty arrays in this contract revision.
class ReservedGraphNode(TypedDict):
    id: str
class Graph(TypedDict):
    tracks: list[Track]
    buses: list[ReservedGraphNode]
    sends: list[ReservedGraphNode]
    inserts: list[ReservedGraphNode]
class Tempo(TypedDict):
    tick: int
    bpm: float
class Meter(TypedDict):
    bar: int
    num: int
    den: int
class Metronome(TypedDict):
    enabled: bool
    includeInExport: bool
class LoadProject(TypedDict):
    revision: int
    sampleRateHz: int
    tempoMap: list[Tempo]
    meterMap: list[Meter]
    graph: Graph
    metronome: Metronome
class Epoch(TypedDict):
    epoch: int
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
class ApplyEdits(TypedDict):
    revision: int
    edits: list[DocCommand]
class AppliedAtBlock(TypedDict):
    appliedAtBlock: int
class ExportProgress(TypedDict):
    taskId: str
    renderedFrames: int
    totalFrames: int
class CallbackUs(TypedDict):
    p50: float
    p99: float
    max: float
class Counters(TypedDict):
    underruns: int
    starvation: int
    clockDiscontinuities: int
    rebuildsByReason: dict[str, int]
    poolBytes: int
    readAheadFillFrames: int
    callbackUs: CallbackUs
class EngineDescription(TypedDict):
    epoch: int
    loadedRevision: int
    transport: TransportChanged
    exports: list[ExportState]
    counters: Counters
GlitchKind = Literal['underrun', 'starvation', 'clockDiscontinuity', 'rebuild', 'deviceStall', 'sessionMuted', 'volumeZero', 'ducked', 'redirected', 'btHandsFree', 'hold']
# Candidate: Settled by the audio engine prototype and recovery measurements.
class GlitchEvent(TypedDict):
    seq: int
    kind: GlitchKind
    code: str
    timelineFrame: int
    epoch: int
    qpc: int
    count: int
    endpointId: NotRequired[str]
    hresult: NotRequired[str]
# Candidate: Settled by the audio engine prototype and recovery measurements.
class GlitchEvents(TypedDict):
    events: list[GlitchEvent]
    dropped: int
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
class AuditionSource(TypedDict):
    path: str
    startFrame: NotRequired[int]
# Candidate: Settled by the audio engine prototype and recovery measurements.
class AuditionStart(TypedDict):
    ownerToken: str
    voiceId: str
    source: AuditionSource
    keepAliveTimeoutMs: int
class Started(TypedDict):
    started: bool
class Owner(TypedDict):
    ownerToken: str
class VoiceOwner(TypedDict):
    ownerToken: str
    voiceId: str
class PreviewStart(TypedDict):
    ownerToken: str
    path: str
    startFrame: int
ExportFormat = Literal['wav', 'rf64', 'w64']
SampleFormat = Literal['int', 'float']
class ExportStart(TypedDict):
    outputPath: str
    format: ExportFormat
    bitDepth: int
    sampleFormat: SampleFormat
    rangeFrames: NotRequired[FrameRange]
    includeMetronome: bool
class TaskId(TypedDict):
    taskId: str
class ExportRun(TypedDict):
    taskId: str
    revision: int
    outputPath: str
    tempPath: str
    format: ExportFormat
    bitDepth: int
    sampleFormat: SampleFormat
    rangeFrames: FrameRange
    includeMetronome: bool
    startedAt: str
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
Outcome = Literal['completed', 'failed', 'cancelled', 'lost']
class ExportFinished(TypedDict):
    taskId: str
    outcome: Outcome
    error: NotRequired[ErrorObject]
class ExportState(TypedDict):
    run: ExportRun
    renderedFrames: int
    finished: NotRequired[ExportFinished]
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
class MixFormat(TypedDict):
    sampleRateHz: int
    channels: int
    bitDepth: int
    sampleFormat: SampleFormat
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
class Endpoint(TypedDict):
    endpointId: str
    friendlyName: str
    mixFormat: MixFormat
    bluetooth: bool
    isDefault: bool
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
class DeviceList(TypedDict):
    endpoints: list[Endpoint]
DeviceMode = Literal['systemDefault', 'specific']
class DeviceSelect(TypedDict):
    mode: DeviceMode
    endpointId: NotRequired[str]
class DeviceChanged(TypedDict):
    error: ErrorObject
    endpointId: NotRequired[str]
    newDefaultName: NotRequired[str]
class PathParams(TypedDict):
    path: str
class PeaksReady(TypedDict):
    contentHash: str
    tileKind: str
# Candidate: Settled by import and intermediate-file measurements.
class ImportStart(TypedDict):
    taskId: str
    sourcePath: str
    intermediatePath: str
# Candidate: Settled by import and intermediate-file measurements; trim is a frame range.
class ImportFinished(TypedDict):
    taskId: str
    outcome: Outcome
    sampleRateHz: int
    trimFrames: FrameRange
    error: NotRequired[ErrorObject]
DumpTrigger = Literal['crashHandler', 'panicHook', 'hangWatchdog']
# Candidate: The reasons are settled by crashing every process in every way that the dumps have to cover. interrupted also stands for the dump of a hang that was stopped: by its limit, by the end of the process, or for a process that asked for its own dump; noDumpDetail tells which.
DumpAbsence = Literal['noChannel', 'notRequested', 'refused', 'interrupted', 'writeFailed', 'notStarted']
# Candidate: An absent field is not known. Settled by crash-dump size and retention measurements.
class DumpMetadata(TypedDict):
    role: Role
    instance: NotRequired[str]
    pid: int
    processStartTime: NotRequired[str]
    exitCode: NotRequired[str]
    exitCodeName: NotRequired[str]
    endClass: NotRequired[EndClass]
    exceptionCode: NotRequired[str]
    trigger: NotRequired[DumpTrigger]
    panicMessage: NotRequired[str]
    logTail: list[str]
    dumpFile: NotRequired[str]
    dumpBytes: NotRequired[int]
    noDumpReason: NotRequired[DumpAbsence]
    noDumpDetail: NotRequired[str]
# Candidate: Numeric backoff arrays are forbidden; use named millisecond steps, settled by supervision measurements.
class RestartPolicy(TypedDict):
    maxRestarts: int
    windowSec: int
    backoff: list[BackoffStep]
class BackoffStep(TypedDict):
    delayMs: int
Lane = Literal['cpu', 'dml', 'cuda13']
Precision = Literal['fp32', 'fp16']
Vendor = Literal['nvidia', 'amd', 'intel', 'other']
class ProbeUnknown(TypedDict):
    unknown: ProbeFailure
class ProbeFailure(TypedDict):
    code: str
    hresult: NotRequired[str]
class BusLocation(TypedDict):
    bus: int
    device: int
    function: int
class VersionValue(TypedDict):
    version: str
class EpVersion(TypedDict):
    name: str
    packageIdVersion: str
class ProbeStringValue(TypedDict):
    value: str
ProbedString = ProbeStringValue | ProbeUnknown
class ProbeBusValue(TypedDict):
    value: BusLocation
ProbedBus = ProbeBusValue | ProbeUnknown
class ProbeVersionValue(TypedDict):
    value: VersionValue
ProbedVersion = ProbeVersionValue | ProbeUnknown
class ProbeEpsValue(TypedDict):
    value: list[EpVersion]
ProbedEps = ProbeEpsValue | ProbeUnknown
class NotProbed(TypedDict):
    notProbed: ProbeFailure
WindowsMlEps = ProbeEpsValue | ProbeUnknown | NotProbed
# Candidate: Settled by device enumeration and capability measurements.
class DeviceEntry(TypedDict):
    key: str
    pciVendorId: str
    pciDeviceId: str
    pciSubsystemId: str
    busLocation: ProbedBus
    arch: str
    vendor: Vendor
    modelName: str
    firstSeenAt: str
    lastSeenAt: str
# Candidate: Settled by device enumeration and capability measurements.
class RuntimeMapping(TypedDict):
    key: str
    luid: str
    dxgiOrdinal: int
    cudaOrdinal: NotRequired[int]
    integrated: bool
    dedicatedVideoMemoryBytes: int
    sharedSystemMemoryBytes: int
    driverVersion: ProbedString
# Candidate: Settled by device enumeration and capability measurements.
class Adapter(TypedDict):
    key: str
    pciVendorId: str
    pciDeviceId: str
    pciSubsystemId: str
    busLocation: ProbedBus
    arch: str
    vendor: Vendor
    modelName: str
    firstSeenAt: str
    lastSeenAt: str
    luid: str
    dxgiOrdinal: int
    cudaOrdinal: NotRequired[int]
    integrated: bool
    dedicatedVideoMemoryBytes: int
    sharedSystemMemoryBytes: int
    driverVersion: ProbedString
SkipReason = Literal['softwareAdapter', 'shadowCopy']
class SkippedAdapter(TypedDict):
    luid: str
    reason: SkipReason
    resolvesTo: NotRequired[str]
# Candidate: Settled by device enumeration and capability measurements.
class ProbeReport(TypedDict):
    schema: str
    runId: str
    probedAt: str
    osBuild: str
    adapters: list[Adapter]
    skipped: list[SkippedAdapter]
    directMlDll: ProbedVersion
    windowsMlEps: WindowsMlEps
    vcRuntime: ProbedString
# Candidate: Settled by device enumeration and capability measurements.
class CapabilityKey(TypedDict):
    deviceKey: str
    lane: Lane
    modelHash: str
    precision: Precision
Verdict = Literal['supported', 'unsupported', 'failed']
class TierResult(TypedDict):
    nonFinite: int
    ok: bool
class CapabilityTiers(TypedDict):
    zero: TierResult
    tiny: TierResult
# Candidate: Settled by device enumeration and capability measurements.
class RuntimeVersions(TypedDict):
    driver: str
    ort: str
    ortApi: int
    directMl: NotRequired[str]
    ep: NotRequired[str]
class ProbeEnd(TypedDict):
    exitCode: str
    endClass: EndClass
# Candidate: Settled by device enumeration and capability measurements.
class CapabilityResult(TypedDict):
    key: CapabilityKey
    verdict: Verdict
    reason: ErrorObject
    tiers: CapabilityTiers
    deviceUsed: str
    laneUsed: Lane
    versions: RuntimeVersions
    measuredAt: str
    durationMs: int
    probeEnd: NotRequired[ProbeEnd]
# Candidate: Settled by device enumeration and capability measurements.
class ProbeMeasure(TypedDict):
    key: CapabilityKey
    modelPath: str
    tiers: list[TierName]
TierName = Literal['zero', 'tiny']
# Candidate: Settled by device enumeration and capability measurements.
class GpuFallback(TypedDict):
    requested: CapabilityKey
    used: CapabilityKey
    because: ErrorObject
# Candidate: The draft omits this shape; this minimal definition is settled by service integration.
class CapabilityCompleted(TypedDict):
    taskId: str
    result: CapabilityResult
UsageScope = Literal['all', 'statusBar']
# Candidate: Settled by hardware sampling and visible-window measurements.
class HwSubscribe(TypedDict):
    windowId: str
    cadenceMs: int
    scope: UsageScope
class SubscriptionId(TypedDict):
    subscriptionId: str
# Candidate: Unavailable nullable draft values use omitted optional fields under the common wire rule.
class UsageLoad(TypedDict):
    totalPct: float
    appPct: NotRequired[float]
    otherPct: NotRequired[float]
    busiestEngine: NotRequired[str]
# Candidate: Unavailable nullable draft values use omitted optional fields under the common wire rule.
class UsageMemory(TypedDict):
    usedBytes: int
    totalBytes: int
    appBytes: NotRequired[int]
    shared: bool
    sharedLimitBytes: NotRequired[int]
# Candidate: Settled by device enumeration and capability measurements.
class UsageDevice(TypedDict):
    device: str
    shortName: str
    load: UsageLoad
    memory: UsageMemory
    unavailable: NotRequired[ErrorObject]
# Candidate: Settled by device enumeration and capability measurements.
class HwUsage(TypedDict):
    sampledAtQpc: int
    windowMs: int
    devices: list[UsageDevice]
class ClockReaderStats(TypedDict):
    reads: int
    retries: int
    badSequence: int
    badChecksum: int
    kept: int
    lastGoodAgeMs: float
class QpcMapping(TypedDict):
    offsetQpc: int
    rttUs: float
