// Generated from protocol/schema/protocol.json by tools/ci/gen_protocol.py. DO NOT EDIT BY HAND.
// SPDX-License-Identifier: MIT OR Apache-2.0
export type JsonValue = null | boolean | number | string | JsonValue[] | {[key:string]: JsonValue};
export interface ProtocolVersion {
  major: number;
  minor: number;
}
export type Role = "guardian" | "core" | "audio" | "shell" | "report" | "probe" | "worker" | "test" | (string & {});
// Candidate: Settled by compatibility and byte-accounting conformance measurements.
export interface Hello {
  protocol: ProtocolVersion;
  role: Role;
  instance: string;
  pid: number;
  processStartTime: string;
  buildId: string;
  capabilities: Array<string>;
  maxMessageBytes: number;
  qpcFrequency: number;
}
export interface ErrorObject {
  code: string;
  params: Record<string, JsonValue>;
  englishDetail: string;
}
export type TaskKind = "export" | "capability" | "peaks" | "testRender" | "import";
export type TaskState = "running" | "completed" | "failed" | "cancelled" | "lost";
export type ProgressUnit = "frames" | "steps";
export interface Progress {
  done: number;
  total?: number;
  unit: ProgressUnit;
}
export interface WorkerDiagnostic {
  role: Role;
  pid: number;
  exitCode?: string;
  exitCodeName?: string;
  endClass?: EndClass;
  lastLogLines: Array<string>;
  dumpPath?: string;
  noDumpReason?: DumpAbsence;
}
export interface Task {
  taskId: string;
  kind: TaskKind;
  state: TaskState;
  progress: Progress;
  startedAt: string;
  endedAt?: string;
  error?: ErrorObject;
  diagnostic?: WorkerDiagnostic;
}
export interface TaskUpdated {
  task: Task;
}
export interface TaskCancel {
  taskId: string;
}
export interface TaskCancelResult {
  accepted: boolean;
}
export interface Empty {
}
// Candidate: The draft omits the list result; use a tasks array pending task service integration.
export interface TaskListResult {
  tasks: Array<Task>;
}
export interface MethodStats {
  msgsIn: number;
  bytesIn: number;
  msgsOut: number;
  bytesOut: number;
  maxBytes: number;
}
// Candidate: Settled by compatibility and byte-accounting conformance measurements.
export interface SessionStatsResult {
  sinceQpc: number;
  byMethod: Record<string, MethodStats>;
}
// Candidate: Settled by compatibility and byte-accounting conformance measurements.
export interface HelloResult {
  protocol: ProtocolVersion;
  role: Role;
  instance: string;
  pid: number;
  processStartTime: string;
  buildId: string;
  capabilities: Array<string>;
  maxMessageBytes: number;
  qpcFrequency: number;
  // Candidate: 128 random bits encoded as 32 lowercase hexadecimal characters.
  runId: string;
}
export interface Busy {
  reason: string;
  untilQpc: number;
}
export interface Heartbeat {
  seq: number;
  sentQpc: number;
  busy?: Busy;
}
export interface Shutdown {
  reason: string;
  deadlineMs: number;
}
// Candidate: Settled by oversized-message recovery measurements.
export interface ProtocolError {
  error: ErrorObject;
}
// Candidate: Settled by process supervision and restart measurements.
export interface ExpectBusy {
  reason: string;
  expectedMs: number;
}
export interface ProcStarted {
  role: Role;
  instance: string;
  pid: number;
  processStartTime: string;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export interface ProcEnded {
  role: Role;
  instance: string;
  pid?: number;
  exitCode?: string;
  exitCodeName?: string;
  endClass?: EndClass;
  dumpPath?: string;
  noDumpReason?: DumpAbsence;
  stdioLogPath?: string;
  lastLogLines: Array<string>;
  taskId?: string;
  error?: ErrorObject;
}
// Candidate: The six end classes of ADR-0028 item 1; errorExit is an exit code that is neither 0 nor a crash. Wire labels are settled by exit-classification measurements.
export type EndClass = "cleanExit" | "pythonError" | "nativeCrash" | "hang" | "silentExit" | "errorExit";
// Candidate: Settled by process supervision and restart measurements.
export type Lifecycle = "Spawned" | "InJob" | "Running" | "Ready" | "ShuttingDown" | "Ended";
// Candidate: Settled by process supervision and restart measurements.
export interface ProcRestarting {
  role: Role;
  instance: string;
  attempt: number;
  budgetRemaining: number;
  backoffMs: number;
}
// Candidate: Settled by process supervision and restart measurements.
export interface ProcStartAgain {
  instance: string;
}
// Candidate: Settled by process supervision and restart measurements.
export interface WorkerSpawn {
  kind: Role;
  lane?: Lane;
  args: Array<string>;
  env: Record<string, string>;
  nestedJob: boolean;
}
export interface WorkerSpawnResult {
  pid: number;
  processStartTime: string;
  pipeName: string;
}
export interface WorkerKill {
  pid: number;
  processStartTime: string;
  reason: string;
}
export interface Killed {
  killed: boolean;
}
export type QuitReason = "userQuit" | "update";
export interface PrepareQuit {
  reason: QuitReason;
  deadlineMs: number;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export interface PrepareQuitResult {
  journalFlushed: boolean;
  runningTasks: Array<Task>;
}
export interface ProcessIdentity {
  pid: number;
  processStartTime: string;
  role: Role;
}
// Candidate: Settled by device enumeration and capability measurements.
export interface JobProcesses {
  processes: Array<ProcessIdentity>;
}
export interface JobMember {
  pid: number;
  processStartTime: string;
  inOurJob: boolean;
  inAnyJob: boolean;
  imageName?: string;
  privateBytes?: number;
  errors: Array<ErrorObject>;
}
export interface JobMemberSkip {
  pid: number;
  error: ErrorObject;
}
// Candidate: Includes per-member query errors and skipped identities; settled by process supervision and sampling measurements.
export interface JobMembers {
  members: Array<JobMember>;
  skipped: Array<JobMemberSkip>;
}
export interface DiagKill {
  pid: number;
  processStartTime: string;
  exitCode?: string;
}
export type Fault = "accessViolation" | "fastFail";
// Candidate: Command-line test modes are settled by crash and supervision experiments.
export type TestChildMode = "accessViolation" | "fastFail" | "abort" | "heapCorruption" | "stackOverflow" | "purecall" | "cppException" | "missingDll" | "busyLoop" | "holdLock" | "longNativeCall" | "floodStdout" | "spawnGrandchild" | "clockWriter";
export interface DiagInject {
  fault: Fault;
}
// Candidate: Settled by the measurement of the clock paths.
export interface ClockMapping {
  handle: string;
  writerPid: number;
}
// Candidate: Settled by the measurement of the clock paths.
export interface DiagClockChannel {
  channel: string;
}
export interface Armed {
  armed: boolean;
}
export interface StopAll {
  stops: number;
}
export interface Stopped {
  stopped: boolean;
}
// Candidate: Settled by the two shell prototypes and window isolation measurements.
export interface ClockDescription {
  layoutVersion: number;
  recordBytes: number;
  sectionName: string;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export interface DocSnapshot {
  revision: number;
  tracks: Array<TrackSummary>;
  setAside?: DocSetAside;
}
// Candidate: damaged: a part of the file cannot be read, and the document lacks the changes from there on. altered: the file was not as core had written it, and the document lacks nothing. replaced: another document was in the place of the file, and that one is the document now; keptAs has the one from before. before and new: the user chose it with doc.recover; keptAs has all that there was. Settled by the first page of the product that opens a document.
export type DocSetAsideReason = "damaged" | "altered" | "replaced" | "before" | "new";
// Candidate: A file whose content is not the document, the name under which it was kept, and the reason in English. Settled by the first page of the product that opens a document.
export interface DocSetAside {
  reason: DocSetAsideReason;
  path: string;
  keptAs?: string;
  detail: string;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export interface TrackSummary {
  trackId: string;
  name: string;
}
export type RangeKind = "notes" | "pitch";
export interface DocRange {
  trackId: string;
  kind: RangeKind;
  tickStart: number;
  tickEnd: number;
  cursor?: string;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export interface DocItem {
  id: string;
  tick: number;
  lengthTicks?: number;
  value?: number;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export interface DocRangeResult {
  items: Array<DocItem>;
  nextCursor?: string;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export interface DocCommand {
  op: string;
  targetId?: string;
  fields: Record<string, JsonValue>;
}
export interface DocApply {
  clientSeq: number;
  command: DocCommand;
}
// Candidate: committed is always true: core answers once the command is recorded as ADR-0007 item 10a says. Whether the field is needed beside revision is settled by the first page that sends commands.
export interface DocApplied {
  revision: number;
  committed: boolean;
}
export interface DocChanged {
  revision: number;
  changes?: Array<DocCommand>;
  refetch?: boolean;
}
// Candidate: again: core opens the file once more. before: core leaves out the record at which it ended while it opened the file, or the last one if it ended after that, with all that follows (a record can hold several changes), and keeps the file with all of it under another name; only if JOURNAL_NOT_REPLAYED has the parameter before with true. new: core keeps the file under another name and goes on with an empty document. Settled by the first page of the product that opens a document.
export type DocRecoverChoice = "again" | "before" | "new";
// Candidate: The choice of the user while there is no document. Settled by the first page of the product that opens a document.
export interface DocRecover {
  choice: DocRecoverChoice;
}
export type TestTemplate = "notes5000" | "clickTrack" | "wavPlayback" | "stems32" | "stems1GB";
export interface TestProject {
  template: TestTemplate;
  seed: number;
  params: Record<string, JsonValue>;
}
export interface Revision {
  revision: number;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export interface SettingsGet {
  key?: string;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export interface SettingsSet {
  key: string;
  value: JsonValue;
}
// Candidate: One setting as the file now has it. Settled by the first settings page.
export interface SettingsChanged {
  key: string;
  value: JsonValue;
}
// Candidate: A settings file whose content was bad, the name under which it was kept, and the reason in English, without a value of the user. Settled by the first settings page.
export interface SettingsSetAside {
  path: string;
  keptAs: string;
  detail: string;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export interface SettingsResult {
  values: Record<string, JsonValue>;
  setAside?: SettingsSetAside;
}
// Candidate: A chain of JSON events, or of the captured text of a child. Settled by a run of the log test page in both shells.
export type LogKind = "events" | "text";
// Candidate: One chain of log files. Settled by a run of the log test page in both shells.
export interface LogSource {
  source: string;
  instance: string;
  run: string;
  kind: LogKind;
  files: number;
  bytes: number;
  modified?: string;
}
// Candidate: The log folder and its chains. Settled by a run of the log test page in both shells.
export interface LogSources {
  folder: string;
  run: string;
  sources: Array<LogSource>;
  omitted: number;
}
// Candidate: A page of one log file, forwards or backwards; not both offsets. Settled by a run of the log test page in both shells.
export interface LogRead {
  source: string;
  fromOffset?: number;
  beforeOffset?: number;
  maxBytes: number;
}
// Candidate: Settled by a run of the log test page in both shells.
export interface LogReadResult {
  startOffset: number;
  lines: Array<string>;
  nextOffset: number;
  eof: boolean;
  unfinishedBytes: number;
  previous?: string;
  next?: string;
}
export type EngineState = "running" | "restarting" | "down";
export interface EngineStatus {
  state: EngineState;
  epoch?: number;
  error?: ErrorObject;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export interface PhraseState {
  phraseId: string;
  state: TaskState;
  error?: ErrorObject;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export interface ProductReady {
  phraseId: string;
  contentHash: string;
  path: string;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export interface QpcSync {
  qpc: number;
  qpcFrequency: number;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export interface WindowOpen {
  kind: string;
  params: Record<string, JsonValue>;
}
// Candidate: Settled by the two shell prototypes and window isolation measurements.
export interface WindowOpened {
  windowId: string;
  ownerToken: string;
}
export type ShellEngine = "webview2" | "electron";
export type Hive = "HKLM" | "HKCU";
export type PolicyEffect = "runtimeFolder" | "userDataFolder" | "browserArgs" | "none";
// Candidate: Settled by the two shell prototypes and window isolation measurements.
export interface Policy {
  hive: Hive;
  name: string;
  value: JsonValue;
  affects: PolicyEffect;
}
// Candidate: Settled by the two shell prototypes and window isolation measurements.
export interface PinCheck {
  engine: ShellEngine;
  loadedVersion: string;
  bundledVersion: string;
  loadedModulePaths?: Array<string>;
  crashDumpFolder: string;
  userDataFolder: string;
  expectedUserDataFolder: string;
  policies: Array<Policy>;
  ok: boolean;
  error?: ErrorObject;
}
export interface ErrorParams {
  error: ErrorObject;
}
export type RendererAction = "reload" | "recreate" | "none";
export interface RendererGone {
  windowId: string;
  kind: string;
  reason?: string;
  pid?: number;
  exitCode?: string;
  action: RendererAction;
  serviceName?: string;
  name?: string;
}
// Candidate: A shell that has had no connection to core yet says starting; one that has lost it, or that the guardian has told that core stays off, says away. Settled by supervision and recovery experiments.
export type CoreLinkState = "starting" | "up" | "away";
// Candidate: The error is the last cause for which there is no connection, or that of core's proc.ended once core stays off. Settled by supervision and recovery experiments.
export interface CoreLink {
  state: CoreLinkState;
  error?: ErrorObject;
}
// Candidate: Settled by supervision and recovery experiments.
export interface WindowLost {
  windowId: string;
  error: ErrorObject;
}
// Candidate: In pixels of the whole desktop. Settled by process supervision and restart measurements.
export interface WindowPlace {
  x: number;
  y: number;
  width: number;
  height: number;
  maximized: boolean;
}
// Candidate: Settled by process supervision and restart measurements.
export interface ShellWindowState {
  number: number;
  kind: string;
  params: Record<string, JsonValue>;
  place?: WindowPlace;
}
// Candidate: Settled by process supervision and restart measurements.
export interface ShellWindows {
  windows: Array<ShellWindowState>;
  next: number;
}
// Candidate: Use the shared error object with the UI audio invariant code; settled by shell invariant tests.
export interface UiAudioEmitted {
  windowId: string;
  error: ErrorObject;
}
export interface QuitRequested {
  source: string;
}
// Candidate: What the report window tells about the interface (docs/dev/report-window.md). Settled by process supervision and restart measurements.
export type ReportState = "away" | "hung" | "slow" | "closed" | "keepsClosing" | "off" | "refused" | "ending";
// Candidate: How far a Stop of the playback from the report window is. none: it cannot be asked for. Settled by process supervision and restart measurements.
export type ReportStop = "none" | "offered" | "asked" | "stopped" | "failed";
// Candidate: Settled by process supervision and restart measurements.
export interface ReportShow {
  number: number;
  state: ReportState;
  stop: ReportStop;
  tryAgain: boolean;
  goesOn: boolean;
  audioRuns: boolean;
  error?: ErrorObject;
  restarts?: number;
  minutes?: number;
  starts?: number;
  place?: WindowPlace;
}
// Candidate: close is the close box of the window in a state that stays until the user does something. Settled by process supervision and restart measurements.
export type ReportButton = "stop" | "tryAgain" | "exit" | "close";
// Candidate: Settled by process supervision and restart measurements.
export interface ReportPressed {
  number: number;
  button: ReportButton;
}
export type TransportState = "stopped" | "playing" | "paused" | "held";
export type TransportOp = "play" | "pause" | "stop" | "seek" | "setLoop";
export interface FrameRange {
  startFrame: number;
  endFrame: number;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export interface Loop {
  enabled: boolean;
  startFrame: number;
  endFrame: number;
}
export interface Hold {
  error: ErrorObject;
  progress?: Progress;
}
export interface TransportChanged {
  seq: number;
  state: TransportState;
  frame: number;
  epoch: number;
  hold?: Hold;
  stops: number;
}
// Candidate: Settled by the audio engine prototype and recovery measurements.
export interface TransportPosition {
  epoch: number;
  frame: number;
}
export interface TransportCommand {
  seq: number;
  op: TransportOp;
  frame?: number;
  loop?: Loop;
  stops?: number;
}
export interface TransportResult {
  seq: number;
  accepted: boolean;
  state: TransportState;
}
export interface Clip {
  clipId: string;
  sourcePath: string;
  sourceStartFrame: number;
  timelineStartFrame: number;
  lengthFrames: number;
  gainDb: number;
  fadeInFrames: number;
  fadeOutFrames: number;
}
export interface Track {
  trackId: string;
  gainDb: number;
  pan: number;
  mute: boolean;
  clips: Array<Clip>;
}
// Candidate: Buses, sends and inserts are reserved empty arrays in this contract revision.
export interface ReservedGraphNode {
  id: string;
}
export interface Graph {
  tracks: Array<Track>;
  buses: Array<ReservedGraphNode>;
  sends: Array<ReservedGraphNode>;
  inserts: Array<ReservedGraphNode>;
}
export interface Tempo {
  tick: number;
  bpm: number;
}
export interface Meter {
  bar: number;
  num: number;
  den: number;
}
export interface Metronome {
  enabled: boolean;
  includeInExport: boolean;
}
export interface LoadProject {
  revision: number;
  sampleRateHz: number;
  tempoMap: Array<Tempo>;
  meterMap: Array<Meter>;
  graph: Graph;
  metronome: Metronome;
}
export interface Epoch {
  epoch: number;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export interface ApplyEdits {
  revision: number;
  edits: Array<DocCommand>;
}
export interface AppliedAtBlock {
  appliedAtBlock: number;
}
export interface ExportProgress {
  taskId: string;
  renderedFrames: number;
  totalFrames: number;
}
export interface CallbackUs {
  p50: number;
  p99: number;
  max: number;
}
export interface Counters {
  underruns: number;
  starvation: number;
  clockDiscontinuities: number;
  rebuildsByReason: Record<string, number>;
  poolBytes: number;
  readAheadFillFrames: number;
  callbackUs: CallbackUs;
}
export interface EngineDescription {
  epoch: number;
  loadedRevision: number;
  transport: TransportChanged;
  exports: Array<ExportState>;
  counters: Counters;
}
export type GlitchKind = "underrun" | "starvation" | "clockDiscontinuity" | "rebuild" | "deviceStall" | "sessionMuted" | "volumeZero" | "ducked" | "redirected" | "btHandsFree" | "hold";
// Candidate: Settled by the audio engine prototype and recovery measurements.
export interface GlitchEvent {
  seq: number;
  kind: GlitchKind;
  code: string;
  timelineFrame: number;
  epoch: number;
  qpc: number;
  count: number;
  endpointId?: string;
  hresult?: string;
}
// Candidate: Settled by the audio engine prototype and recovery measurements.
export interface GlitchEvents {
  events: Array<GlitchEvent>;
  dropped: number;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export interface AuditionSource {
  path: string;
  startFrame?: number;
}
// Candidate: Settled by the audio engine prototype and recovery measurements.
export interface AuditionStart {
  ownerToken: string;
  voiceId: string;
  source: AuditionSource;
  keepAliveTimeoutMs: number;
}
export interface Started {
  started: boolean;
}
export interface Owner {
  ownerToken: string;
}
export interface VoiceOwner {
  ownerToken: string;
  voiceId: string;
}
export interface PreviewStart {
  ownerToken: string;
  path: string;
  startFrame: number;
}
export type ExportFormat = "wav" | "rf64" | "w64";
export type SampleFormat = "int" | "float";
export interface ExportStart {
  outputPath: string;
  format: ExportFormat;
  bitDepth: number;
  sampleFormat: SampleFormat;
  rangeFrames?: FrameRange;
  includeMetronome: boolean;
}
export interface TaskId {
  taskId: string;
}
export interface ExportRun {
  taskId: string;
  revision: number;
  outputPath: string;
  tempPath: string;
  format: ExportFormat;
  bitDepth: number;
  sampleFormat: SampleFormat;
  rangeFrames: FrameRange;
  includeMetronome: boolean;
  startedAt: string;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export type Outcome = "completed" | "failed" | "cancelled" | "lost";
export interface ExportFinished {
  taskId: string;
  outcome: Outcome;
  error?: ErrorObject;
}
export interface ExportState {
  run: ExportRun;
  renderedFrames: number;
  finished?: ExportFinished;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export interface MixFormat {
  sampleRateHz: number;
  channels: number;
  bitDepth: number;
  sampleFormat: SampleFormat;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export interface Endpoint {
  endpointId: string;
  friendlyName: string;
  mixFormat: MixFormat;
  bluetooth: boolean;
  isDefault: boolean;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export interface DeviceList {
  endpoints: Array<Endpoint>;
}
export type DeviceMode = "systemDefault" | "specific";
export interface DeviceSelect {
  mode: DeviceMode;
  endpointId?: string;
}
export interface DeviceChanged {
  error: ErrorObject;
  endpointId?: string;
  newDefaultName?: string;
}
export interface PathParams {
  path: string;
}
export interface PeaksReady {
  contentHash: string;
  tileKind: string;
}
// Candidate: Settled by import and intermediate-file measurements.
export interface ImportStart {
  taskId: string;
  sourcePath: string;
  intermediatePath: string;
}
// Candidate: Settled by import and intermediate-file measurements; trim is a frame range.
export interface ImportFinished {
  taskId: string;
  outcome: Outcome;
  sampleRateHz: number;
  trimFrames: FrameRange;
  error?: ErrorObject;
}
export type DumpTrigger = "crashHandler" | "panicHook" | "hangWatchdog";
// Candidate: The reasons are settled by crashing every process in every way that the dumps have to cover. interrupted also stands for the dump of a hang that was stopped: by its limit, by the end of the process, or for a process that asked for its own dump; noDumpDetail tells which.
export type DumpAbsence = "noChannel" | "notRequested" | "refused" | "interrupted" | "writeFailed" | "notStarted";
// Candidate: An absent field is not known. Settled by crash-dump size and retention measurements.
export interface DumpMetadata {
  role: Role;
  instance?: string;
  pid: number;
  processStartTime?: string;
  exitCode?: string;
  exitCodeName?: string;
  endClass?: EndClass;
  exceptionCode?: string;
  trigger?: DumpTrigger;
  panicMessage?: string;
  logTail: Array<string>;
  dumpFile?: string;
  dumpBytes?: number;
  noDumpReason?: DumpAbsence;
  noDumpDetail?: string;
}
// Candidate: Numeric backoff arrays are forbidden; use named millisecond steps, settled by supervision measurements.
export interface RestartPolicy {
  maxRestarts: number;
  windowSec: number;
  backoff: Array<BackoffStep>;
}
export interface BackoffStep {
  delayMs: number;
}
export type Lane = "cpu" | "dml" | "cuda13";
export type Precision = "fp32" | "fp16";
export type Vendor = "nvidia" | "amd" | "intel" | "other";
export interface ProbeUnknown {
  unknown: ProbeFailure;
}
export interface ProbeFailure {
  code: string;
  hresult?: string;
}
export interface BusLocation {
  bus: number;
  device: number;
  function: number;
}
export interface VersionValue {
  version: string;
}
export interface EpVersion {
  name: string;
  packageIdVersion: string;
}
export interface ProbeStringValue {
  value: string;
}
export type ProbedString = ProbeStringValue | ProbeUnknown;
export interface ProbeBusValue {
  value: BusLocation;
}
export type ProbedBus = ProbeBusValue | ProbeUnknown;
export interface ProbeVersionValue {
  value: VersionValue;
}
export type ProbedVersion = ProbeVersionValue | ProbeUnknown;
export interface ProbeEpsValue {
  value: Array<EpVersion>;
}
export type ProbedEps = ProbeEpsValue | ProbeUnknown;
export interface NotProbed {
  notProbed: ProbeFailure;
}
export type WindowsMlEps = ProbeEpsValue | ProbeUnknown | NotProbed;
// Candidate: Settled by device enumeration and capability measurements.
export interface DeviceEntry {
  key: string;
  pciVendorId: string;
  pciDeviceId: string;
  pciSubsystemId: string;
  busLocation: ProbedBus;
  arch: string;
  vendor: Vendor;
  modelName: string;
  firstSeenAt: string;
  lastSeenAt: string;
}
// Candidate: Settled by device enumeration and capability measurements.
export interface RuntimeMapping {
  key: string;
  luid: string;
  dxgiOrdinal: number;
  cudaOrdinal?: number;
  integrated: boolean;
  dedicatedVideoMemoryBytes: number;
  sharedSystemMemoryBytes: number;
  driverVersion: ProbedString;
}
// Candidate: Settled by device enumeration and capability measurements.
export interface Adapter {
  key: string;
  pciVendorId: string;
  pciDeviceId: string;
  pciSubsystemId: string;
  busLocation: ProbedBus;
  arch: string;
  vendor: Vendor;
  modelName: string;
  firstSeenAt: string;
  lastSeenAt: string;
  luid: string;
  dxgiOrdinal: number;
  cudaOrdinal?: number;
  integrated: boolean;
  dedicatedVideoMemoryBytes: number;
  sharedSystemMemoryBytes: number;
  driverVersion: ProbedString;
}
export type SkipReason = "softwareAdapter" | "shadowCopy";
export interface SkippedAdapter {
  luid: string;
  reason: SkipReason;
  resolvesTo?: string;
}
// Candidate: Settled by device enumeration and capability measurements.
export interface ProbeReport {
  schema: string;
  runId: string;
  probedAt: string;
  osBuild: string;
  adapters: Array<Adapter>;
  skipped: Array<SkippedAdapter>;
  directMlDll: ProbedVersion;
  windowsMlEps: WindowsMlEps;
  vcRuntime: ProbedString;
}
// Candidate: Settled by device enumeration and capability measurements.
export interface CapabilityKey {
  deviceKey: string;
  lane: Lane;
  modelHash: string;
  precision: Precision;
}
export type Verdict = "supported" | "unsupported" | "failed";
export interface TierResult {
  nonFinite: number;
  ok: boolean;
}
export interface CapabilityTiers {
  zero: TierResult;
  tiny: TierResult;
}
// Candidate: Settled by device enumeration and capability measurements.
export interface RuntimeVersions {
  driver: string;
  ort: string;
  ortApi: number;
  directMl?: string;
  ep?: string;
}
export interface ProbeEnd {
  exitCode: string;
  endClass: EndClass;
}
// Candidate: Settled by device enumeration and capability measurements.
export interface CapabilityResult {
  key: CapabilityKey;
  verdict: Verdict;
  reason: ErrorObject;
  tiers: CapabilityTiers;
  deviceUsed: string;
  laneUsed: Lane;
  versions: RuntimeVersions;
  measuredAt: string;
  durationMs: number;
  probeEnd?: ProbeEnd;
}
// Candidate: Settled by device enumeration and capability measurements.
export interface ProbeMeasure {
  key: CapabilityKey;
  modelPath: string;
  tiers: Array<TierName>;
}
export type TierName = "zero" | "tiny";
// Candidate: Settled by device enumeration and capability measurements.
export interface GpuFallback {
  requested: CapabilityKey;
  used: CapabilityKey;
  because: ErrorObject;
}
// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
export interface CapabilityCompleted {
  taskId: string;
  result: CapabilityResult;
}
export type UsageScope = "all" | "statusBar";
// Candidate: Settled by hardware sampling and visible-window measurements.
export interface HwSubscribe {
  windowId: string;
  cadenceMs: number;
  scope: UsageScope;
}
export interface SubscriptionId {
  subscriptionId: string;
}
// Candidate: Unavailable nullable draft values use omitted optional fields under the common wire rule.
export interface UsageLoad {
  totalPct: number;
  appPct?: number;
  otherPct?: number;
  busiestEngine?: string;
}
// Candidate: Unavailable nullable draft values use omitted optional fields under the common wire rule.
export interface UsageMemory {
  usedBytes: number;
  totalBytes: number;
  appBytes?: number;
  shared: boolean;
  sharedLimitBytes?: number;
}
// Candidate: Settled by device enumeration and capability measurements.
export interface UsageDevice {
  device: string;
  shortName: string;
  load: UsageLoad;
  memory: UsageMemory;
  unavailable?: ErrorObject;
}
// Candidate: Settled by device enumeration and capability measurements.
export interface HwUsage {
  sampledAtQpc: number;
  windowMs: number;
  devices: Array<UsageDevice>;
}
export interface ClockReaderStats {
  reads: number;
  retries: number;
  badSequence: number;
  badChecksum: number;
  kept: number;
  lastGoodAgeMs: number;
}
export interface QpcMapping {
  offsetQpc: number;
  rttUs: number;
}
