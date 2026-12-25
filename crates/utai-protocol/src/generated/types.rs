// Generated from protocol/schema/protocol.json by tools/ci/gen_protocol.py. DO NOT EDIT BY HAND.
// SPDX-License-Identifier: MIT OR Apache-2.0
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProtocolVersion {
    #[serde(rename = "major")]
    pub major: u16,
    #[serde(rename = "minor")]
    pub minor: u16,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Role(pub String);
impl Role {
    pub const GUARDIAN: &'static str = "guardian";
    pub const CORE: &'static str = "core";
    pub const AUDIO: &'static str = "audio";
    pub const SHELL: &'static str = "shell";
    pub const REPORT: &'static str = "report";
    pub const PROBE: &'static str = "probe";
    pub const WORKER: &'static str = "worker";
    pub const TEST: &'static str = "test";
}
/// Candidate: Settled by compatibility and byte-accounting conformance measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    #[serde(rename = "protocol")]
    pub protocol: ProtocolVersion,
    #[serde(rename = "role")]
    pub role: Role,
    #[serde(rename = "instance")]
    pub instance: String,
    #[serde(rename = "pid")]
    pub pid: u32,
    #[serde(rename = "processStartTime")]
    pub process_start_time: String,
    #[serde(rename = "buildId")]
    pub build_id: String,
    #[serde(rename = "capabilities")]
    pub capabilities: Vec<String>,
    #[serde(rename = "maxMessageBytes")]
    pub max_message_bytes: u32,
    #[serde(rename = "qpcFrequency", with = "safe_i64")]
    pub qpc_frequency: i64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorObject {
    #[serde(rename = "code")]
    pub code: String,
    #[serde(rename = "params")]
    pub params: std::collections::BTreeMap<String, serde_json::Value>,
    #[serde(rename = "englishDetail")]
    pub english_detail: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskKind {
    #[serde(rename = "export")]
    Export,
    #[serde(rename = "capability")]
    Capability,
    #[serde(rename = "peaks")]
    Peaks,
    #[serde(rename = "testRender")]
    TestRender,
    /// Candidate: Settled by the import and intermediate-file prototype.
    #[serde(rename = "import")]
    Import,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskState {
    #[serde(rename = "running")]
    Running,
    #[serde(rename = "completed")]
    Completed,
    #[serde(rename = "failed")]
    Failed,
    #[serde(rename = "cancelled")]
    Cancelled,
    #[serde(rename = "lost")]
    Lost,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProgressUnit {
    #[serde(rename = "frames")]
    Frames,
    #[serde(rename = "steps")]
    Steps,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    #[serde(rename = "done", with = "safe_u64")]
    pub done: u64,
    #[serde(
        rename = "total",
        default,
        skip_serializing_if = "Option::is_none",
        with = "safe_u64_option"
    )]
    pub total: Option<u64>,
    #[serde(rename = "unit")]
    pub unit: ProgressUnit,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkerDiagnostic {
    #[serde(rename = "role")]
    pub role: Role,
    #[serde(rename = "pid")]
    pub pid: u32,
    #[serde(rename = "exitCode", default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<String>,
    #[serde(
        rename = "exitCodeName",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub exit_code_name: Option<String>,
    #[serde(rename = "endClass", default, skip_serializing_if = "Option::is_none")]
    pub end_class: Option<EndClass>,
    #[serde(rename = "lastLogLines")]
    pub last_log_lines: Vec<String>,
    #[serde(rename = "dumpPath", default, skip_serializing_if = "Option::is_none")]
    pub dump_path: Option<String>,
    #[serde(
        rename = "noDumpReason",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub no_dump_reason: Option<DumpAbsence>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Task {
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "kind")]
    pub kind: TaskKind,
    #[serde(rename = "state")]
    pub state: TaskState,
    #[serde(rename = "progress")]
    pub progress: Progress,
    #[serde(rename = "startedAt")]
    pub started_at: String,
    #[serde(rename = "endedAt", default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    #[serde(rename = "error", default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorObject>,
    #[serde(
        rename = "diagnostic",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub diagnostic: Option<WorkerDiagnostic>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskUpdated {
    #[serde(rename = "task")]
    pub task: Task,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskCancel {
    #[serde(rename = "taskId")]
    pub task_id: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskCancelResult {
    #[serde(rename = "accepted")]
    pub accepted: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Empty {}
/// Candidate: The draft omits the list result; use a tasks array pending task service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskListResult {
    #[serde(rename = "tasks")]
    pub tasks: Vec<Task>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MethodStats {
    #[serde(rename = "msgsIn", with = "safe_u64")]
    pub msgs_in: u64,
    #[serde(rename = "bytesIn", with = "safe_u64")]
    pub bytes_in: u64,
    #[serde(rename = "msgsOut", with = "safe_u64")]
    pub msgs_out: u64,
    #[serde(rename = "bytesOut", with = "safe_u64")]
    pub bytes_out: u64,
    #[serde(rename = "maxBytes", with = "safe_u64")]
    pub max_bytes: u64,
}
/// Candidate: Settled by compatibility and byte-accounting conformance measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionStatsResult {
    #[serde(rename = "sinceQpc", with = "safe_i64")]
    pub since_qpc: i64,
    #[serde(rename = "byMethod")]
    pub by_method: std::collections::BTreeMap<String, MethodStats>,
}
/// Candidate: Settled by compatibility and byte-accounting conformance measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelloResult {
    #[serde(rename = "protocol")]
    pub protocol: ProtocolVersion,
    #[serde(rename = "role")]
    pub role: Role,
    #[serde(rename = "instance")]
    pub instance: String,
    #[serde(rename = "pid")]
    pub pid: u32,
    #[serde(rename = "processStartTime")]
    pub process_start_time: String,
    #[serde(rename = "buildId")]
    pub build_id: String,
    #[serde(rename = "capabilities")]
    pub capabilities: Vec<String>,
    #[serde(rename = "maxMessageBytes")]
    pub max_message_bytes: u32,
    #[serde(rename = "qpcFrequency", with = "safe_i64")]
    pub qpc_frequency: i64,
    /// Candidate: 128 random bits encoded as 32 lowercase hexadecimal characters.
    #[serde(rename = "runId")]
    pub run_id: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Busy {
    #[serde(rename = "reason")]
    pub reason: String,
    #[serde(rename = "untilQpc", with = "safe_i64")]
    pub until_qpc: i64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Heartbeat {
    #[serde(rename = "seq", with = "safe_u64")]
    pub seq: u64,
    #[serde(rename = "sentQpc", with = "safe_i64")]
    pub sent_qpc: i64,
    #[serde(rename = "busy", default, skip_serializing_if = "Option::is_none")]
    pub busy: Option<Busy>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shutdown {
    #[serde(rename = "reason")]
    pub reason: String,
    #[serde(rename = "deadlineMs")]
    pub deadline_ms: u32,
}
/// Candidate: Settled by oversized-message recovery measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProtocolError {
    #[serde(rename = "error")]
    pub error: ErrorObject,
}
/// Candidate: Settled by process supervision and restart measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExpectBusy {
    #[serde(rename = "reason")]
    pub reason: String,
    #[serde(rename = "expectedMs")]
    pub expected_ms: u32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcStarted {
    #[serde(rename = "role")]
    pub role: Role,
    #[serde(rename = "instance")]
    pub instance: String,
    #[serde(rename = "pid")]
    pub pid: u32,
    #[serde(rename = "processStartTime")]
    pub process_start_time: String,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcEnded {
    #[serde(rename = "role")]
    pub role: Role,
    #[serde(rename = "instance")]
    pub instance: String,
    #[serde(rename = "pid", default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(rename = "exitCode", default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<String>,
    #[serde(
        rename = "exitCodeName",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub exit_code_name: Option<String>,
    #[serde(rename = "endClass", default, skip_serializing_if = "Option::is_none")]
    pub end_class: Option<EndClass>,
    #[serde(rename = "dumpPath", default, skip_serializing_if = "Option::is_none")]
    pub dump_path: Option<String>,
    #[serde(
        rename = "noDumpReason",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub no_dump_reason: Option<DumpAbsence>,
    #[serde(
        rename = "stdioLogPath",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub stdio_log_path: Option<String>,
    #[serde(rename = "lastLogLines")]
    pub last_log_lines: Vec<String>,
    #[serde(rename = "taskId", default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(rename = "error", default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorObject>,
}
/// Candidate: The six end classes of ADR-0028 item 1; errorExit is an exit code that is neither 0 nor a crash. Wire labels are settled by exit-classification measurements.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EndClass {
    #[serde(rename = "cleanExit")]
    CleanExit,
    #[serde(rename = "pythonError")]
    PythonError,
    #[serde(rename = "nativeCrash")]
    NativeCrash,
    #[serde(rename = "hang")]
    Hang,
    #[serde(rename = "silentExit")]
    SilentExit,
    #[serde(rename = "errorExit")]
    ErrorExit,
}
/// Candidate: Settled by process supervision and restart measurements.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lifecycle {
    #[serde(rename = "Spawned")]
    Spawned,
    #[serde(rename = "InJob")]
    InJob,
    #[serde(rename = "Running")]
    Running,
    #[serde(rename = "Ready")]
    Ready,
    #[serde(rename = "ShuttingDown")]
    ShuttingDown,
    #[serde(rename = "Ended")]
    Ended,
}
/// Candidate: Settled by process supervision and restart measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcRestarting {
    #[serde(rename = "role")]
    pub role: Role,
    #[serde(rename = "instance")]
    pub instance: String,
    #[serde(rename = "attempt")]
    pub attempt: u32,
    #[serde(rename = "budgetRemaining")]
    pub budget_remaining: u32,
    #[serde(rename = "backoffMs")]
    pub backoff_ms: u32,
}
/// Candidate: Settled by process supervision and restart measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcStartAgain {
    #[serde(rename = "instance")]
    pub instance: String,
}
/// Candidate: Settled by process supervision and restart measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkerSpawn {
    #[serde(rename = "kind")]
    pub kind: Role,
    #[serde(rename = "lane", default, skip_serializing_if = "Option::is_none")]
    pub lane: Option<Lane>,
    #[serde(rename = "args")]
    pub args: Vec<String>,
    #[serde(rename = "env")]
    pub env: std::collections::BTreeMap<String, String>,
    #[serde(rename = "nestedJob")]
    pub nested_job: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkerSpawnResult {
    #[serde(rename = "pid")]
    pub pid: u32,
    #[serde(rename = "processStartTime")]
    pub process_start_time: String,
    #[serde(rename = "pipeName")]
    pub pipe_name: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkerKill {
    #[serde(rename = "pid")]
    pub pid: u32,
    #[serde(rename = "processStartTime")]
    pub process_start_time: String,
    #[serde(rename = "reason")]
    pub reason: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Killed {
    #[serde(rename = "killed")]
    pub killed: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuitReason {
    #[serde(rename = "userQuit")]
    UserQuit,
    #[serde(rename = "update")]
    Update,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrepareQuit {
    #[serde(rename = "reason")]
    pub reason: QuitReason,
    #[serde(rename = "deadlineMs")]
    pub deadline_ms: u32,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrepareQuitResult {
    #[serde(rename = "journalFlushed")]
    pub journal_flushed: bool,
    #[serde(rename = "runningTasks")]
    pub running_tasks: Vec<Task>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcessIdentity {
    #[serde(rename = "pid")]
    pub pid: u32,
    #[serde(rename = "processStartTime")]
    pub process_start_time: String,
    #[serde(rename = "role")]
    pub role: Role,
}
/// Candidate: Settled by device enumeration and capability measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobProcesses {
    #[serde(rename = "processes")]
    pub processes: Vec<ProcessIdentity>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobMember {
    #[serde(rename = "pid")]
    pub pid: u32,
    #[serde(rename = "processStartTime")]
    pub process_start_time: String,
    #[serde(rename = "inOurJob")]
    pub in_our_job: bool,
    #[serde(rename = "inAnyJob")]
    pub in_any_job: bool,
    #[serde(rename = "imageName", default, skip_serializing_if = "Option::is_none")]
    pub image_name: Option<String>,
    #[serde(
        rename = "privateBytes",
        default,
        skip_serializing_if = "Option::is_none",
        with = "safe_u64_option"
    )]
    pub private_bytes: Option<u64>,
    #[serde(rename = "errors")]
    pub errors: Vec<ErrorObject>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobMemberSkip {
    #[serde(rename = "pid")]
    pub pid: u32,
    #[serde(rename = "error")]
    pub error: ErrorObject,
}
/// Candidate: Includes per-member query errors and skipped identities; settled by process supervision and sampling measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobMembers {
    #[serde(rename = "members")]
    pub members: Vec<JobMember>,
    #[serde(rename = "skipped")]
    pub skipped: Vec<JobMemberSkip>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiagKill {
    #[serde(rename = "pid")]
    pub pid: u32,
    #[serde(rename = "processStartTime")]
    pub process_start_time: String,
    #[serde(rename = "exitCode", default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fault {
    #[serde(rename = "accessViolation")]
    AccessViolation,
    #[serde(rename = "fastFail")]
    FastFail,
}
/// Candidate: Command-line test modes are settled by crash and supervision experiments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TestChildMode {
    #[serde(rename = "accessViolation")]
    AccessViolation,
    #[serde(rename = "fastFail")]
    FastFail,
    #[serde(rename = "abort")]
    Abort,
    #[serde(rename = "heapCorruption")]
    HeapCorruption,
    #[serde(rename = "stackOverflow")]
    StackOverflow,
    #[serde(rename = "purecall")]
    Purecall,
    #[serde(rename = "cppException")]
    CppException,
    #[serde(rename = "missingDll")]
    MissingDll,
    #[serde(rename = "busyLoop")]
    BusyLoop,
    #[serde(rename = "holdLock")]
    HoldLock,
    #[serde(rename = "longNativeCall")]
    LongNativeCall,
    #[serde(rename = "floodStdout")]
    FloodStdout,
    #[serde(rename = "spawnGrandchild")]
    SpawnGrandchild,
    #[serde(rename = "clockWriter")]
    ClockWriter,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiagInject {
    #[serde(rename = "fault")]
    pub fault: Fault,
}
/// Candidate: Settled by the measurement of the clock paths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClockMapping {
    #[serde(rename = "handle")]
    pub handle: String,
    #[serde(rename = "writerPid")]
    pub writer_pid: u32,
}
/// Candidate: Settled by the measurement of the clock paths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiagClockChannel {
    #[serde(rename = "channel")]
    pub channel: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Armed {
    #[serde(rename = "armed")]
    pub armed: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StopAll {
    #[serde(rename = "stops")]
    pub stops: u32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stopped {
    #[serde(rename = "stopped")]
    pub stopped: bool,
}
/// Candidate: Settled by the two shell prototypes and window isolation measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClockDescription {
    #[serde(rename = "layoutVersion")]
    pub layout_version: u16,
    #[serde(rename = "recordBytes")]
    pub record_bytes: u16,
    #[serde(rename = "sectionName")]
    pub section_name: String,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocSnapshot {
    #[serde(rename = "revision", with = "safe_u64")]
    pub revision: u64,
    #[serde(rename = "tracks")]
    pub tracks: Vec<TrackSummary>,
    #[serde(rename = "setAside", default, skip_serializing_if = "Option::is_none")]
    pub set_aside: Option<DocSetAside>,
}
/// Candidate: damaged: a part of the file cannot be read, and the document lacks the changes from there on. altered: the file was not as core had written it, and the document lacks nothing. replaced: another document was in the place of the file, and that one is the document now; keptAs has the one from before. before and new: the user chose it with doc.recover; keptAs has all that there was. Settled by the first page of the product that opens a document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DocSetAsideReason {
    #[serde(rename = "damaged")]
    Damaged,
    #[serde(rename = "altered")]
    Altered,
    #[serde(rename = "replaced")]
    Replaced,
    #[serde(rename = "before")]
    Before,
    #[serde(rename = "new")]
    New,
}
/// Candidate: A file whose content is not the document, the name under which it was kept, and the reason in English. Settled by the first page of the product that opens a document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocSetAside {
    #[serde(rename = "reason")]
    pub reason: DocSetAsideReason,
    #[serde(rename = "path")]
    pub path: String,
    #[serde(rename = "keptAs", default, skip_serializing_if = "Option::is_none")]
    pub kept_as: Option<String>,
    #[serde(rename = "detail")]
    pub detail: String,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackSummary {
    #[serde(rename = "trackId")]
    pub track_id: String,
    #[serde(rename = "name")]
    pub name: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RangeKind {
    #[serde(rename = "notes")]
    Notes,
    #[serde(rename = "pitch")]
    Pitch,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocRange {
    #[serde(rename = "trackId")]
    pub track_id: String,
    #[serde(rename = "kind")]
    pub kind: RangeKind,
    #[serde(rename = "tickStart", with = "safe_i64")]
    pub tick_start: i64,
    #[serde(rename = "tickEnd", with = "safe_i64")]
    pub tick_end: i64,
    #[serde(rename = "cursor", default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocItem {
    #[serde(rename = "id")]
    pub id: String,
    #[serde(rename = "tick", with = "safe_i64")]
    pub tick: i64,
    #[serde(
        rename = "lengthTicks",
        default,
        skip_serializing_if = "Option::is_none",
        with = "safe_i64_option"
    )]
    pub length_ticks: Option<i64>,
    #[serde(rename = "value", default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocRangeResult {
    #[serde(rename = "items")]
    pub items: Vec<DocItem>,
    #[serde(
        rename = "nextCursor",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub next_cursor: Option<String>,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocCommand {
    #[serde(rename = "op")]
    pub op: String,
    #[serde(rename = "targetId", default, skip_serializing_if = "Option::is_none")]
    pub target_id: Option<String>,
    #[serde(rename = "fields")]
    pub fields: std::collections::BTreeMap<String, serde_json::Value>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocApply {
    #[serde(rename = "clientSeq", with = "safe_u64")]
    pub client_seq: u64,
    #[serde(rename = "command")]
    pub command: DocCommand,
}
/// Candidate: committed is always true: core answers once the command is recorded as ADR-0007 item 10a says. Whether the field is needed beside revision is settled by the first page that sends commands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocApplied {
    #[serde(rename = "revision", with = "safe_u64")]
    pub revision: u64,
    #[serde(rename = "committed")]
    pub committed: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocChanged {
    #[serde(rename = "revision", with = "safe_u64")]
    pub revision: u64,
    #[serde(rename = "changes", default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<Vec<DocCommand>>,
    #[serde(rename = "refetch", default, skip_serializing_if = "Option::is_none")]
    pub refetch: Option<bool>,
}
/// Candidate: again: core opens the file once more. before: core leaves out the record at which it ended while it opened the file, or the last one if it ended after that, with all that follows (a record can hold several changes), and keeps the file with all of it under another name; only if JOURNAL_NOT_REPLAYED has the parameter before with true. new: core keeps the file under another name and goes on with an empty document. Settled by the first page of the product that opens a document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DocRecoverChoice {
    #[serde(rename = "again")]
    Again,
    #[serde(rename = "before")]
    Before,
    #[serde(rename = "new")]
    New,
}
/// Candidate: The choice of the user while there is no document. Settled by the first page of the product that opens a document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocRecover {
    #[serde(rename = "choice")]
    pub choice: DocRecoverChoice,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TestTemplate {
    #[serde(rename = "notes5000")]
    Notes5000,
    #[serde(rename = "clickTrack")]
    ClickTrack,
    #[serde(rename = "wavPlayback")]
    WavPlayback,
    #[serde(rename = "stems32")]
    Stems32,
    #[serde(rename = "stems1GB")]
    Stems1GB,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TestProject {
    #[serde(rename = "template")]
    pub template: TestTemplate,
    #[serde(rename = "seed", with = "safe_u64")]
    pub seed: u64,
    #[serde(rename = "params")]
    pub params: std::collections::BTreeMap<String, serde_json::Value>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Revision {
    #[serde(rename = "revision", with = "safe_u64")]
    pub revision: u64,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsGet {
    #[serde(rename = "key", default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsSet {
    #[serde(rename = "key")]
    pub key: String,
    #[serde(rename = "value")]
    pub value: serde_json::Value,
}
/// Candidate: One setting as the file now has it. Settled by the first settings page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsChanged {
    #[serde(rename = "key")]
    pub key: String,
    #[serde(rename = "value")]
    pub value: serde_json::Value,
}
/// Candidate: A settings file whose content was bad, the name under which it was kept, and the reason in English, without a value of the user. Settled by the first settings page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsSetAside {
    #[serde(rename = "path")]
    pub path: String,
    #[serde(rename = "keptAs")]
    pub kept_as: String,
    #[serde(rename = "detail")]
    pub detail: String,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsResult {
    #[serde(rename = "values")]
    pub values: std::collections::BTreeMap<String, serde_json::Value>,
    #[serde(rename = "setAside", default, skip_serializing_if = "Option::is_none")]
    pub set_aside: Option<SettingsSetAside>,
}
/// Candidate: A chain of JSON events, or of the captured text of a child. Settled by a run of the log test page in both shells.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LogKind {
    #[serde(rename = "events")]
    Events,
    #[serde(rename = "text")]
    Text,
}
/// Candidate: One chain of log files. Settled by a run of the log test page in both shells.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogSource {
    #[serde(rename = "source")]
    pub source: String,
    #[serde(rename = "instance")]
    pub instance: String,
    #[serde(rename = "run")]
    pub run: String,
    #[serde(rename = "kind")]
    pub kind: LogKind,
    #[serde(rename = "files")]
    pub files: u32,
    #[serde(rename = "bytes", with = "safe_u64")]
    pub bytes: u64,
    #[serde(rename = "modified", default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<String>,
}
/// Candidate: The log folder and its chains. Settled by a run of the log test page in both shells.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogSources {
    #[serde(rename = "folder")]
    pub folder: String,
    #[serde(rename = "run")]
    pub run: String,
    #[serde(rename = "sources")]
    pub sources: Vec<LogSource>,
    #[serde(rename = "omitted")]
    pub omitted: u32,
}
/// Candidate: A page of one log file, forwards or backwards; not both offsets. Settled by a run of the log test page in both shells.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogRead {
    #[serde(rename = "source")]
    pub source: String,
    #[serde(
        rename = "fromOffset",
        default,
        skip_serializing_if = "Option::is_none",
        with = "safe_u64_option"
    )]
    pub from_offset: Option<u64>,
    #[serde(
        rename = "beforeOffset",
        default,
        skip_serializing_if = "Option::is_none",
        with = "safe_u64_option"
    )]
    pub before_offset: Option<u64>,
    #[serde(rename = "maxBytes")]
    pub max_bytes: u32,
}
/// Candidate: Settled by a run of the log test page in both shells.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogReadResult {
    #[serde(rename = "startOffset", with = "safe_u64")]
    pub start_offset: u64,
    #[serde(rename = "lines")]
    pub lines: Vec<String>,
    #[serde(rename = "nextOffset", with = "safe_u64")]
    pub next_offset: u64,
    #[serde(rename = "eof")]
    pub eof: bool,
    #[serde(rename = "unfinishedBytes", with = "safe_u64")]
    pub unfinished_bytes: u64,
    #[serde(rename = "previous", default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
    #[serde(rename = "next", default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineState {
    #[serde(rename = "running")]
    Running,
    #[serde(rename = "restarting")]
    Restarting,
    #[serde(rename = "down")]
    Down,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineStatus {
    #[serde(rename = "state")]
    pub state: EngineState,
    #[serde(rename = "epoch", default, skip_serializing_if = "Option::is_none")]
    pub epoch: Option<u32>,
    #[serde(rename = "error", default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorObject>,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhraseState {
    #[serde(rename = "phraseId")]
    pub phrase_id: String,
    #[serde(rename = "state")]
    pub state: TaskState,
    #[serde(rename = "error", default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorObject>,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProductReady {
    #[serde(rename = "phraseId")]
    pub phrase_id: String,
    #[serde(rename = "contentHash")]
    pub content_hash: String,
    #[serde(rename = "path")]
    pub path: String,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QpcSync {
    #[serde(rename = "qpc", with = "safe_i64")]
    pub qpc: i64,
    #[serde(rename = "qpcFrequency", with = "safe_i64")]
    pub qpc_frequency: i64,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowOpen {
    #[serde(rename = "kind")]
    pub kind: String,
    #[serde(rename = "params")]
    pub params: std::collections::BTreeMap<String, serde_json::Value>,
}
/// Candidate: Settled by the two shell prototypes and window isolation measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowOpened {
    #[serde(rename = "windowId")]
    pub window_id: String,
    #[serde(rename = "ownerToken")]
    pub owner_token: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShellEngine {
    #[serde(rename = "webview2")]
    Webview2,
    #[serde(rename = "electron")]
    Electron,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Hive {
    #[serde(rename = "HKLM")]
    HKLM,
    #[serde(rename = "HKCU")]
    HKCU,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PolicyEffect {
    #[serde(rename = "runtimeFolder")]
    RuntimeFolder,
    #[serde(rename = "userDataFolder")]
    UserDataFolder,
    #[serde(rename = "browserArgs")]
    BrowserArgs,
    #[serde(rename = "none")]
    None,
}
/// Candidate: Settled by the two shell prototypes and window isolation measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Policy {
    #[serde(rename = "hive")]
    pub hive: Hive,
    #[serde(rename = "name")]
    pub name: String,
    #[serde(rename = "value")]
    pub value: serde_json::Value,
    #[serde(rename = "affects")]
    pub affects: PolicyEffect,
}
/// Candidate: Settled by the two shell prototypes and window isolation measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinCheck {
    #[serde(rename = "engine")]
    pub engine: ShellEngine,
    #[serde(rename = "loadedVersion")]
    pub loaded_version: String,
    #[serde(rename = "bundledVersion")]
    pub bundled_version: String,
    #[serde(
        rename = "loadedModulePaths",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub loaded_module_paths: Option<Vec<String>>,
    #[serde(rename = "crashDumpFolder")]
    pub crash_dump_folder: String,
    #[serde(rename = "userDataFolder")]
    pub user_data_folder: String,
    #[serde(rename = "expectedUserDataFolder")]
    pub expected_user_data_folder: String,
    #[serde(rename = "policies")]
    pub policies: Vec<Policy>,
    #[serde(rename = "ok")]
    pub ok: bool,
    #[serde(rename = "error", default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorObject>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorParams {
    #[serde(rename = "error")]
    pub error: ErrorObject,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RendererAction {
    #[serde(rename = "reload")]
    Reload,
    #[serde(rename = "recreate")]
    Recreate,
    #[serde(rename = "none")]
    None,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RendererGone {
    #[serde(rename = "windowId")]
    pub window_id: String,
    #[serde(rename = "kind")]
    pub kind: String,
    #[serde(rename = "reason", default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(rename = "pid", default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(rename = "exitCode", default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<String>,
    #[serde(rename = "action")]
    pub action: RendererAction,
    #[serde(
        rename = "serviceName",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub service_name: Option<String>,
    #[serde(rename = "name", default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}
/// Candidate: A shell that has had no connection to core yet says starting; one that has lost it, or that the guardian has told that core stays off, says away. Settled by supervision and recovery experiments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CoreLinkState {
    #[serde(rename = "starting")]
    Starting,
    #[serde(rename = "up")]
    Up,
    #[serde(rename = "away")]
    Away,
}
/// Candidate: The error is the last cause for which there is no connection, or that of core's proc.ended once core stays off. Settled by supervision and recovery experiments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoreLink {
    #[serde(rename = "state")]
    pub state: CoreLinkState,
    #[serde(rename = "error", default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorObject>,
}
/// Candidate: Settled by supervision and recovery experiments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowLost {
    #[serde(rename = "windowId")]
    pub window_id: String,
    #[serde(rename = "error")]
    pub error: ErrorObject,
}
/// Candidate: In pixels of the whole desktop. Settled by process supervision and restart measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowPlace {
    #[serde(rename = "x")]
    pub x: i32,
    #[serde(rename = "y")]
    pub y: i32,
    #[serde(rename = "width")]
    pub width: u32,
    #[serde(rename = "height")]
    pub height: u32,
    #[serde(rename = "maximized")]
    pub maximized: bool,
}
/// Candidate: Settled by process supervision and restart measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShellWindowState {
    #[serde(rename = "number")]
    pub number: u32,
    #[serde(rename = "kind")]
    pub kind: String,
    #[serde(rename = "params")]
    pub params: std::collections::BTreeMap<String, serde_json::Value>,
    #[serde(rename = "place", default, skip_serializing_if = "Option::is_none")]
    pub place: Option<WindowPlace>,
}
/// Candidate: Settled by process supervision and restart measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShellWindows {
    #[serde(rename = "windows")]
    pub windows: Vec<ShellWindowState>,
    #[serde(rename = "next")]
    pub next: u32,
}
/// Candidate: Use the shared error object with the UI audio invariant code; settled by shell invariant tests.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiAudioEmitted {
    #[serde(rename = "windowId")]
    pub window_id: String,
    #[serde(rename = "error")]
    pub error: ErrorObject,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuitRequested {
    #[serde(rename = "source")]
    pub source: String,
}
/// Candidate: What the report window tells about the interface (docs/dev/report-window.md). Settled by process supervision and restart measurements.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReportState {
    #[serde(rename = "away")]
    Away,
    #[serde(rename = "hung")]
    Hung,
    #[serde(rename = "slow")]
    Slow,
    #[serde(rename = "closed")]
    Closed,
    #[serde(rename = "keepsClosing")]
    KeepsClosing,
    #[serde(rename = "off")]
    Off,
    #[serde(rename = "refused")]
    Refused,
    #[serde(rename = "ending")]
    Ending,
}
/// Candidate: How far a Stop of the playback from the report window is. none: it cannot be asked for. Settled by process supervision and restart measurements.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReportStop {
    #[serde(rename = "none")]
    None,
    #[serde(rename = "offered")]
    Offered,
    #[serde(rename = "asked")]
    Asked,
    #[serde(rename = "stopped")]
    Stopped,
    #[serde(rename = "failed")]
    Failed,
}
/// Candidate: Settled by process supervision and restart measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReportShow {
    #[serde(rename = "number")]
    pub number: u32,
    #[serde(rename = "state")]
    pub state: ReportState,
    #[serde(rename = "stop")]
    pub stop: ReportStop,
    #[serde(rename = "tryAgain")]
    pub try_again: bool,
    #[serde(rename = "goesOn")]
    pub goes_on: bool,
    #[serde(rename = "audioRuns")]
    pub audio_runs: bool,
    #[serde(rename = "error", default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorObject>,
    #[serde(rename = "restarts", default, skip_serializing_if = "Option::is_none")]
    pub restarts: Option<u32>,
    #[serde(rename = "minutes", default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u32>,
    #[serde(rename = "starts", default, skip_serializing_if = "Option::is_none")]
    pub starts: Option<u32>,
    #[serde(rename = "place", default, skip_serializing_if = "Option::is_none")]
    pub place: Option<WindowPlace>,
}
/// Candidate: close is the close box of the window in a state that stays until the user does something. Settled by process supervision and restart measurements.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReportButton {
    #[serde(rename = "stop")]
    Stop,
    #[serde(rename = "tryAgain")]
    TryAgain,
    #[serde(rename = "exit")]
    Exit,
    #[serde(rename = "close")]
    Close,
}
/// Candidate: Settled by process supervision and restart measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReportPressed {
    #[serde(rename = "number")]
    pub number: u32,
    #[serde(rename = "button")]
    pub button: ReportButton,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransportState {
    #[serde(rename = "stopped")]
    Stopped,
    #[serde(rename = "playing")]
    Playing,
    #[serde(rename = "paused")]
    Paused,
    #[serde(rename = "held")]
    Held,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransportOp {
    #[serde(rename = "play")]
    Play,
    #[serde(rename = "pause")]
    Pause,
    #[serde(rename = "stop")]
    Stop,
    #[serde(rename = "seek")]
    Seek,
    #[serde(rename = "setLoop")]
    SetLoop,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrameRange {
    #[serde(rename = "startFrame", with = "safe_i64")]
    pub start_frame: i64,
    #[serde(rename = "endFrame", with = "safe_i64")]
    pub end_frame: i64,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Loop {
    #[serde(rename = "enabled")]
    pub enabled: bool,
    #[serde(rename = "startFrame", with = "safe_i64")]
    pub start_frame: i64,
    #[serde(rename = "endFrame", with = "safe_i64")]
    pub end_frame: i64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hold {
    #[serde(rename = "error")]
    pub error: ErrorObject,
    #[serde(rename = "progress", default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<Progress>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransportChanged {
    #[serde(rename = "seq", with = "safe_u64")]
    pub seq: u64,
    #[serde(rename = "state")]
    pub state: TransportState,
    #[serde(rename = "frame", with = "safe_i64")]
    pub frame: i64,
    #[serde(rename = "epoch")]
    pub epoch: u32,
    #[serde(rename = "hold", default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<Hold>,
    #[serde(rename = "stops")]
    pub stops: u32,
}
/// Candidate: Settled by the audio engine prototype and recovery measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransportPosition {
    #[serde(rename = "epoch")]
    pub epoch: u32,
    #[serde(rename = "frame", with = "safe_i64")]
    pub frame: i64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransportCommand {
    #[serde(rename = "seq", with = "safe_u64")]
    pub seq: u64,
    #[serde(rename = "op")]
    pub op: TransportOp,
    #[serde(
        rename = "frame",
        default,
        skip_serializing_if = "Option::is_none",
        with = "safe_i64_option"
    )]
    pub frame: Option<i64>,
    #[serde(rename = "loop", default, skip_serializing_if = "Option::is_none")]
    pub r#loop: Option<Loop>,
    #[serde(rename = "stops", default, skip_serializing_if = "Option::is_none")]
    pub stops: Option<u32>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransportResult {
    #[serde(rename = "seq", with = "safe_u64")]
    pub seq: u64,
    #[serde(rename = "accepted")]
    pub accepted: bool,
    #[serde(rename = "state")]
    pub state: TransportState,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    #[serde(rename = "clipId")]
    pub clip_id: String,
    #[serde(rename = "sourcePath")]
    pub source_path: String,
    #[serde(rename = "sourceStartFrame", with = "safe_i64")]
    pub source_start_frame: i64,
    #[serde(rename = "timelineStartFrame", with = "safe_i64")]
    pub timeline_start_frame: i64,
    #[serde(rename = "lengthFrames", with = "safe_i64")]
    pub length_frames: i64,
    #[serde(rename = "gainDb")]
    pub gain_db: f64,
    #[serde(rename = "fadeInFrames", with = "safe_u64")]
    pub fade_in_frames: u64,
    #[serde(rename = "fadeOutFrames", with = "safe_u64")]
    pub fade_out_frames: u64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    #[serde(rename = "trackId")]
    pub track_id: String,
    #[serde(rename = "gainDb")]
    pub gain_db: f64,
    #[serde(rename = "pan")]
    pub pan: f64,
    #[serde(rename = "mute")]
    pub mute: bool,
    #[serde(rename = "clips")]
    pub clips: Vec<Clip>,
}
/// Candidate: Buses, sends and inserts are reserved empty arrays in this contract revision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReservedGraphNode {
    #[serde(rename = "id")]
    pub id: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Graph {
    #[serde(rename = "tracks")]
    pub tracks: Vec<Track>,
    #[serde(rename = "buses")]
    pub buses: Vec<ReservedGraphNode>,
    #[serde(rename = "sends")]
    pub sends: Vec<ReservedGraphNode>,
    #[serde(rename = "inserts")]
    pub inserts: Vec<ReservedGraphNode>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tempo {
    #[serde(rename = "tick", with = "safe_i64")]
    pub tick: i64,
    #[serde(rename = "bpm")]
    pub bpm: f64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Meter {
    #[serde(rename = "bar", with = "safe_i64")]
    pub bar: i64,
    #[serde(rename = "num")]
    pub num: u32,
    #[serde(rename = "den")]
    pub den: u32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Metronome {
    #[serde(rename = "enabled")]
    pub enabled: bool,
    #[serde(rename = "includeInExport")]
    pub include_in_export: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoadProject {
    #[serde(rename = "revision", with = "safe_u64")]
    pub revision: u64,
    #[serde(rename = "sampleRateHz")]
    pub sample_rate_hz: u32,
    #[serde(rename = "tempoMap")]
    pub tempo_map: Vec<Tempo>,
    #[serde(rename = "meterMap")]
    pub meter_map: Vec<Meter>,
    #[serde(rename = "graph")]
    pub graph: Graph,
    #[serde(rename = "metronome")]
    pub metronome: Metronome,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Epoch {
    #[serde(rename = "epoch")]
    pub epoch: u32,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApplyEdits {
    #[serde(rename = "revision", with = "safe_u64")]
    pub revision: u64,
    #[serde(rename = "edits")]
    pub edits: Vec<DocCommand>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppliedAtBlock {
    #[serde(rename = "appliedAtBlock", with = "safe_u64")]
    pub applied_at_block: u64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportProgress {
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "renderedFrames", with = "safe_u64")]
    pub rendered_frames: u64,
    #[serde(rename = "totalFrames", with = "safe_u64")]
    pub total_frames: u64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallbackUs {
    #[serde(rename = "p50")]
    pub p50: f64,
    #[serde(rename = "p99")]
    pub p99: f64,
    #[serde(rename = "max")]
    pub max: f64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Counters {
    #[serde(rename = "underruns", with = "safe_u64")]
    pub underruns: u64,
    #[serde(rename = "starvation", with = "safe_u64")]
    pub starvation: u64,
    #[serde(rename = "clockDiscontinuities", with = "safe_u64")]
    pub clock_discontinuities: u64,
    #[serde(rename = "rebuildsByReason")]
    pub rebuilds_by_reason: std::collections::BTreeMap<String, u64>,
    #[serde(rename = "poolBytes", with = "safe_u64")]
    pub pool_bytes: u64,
    #[serde(rename = "readAheadFillFrames", with = "safe_u64")]
    pub read_ahead_fill_frames: u64,
    #[serde(rename = "callbackUs")]
    pub callback_us: CallbackUs,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineDescription {
    #[serde(rename = "epoch")]
    pub epoch: u32,
    #[serde(rename = "loadedRevision", with = "safe_u64")]
    pub loaded_revision: u64,
    #[serde(rename = "transport")]
    pub transport: TransportChanged,
    #[serde(rename = "exports")]
    pub exports: Vec<ExportState>,
    #[serde(rename = "counters")]
    pub counters: Counters,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GlitchKind {
    #[serde(rename = "underrun")]
    Underrun,
    #[serde(rename = "starvation")]
    Starvation,
    #[serde(rename = "clockDiscontinuity")]
    ClockDiscontinuity,
    #[serde(rename = "rebuild")]
    Rebuild,
    #[serde(rename = "deviceStall")]
    DeviceStall,
    #[serde(rename = "sessionMuted")]
    SessionMuted,
    #[serde(rename = "volumeZero")]
    VolumeZero,
    #[serde(rename = "ducked")]
    Ducked,
    #[serde(rename = "redirected")]
    Redirected,
    #[serde(rename = "btHandsFree")]
    BtHandsFree,
    #[serde(rename = "hold")]
    Hold,
}
/// Candidate: Settled by the audio engine prototype and recovery measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GlitchEvent {
    #[serde(rename = "seq", with = "safe_u64")]
    pub seq: u64,
    #[serde(rename = "kind")]
    pub kind: GlitchKind,
    #[serde(rename = "code")]
    pub code: String,
    #[serde(rename = "timelineFrame", with = "safe_i64")]
    pub timeline_frame: i64,
    #[serde(rename = "epoch")]
    pub epoch: u32,
    #[serde(rename = "qpc", with = "safe_i64")]
    pub qpc: i64,
    #[serde(rename = "count", with = "safe_u64")]
    pub count: u64,
    #[serde(
        rename = "endpointId",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub endpoint_id: Option<String>,
    #[serde(rename = "hresult", default, skip_serializing_if = "Option::is_none")]
    pub hresult: Option<String>,
}
/// Candidate: Settled by the audio engine prototype and recovery measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GlitchEvents {
    #[serde(rename = "events")]
    pub events: Vec<GlitchEvent>,
    #[serde(rename = "dropped", with = "safe_u64")]
    pub dropped: u64,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditionSource {
    #[serde(rename = "path")]
    pub path: String,
    #[serde(
        rename = "startFrame",
        default,
        skip_serializing_if = "Option::is_none",
        with = "safe_i64_option"
    )]
    pub start_frame: Option<i64>,
}
/// Candidate: Settled by the audio engine prototype and recovery measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditionStart {
    #[serde(rename = "ownerToken")]
    pub owner_token: String,
    #[serde(rename = "voiceId")]
    pub voice_id: String,
    #[serde(rename = "source")]
    pub source: AuditionSource,
    #[serde(rename = "keepAliveTimeoutMs")]
    pub keep_alive_timeout_ms: u32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Started {
    #[serde(rename = "started")]
    pub started: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Owner {
    #[serde(rename = "ownerToken")]
    pub owner_token: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceOwner {
    #[serde(rename = "ownerToken")]
    pub owner_token: String,
    #[serde(rename = "voiceId")]
    pub voice_id: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreviewStart {
    #[serde(rename = "ownerToken")]
    pub owner_token: String,
    #[serde(rename = "path")]
    pub path: String,
    #[serde(rename = "startFrame", with = "safe_i64")]
    pub start_frame: i64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportFormat {
    #[serde(rename = "wav")]
    Wav,
    #[serde(rename = "rf64")]
    Rf64,
    #[serde(rename = "w64")]
    W64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SampleFormat {
    #[serde(rename = "int")]
    Int,
    #[serde(rename = "float")]
    Float,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportStart {
    #[serde(rename = "outputPath")]
    pub output_path: String,
    #[serde(rename = "format")]
    pub format: ExportFormat,
    #[serde(rename = "bitDepth")]
    pub bit_depth: u16,
    #[serde(rename = "sampleFormat")]
    pub sample_format: SampleFormat,
    #[serde(
        rename = "rangeFrames",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub range_frames: Option<FrameRange>,
    #[serde(rename = "includeMetronome")]
    pub include_metronome: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskId {
    #[serde(rename = "taskId")]
    pub task_id: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportRun {
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "revision", with = "safe_u64")]
    pub revision: u64,
    #[serde(rename = "outputPath")]
    pub output_path: String,
    #[serde(rename = "tempPath")]
    pub temp_path: String,
    #[serde(rename = "format")]
    pub format: ExportFormat,
    #[serde(rename = "bitDepth")]
    pub bit_depth: u16,
    #[serde(rename = "sampleFormat")]
    pub sample_format: SampleFormat,
    #[serde(rename = "rangeFrames")]
    pub range_frames: FrameRange,
    #[serde(rename = "includeMetronome")]
    pub include_metronome: bool,
    #[serde(rename = "startedAt")]
    pub started_at: String,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    #[serde(rename = "completed")]
    Completed,
    #[serde(rename = "failed")]
    Failed,
    #[serde(rename = "cancelled")]
    Cancelled,
    #[serde(rename = "lost")]
    Lost,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportFinished {
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "outcome")]
    pub outcome: Outcome,
    #[serde(rename = "error", default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorObject>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportState {
    #[serde(rename = "run")]
    pub run: ExportRun,
    #[serde(rename = "renderedFrames", with = "safe_u64")]
    pub rendered_frames: u64,
    #[serde(rename = "finished", default, skip_serializing_if = "Option::is_none")]
    pub finished: Option<ExportFinished>,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MixFormat {
    #[serde(rename = "sampleRateHz")]
    pub sample_rate_hz: u32,
    #[serde(rename = "channels")]
    pub channels: u16,
    #[serde(rename = "bitDepth")]
    pub bit_depth: u16,
    #[serde(rename = "sampleFormat")]
    pub sample_format: SampleFormat,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Endpoint {
    #[serde(rename = "endpointId")]
    pub endpoint_id: String,
    #[serde(rename = "friendlyName")]
    pub friendly_name: String,
    #[serde(rename = "mixFormat")]
    pub mix_format: MixFormat,
    #[serde(rename = "bluetooth")]
    pub bluetooth: bool,
    #[serde(rename = "isDefault")]
    pub is_default: bool,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceList {
    #[serde(rename = "endpoints")]
    pub endpoints: Vec<Endpoint>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceMode {
    #[serde(rename = "systemDefault")]
    SystemDefault,
    #[serde(rename = "specific")]
    Specific,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceSelect {
    #[serde(rename = "mode")]
    pub mode: DeviceMode,
    #[serde(
        rename = "endpointId",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub endpoint_id: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceChanged {
    #[serde(rename = "error")]
    pub error: ErrorObject,
    #[serde(
        rename = "endpointId",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub endpoint_id: Option<String>,
    #[serde(
        rename = "newDefaultName",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub new_default_name: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PathParams {
    #[serde(rename = "path")]
    pub path: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PeaksReady {
    #[serde(rename = "contentHash")]
    pub content_hash: String,
    #[serde(rename = "tileKind")]
    pub tile_kind: String,
}
/// Candidate: Settled by import and intermediate-file measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportStart {
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "sourcePath")]
    pub source_path: String,
    #[serde(rename = "intermediatePath")]
    pub intermediate_path: String,
}
/// Candidate: Settled by import and intermediate-file measurements; trim is a frame range.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportFinished {
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "outcome")]
    pub outcome: Outcome,
    #[serde(rename = "sampleRateHz")]
    pub sample_rate_hz: u32,
    #[serde(rename = "trimFrames")]
    pub trim_frames: FrameRange,
    #[serde(rename = "error", default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorObject>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DumpTrigger {
    #[serde(rename = "crashHandler")]
    CrashHandler,
    #[serde(rename = "panicHook")]
    PanicHook,
    #[serde(rename = "hangWatchdog")]
    HangWatchdog,
}
/// Candidate: The reasons are settled by crashing every process in every way that the dumps have to cover. interrupted also stands for the dump of a hang that was stopped: by its limit, by the end of the process, or for a process that asked for its own dump; noDumpDetail tells which.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DumpAbsence {
    #[serde(rename = "noChannel")]
    NoChannel,
    #[serde(rename = "notRequested")]
    NotRequested,
    #[serde(rename = "refused")]
    Refused,
    #[serde(rename = "interrupted")]
    Interrupted,
    #[serde(rename = "writeFailed")]
    WriteFailed,
    #[serde(rename = "notStarted")]
    NotStarted,
}
/// Candidate: An absent field is not known. Settled by crash-dump size and retention measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DumpMetadata {
    #[serde(rename = "role")]
    pub role: Role,
    #[serde(rename = "instance", default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
    #[serde(rename = "pid")]
    pub pid: u32,
    #[serde(
        rename = "processStartTime",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub process_start_time: Option<String>,
    #[serde(rename = "exitCode", default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<String>,
    #[serde(
        rename = "exitCodeName",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub exit_code_name: Option<String>,
    #[serde(rename = "endClass", default, skip_serializing_if = "Option::is_none")]
    pub end_class: Option<EndClass>,
    #[serde(
        rename = "exceptionCode",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub exception_code: Option<String>,
    #[serde(rename = "trigger", default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<DumpTrigger>,
    #[serde(
        rename = "panicMessage",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub panic_message: Option<String>,
    #[serde(rename = "logTail")]
    pub log_tail: Vec<String>,
    #[serde(rename = "dumpFile", default, skip_serializing_if = "Option::is_none")]
    pub dump_file: Option<String>,
    #[serde(
        rename = "dumpBytes",
        default,
        skip_serializing_if = "Option::is_none",
        with = "safe_u64_option"
    )]
    pub dump_bytes: Option<u64>,
    #[serde(
        rename = "noDumpReason",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub no_dump_reason: Option<DumpAbsence>,
    #[serde(
        rename = "noDumpDetail",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub no_dump_detail: Option<String>,
}
/// Candidate: Numeric backoff arrays are forbidden; use named millisecond steps, settled by supervision measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RestartPolicy {
    #[serde(rename = "maxRestarts")]
    pub max_restarts: u32,
    #[serde(rename = "windowSec")]
    pub window_sec: u32,
    #[serde(rename = "backoff")]
    pub backoff: Vec<BackoffStep>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackoffStep {
    #[serde(rename = "delayMs")]
    pub delay_ms: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lane {
    #[serde(rename = "cpu")]
    Cpu,
    #[serde(rename = "dml")]
    Dml,
    #[serde(rename = "cuda13")]
    Cuda13,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Precision {
    #[serde(rename = "fp32")]
    Fp32,
    #[serde(rename = "fp16")]
    Fp16,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Vendor {
    #[serde(rename = "nvidia")]
    Nvidia,
    #[serde(rename = "amd")]
    Amd,
    #[serde(rename = "intel")]
    Intel,
    #[serde(rename = "other")]
    Other,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProbeUnknown {
    #[serde(rename = "unknown")]
    pub unknown: ProbeFailure,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProbeFailure {
    #[serde(rename = "code")]
    pub code: String,
    #[serde(rename = "hresult", default, skip_serializing_if = "Option::is_none")]
    pub hresult: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BusLocation {
    #[serde(rename = "bus")]
    pub bus: u32,
    #[serde(rename = "device")]
    pub device: u32,
    #[serde(rename = "function")]
    pub function: u32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VersionValue {
    #[serde(rename = "version")]
    pub version: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EpVersion {
    #[serde(rename = "name")]
    pub name: String,
    #[serde(rename = "packageIdVersion")]
    pub package_id_version: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProbeStringValue {
    #[serde(rename = "value")]
    pub value: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ProbedString {
    ProbeStringValue(ProbeStringValue),
    ProbeUnknown(ProbeUnknown),
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProbeBusValue {
    #[serde(rename = "value")]
    pub value: BusLocation,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ProbedBus {
    ProbeBusValue(ProbeBusValue),
    ProbeUnknown(ProbeUnknown),
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProbeVersionValue {
    #[serde(rename = "value")]
    pub value: VersionValue,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ProbedVersion {
    ProbeVersionValue(ProbeVersionValue),
    ProbeUnknown(ProbeUnknown),
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProbeEpsValue {
    #[serde(rename = "value")]
    pub value: Vec<EpVersion>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ProbedEps {
    ProbeEpsValue(ProbeEpsValue),
    ProbeUnknown(ProbeUnknown),
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotProbed {
    #[serde(rename = "notProbed")]
    pub not_probed: ProbeFailure,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum WindowsMlEps {
    ProbeEpsValue(ProbeEpsValue),
    ProbeUnknown(ProbeUnknown),
    NotProbed(NotProbed),
}
/// Candidate: Settled by device enumeration and capability measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceEntry {
    #[serde(rename = "key")]
    pub key: String,
    #[serde(rename = "pciVendorId")]
    pub pci_vendor_id: String,
    #[serde(rename = "pciDeviceId")]
    pub pci_device_id: String,
    #[serde(rename = "pciSubsystemId")]
    pub pci_subsystem_id: String,
    #[serde(rename = "busLocation")]
    pub bus_location: ProbedBus,
    #[serde(rename = "arch")]
    pub arch: String,
    #[serde(rename = "vendor")]
    pub vendor: Vendor,
    #[serde(rename = "modelName")]
    pub model_name: String,
    #[serde(rename = "firstSeenAt")]
    pub first_seen_at: String,
    #[serde(rename = "lastSeenAt")]
    pub last_seen_at: String,
}
/// Candidate: Settled by device enumeration and capability measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeMapping {
    #[serde(rename = "key")]
    pub key: String,
    #[serde(rename = "luid")]
    pub luid: String,
    #[serde(rename = "dxgiOrdinal")]
    pub dxgi_ordinal: u32,
    #[serde(
        rename = "cudaOrdinal",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub cuda_ordinal: Option<u32>,
    #[serde(rename = "integrated")]
    pub integrated: bool,
    #[serde(rename = "dedicatedVideoMemoryBytes", with = "safe_u64")]
    pub dedicated_video_memory_bytes: u64,
    #[serde(rename = "sharedSystemMemoryBytes", with = "safe_u64")]
    pub shared_system_memory_bytes: u64,
    #[serde(rename = "driverVersion")]
    pub driver_version: ProbedString,
}
/// Candidate: Settled by device enumeration and capability measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Adapter {
    #[serde(rename = "key")]
    pub key: String,
    #[serde(rename = "pciVendorId")]
    pub pci_vendor_id: String,
    #[serde(rename = "pciDeviceId")]
    pub pci_device_id: String,
    #[serde(rename = "pciSubsystemId")]
    pub pci_subsystem_id: String,
    #[serde(rename = "busLocation")]
    pub bus_location: ProbedBus,
    #[serde(rename = "arch")]
    pub arch: String,
    #[serde(rename = "vendor")]
    pub vendor: Vendor,
    #[serde(rename = "modelName")]
    pub model_name: String,
    #[serde(rename = "firstSeenAt")]
    pub first_seen_at: String,
    #[serde(rename = "lastSeenAt")]
    pub last_seen_at: String,
    #[serde(rename = "luid")]
    pub luid: String,
    #[serde(rename = "dxgiOrdinal")]
    pub dxgi_ordinal: u32,
    #[serde(
        rename = "cudaOrdinal",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub cuda_ordinal: Option<u32>,
    #[serde(rename = "integrated")]
    pub integrated: bool,
    #[serde(rename = "dedicatedVideoMemoryBytes", with = "safe_u64")]
    pub dedicated_video_memory_bytes: u64,
    #[serde(rename = "sharedSystemMemoryBytes", with = "safe_u64")]
    pub shared_system_memory_bytes: u64,
    #[serde(rename = "driverVersion")]
    pub driver_version: ProbedString,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkipReason {
    #[serde(rename = "softwareAdapter")]
    SoftwareAdapter,
    #[serde(rename = "shadowCopy")]
    ShadowCopy,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkippedAdapter {
    #[serde(rename = "luid")]
    pub luid: String,
    #[serde(rename = "reason")]
    pub reason: SkipReason,
    #[serde(
        rename = "resolvesTo",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub resolves_to: Option<String>,
}
/// Candidate: Settled by device enumeration and capability measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProbeReport {
    #[serde(rename = "schema")]
    pub schema: String,
    #[serde(rename = "runId")]
    pub run_id: String,
    #[serde(rename = "probedAt")]
    pub probed_at: String,
    #[serde(rename = "osBuild")]
    pub os_build: String,
    #[serde(rename = "adapters")]
    pub adapters: Vec<Adapter>,
    #[serde(rename = "skipped")]
    pub skipped: Vec<SkippedAdapter>,
    #[serde(rename = "directMlDll")]
    pub direct_ml_dll: ProbedVersion,
    #[serde(rename = "windowsMlEps")]
    pub windows_ml_eps: WindowsMlEps,
    #[serde(rename = "vcRuntime")]
    pub vc_runtime: ProbedString,
}
/// Candidate: Settled by device enumeration and capability measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CapabilityKey {
    #[serde(rename = "deviceKey")]
    pub device_key: String,
    #[serde(rename = "lane")]
    pub lane: Lane,
    #[serde(rename = "modelHash")]
    pub model_hash: String,
    #[serde(rename = "precision")]
    pub precision: Precision,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verdict {
    #[serde(rename = "supported")]
    Supported,
    #[serde(rename = "unsupported")]
    Unsupported,
    #[serde(rename = "failed")]
    Failed,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TierResult {
    #[serde(rename = "nonFinite", with = "safe_u64")]
    pub non_finite: u64,
    #[serde(rename = "ok")]
    pub ok: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CapabilityTiers {
    #[serde(rename = "zero")]
    pub zero: TierResult,
    #[serde(rename = "tiny")]
    pub tiny: TierResult,
}
/// Candidate: Settled by device enumeration and capability measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeVersions {
    #[serde(rename = "driver")]
    pub driver: String,
    #[serde(rename = "ort")]
    pub ort: String,
    #[serde(rename = "ortApi")]
    pub ort_api: u32,
    #[serde(rename = "directMl", default, skip_serializing_if = "Option::is_none")]
    pub direct_ml: Option<String>,
    #[serde(rename = "ep", default, skip_serializing_if = "Option::is_none")]
    pub ep: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProbeEnd {
    #[serde(rename = "exitCode")]
    pub exit_code: String,
    #[serde(rename = "endClass")]
    pub end_class: EndClass,
}
/// Candidate: Settled by device enumeration and capability measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CapabilityResult {
    #[serde(rename = "key")]
    pub key: CapabilityKey,
    #[serde(rename = "verdict")]
    pub verdict: Verdict,
    #[serde(rename = "reason")]
    pub reason: ErrorObject,
    #[serde(rename = "tiers")]
    pub tiers: CapabilityTiers,
    #[serde(rename = "deviceUsed")]
    pub device_used: String,
    #[serde(rename = "laneUsed")]
    pub lane_used: Lane,
    #[serde(rename = "versions")]
    pub versions: RuntimeVersions,
    #[serde(rename = "measuredAt")]
    pub measured_at: String,
    #[serde(rename = "durationMs", with = "safe_u64")]
    pub duration_ms: u64,
    #[serde(rename = "probeEnd", default, skip_serializing_if = "Option::is_none")]
    pub probe_end: Option<ProbeEnd>,
}
/// Candidate: Settled by device enumeration and capability measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProbeMeasure {
    #[serde(rename = "key")]
    pub key: CapabilityKey,
    #[serde(rename = "modelPath")]
    pub model_path: String,
    #[serde(rename = "tiers")]
    pub tiers: Vec<TierName>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TierName {
    #[serde(rename = "zero")]
    Zero,
    #[serde(rename = "tiny")]
    Tiny,
}
/// Candidate: Settled by device enumeration and capability measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GpuFallback {
    #[serde(rename = "requested")]
    pub requested: CapabilityKey,
    #[serde(rename = "used")]
    pub used: CapabilityKey,
    #[serde(rename = "because")]
    pub because: ErrorObject,
}
/// Candidate: The draft omits this shape; this minimal definition is settled by service integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CapabilityCompleted {
    #[serde(rename = "taskId")]
    pub task_id: String,
    #[serde(rename = "result")]
    pub result: CapabilityResult,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum UsageScope {
    #[serde(rename = "all")]
    All,
    #[serde(rename = "statusBar")]
    StatusBar,
}
/// Candidate: Settled by hardware sampling and visible-window measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HwSubscribe {
    #[serde(rename = "windowId")]
    pub window_id: String,
    #[serde(rename = "cadenceMs")]
    pub cadence_ms: u32,
    #[serde(rename = "scope")]
    pub scope: UsageScope,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubscriptionId {
    #[serde(rename = "subscriptionId")]
    pub subscription_id: String,
}
/// Candidate: Unavailable nullable draft values use omitted optional fields under the common wire rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageLoad {
    #[serde(rename = "totalPct")]
    pub total_pct: f64,
    #[serde(rename = "appPct", default, skip_serializing_if = "Option::is_none")]
    pub app_pct: Option<f64>,
    #[serde(rename = "otherPct", default, skip_serializing_if = "Option::is_none")]
    pub other_pct: Option<f64>,
    #[serde(
        rename = "busiestEngine",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub busiest_engine: Option<String>,
}
/// Candidate: Unavailable nullable draft values use omitted optional fields under the common wire rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageMemory {
    #[serde(rename = "usedBytes", with = "safe_u64")]
    pub used_bytes: u64,
    #[serde(rename = "totalBytes", with = "safe_u64")]
    pub total_bytes: u64,
    #[serde(
        rename = "appBytes",
        default,
        skip_serializing_if = "Option::is_none",
        with = "safe_u64_option"
    )]
    pub app_bytes: Option<u64>,
    #[serde(rename = "shared")]
    pub shared: bool,
    #[serde(
        rename = "sharedLimitBytes",
        default,
        skip_serializing_if = "Option::is_none",
        with = "safe_u64_option"
    )]
    pub shared_limit_bytes: Option<u64>,
}
/// Candidate: Settled by device enumeration and capability measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageDevice {
    #[serde(rename = "device")]
    pub device: String,
    #[serde(rename = "shortName")]
    pub short_name: String,
    #[serde(rename = "load")]
    pub load: UsageLoad,
    #[serde(rename = "memory")]
    pub memory: UsageMemory,
    #[serde(
        rename = "unavailable",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub unavailable: Option<ErrorObject>,
}
/// Candidate: Settled by device enumeration and capability measurements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HwUsage {
    #[serde(rename = "sampledAtQpc", with = "safe_i64")]
    pub sampled_at_qpc: i64,
    #[serde(rename = "windowMs")]
    pub window_ms: u32,
    #[serde(rename = "devices")]
    pub devices: Vec<UsageDevice>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClockReaderStats {
    #[serde(rename = "reads", with = "safe_u64")]
    pub reads: u64,
    #[serde(rename = "retries", with = "safe_u64")]
    pub retries: u64,
    #[serde(rename = "badSequence", with = "safe_u64")]
    pub bad_sequence: u64,
    #[serde(rename = "badChecksum", with = "safe_u64")]
    pub bad_checksum: u64,
    #[serde(rename = "kept", with = "safe_u64")]
    pub kept: u64,
    #[serde(rename = "lastGoodAgeMs")]
    pub last_good_age_ms: f64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QpcMapping {
    #[serde(rename = "offsetQpc", with = "safe_i64")]
    pub offset_qpc: i64,
    #[serde(rename = "rttUs")]
    pub rtt_us: f64,
}
mod safe_i64 {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    fn valid(n: i64) -> bool {
        (-9007199254740991..=9007199254740991).contains(&n)
    }
    pub fn serialize<S: Serializer>(v: &i64, s: S) -> Result<S::Ok, S::Error> {
        if !valid(*v) {
            return Err(serde::ser::Error::custom(
                "IPC_FRAME_MALFORMED: integer outside safe JSON range",
            ));
        }
        v.serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
        let v = <i64>::deserialize(d)?;
        if !valid(v) {
            return Err(serde::de::Error::custom(
                "IPC_FRAME_MALFORMED: integer outside safe JSON range",
            ));
        }
        Ok(v)
    }
}
mod safe_i64_option {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    fn valid(n: i64) -> bool {
        (-9007199254740991..=9007199254740991).contains(&n)
    }
    pub fn serialize<S: Serializer>(v: &Option<i64>, s: S) -> Result<S::Ok, S::Error> {
        if v.is_some_and(|n| !valid(n)) {
            return Err(serde::ser::Error::custom(
                "IPC_FRAME_MALFORMED: integer outside safe JSON range",
            ));
        }
        v.serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
        let v = <Option<i64>>::deserialize(d)?;
        if v.is_some_and(|n| !valid(n)) {
            return Err(serde::de::Error::custom(
                "IPC_FRAME_MALFORMED: integer outside safe JSON range",
            ));
        }
        Ok(v)
    }
}
mod safe_u64 {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    fn valid(n: u64) -> bool {
        n <= 9007199254740991
    }
    pub fn serialize<S: Serializer>(v: &u64, s: S) -> Result<S::Ok, S::Error> {
        if !valid(*v) {
            return Err(serde::ser::Error::custom(
                "IPC_FRAME_MALFORMED: integer outside safe JSON range",
            ));
        }
        v.serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
        let v = <u64>::deserialize(d)?;
        if !valid(v) {
            return Err(serde::de::Error::custom(
                "IPC_FRAME_MALFORMED: integer outside safe JSON range",
            ));
        }
        Ok(v)
    }
}
mod safe_u64_option {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    fn valid(n: u64) -> bool {
        n <= 9007199254740991
    }
    pub fn serialize<S: Serializer>(v: &Option<u64>, s: S) -> Result<S::Ok, S::Error> {
        if v.is_some_and(|n| !valid(n)) {
            return Err(serde::ser::Error::custom(
                "IPC_FRAME_MALFORMED: integer outside safe JSON range",
            ));
        }
        v.serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
        let v = <Option<u64>>::deserialize(d)?;
        if v.is_some_and(|n| !valid(n)) {
            return Err(serde::de::Error::custom(
                "IPC_FRAME_MALFORMED: integer outside safe JSON range",
            ));
        }
        Ok(v)
    }
}
