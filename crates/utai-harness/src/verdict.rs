// SPDX-License-Identifier: GPL-3.0-or-later
//! Byte rules operate on counted ends, independently of the JSONL reader.
use crate::{Deadline, Result, finding::Finding, logs::Line};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use utai_protocol::{
    constants::CONTROL_TRAFFIC_BYTES_PER_SEC,
    types::{MethodStats, SessionStatsResult},
};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pair(pub String, pub String);
impl Pair {
    pub fn new(a: &str, b: &str) -> Self {
        if a <= b {
            Self(a.into(), b.into())
        } else {
            Self(b.into(), a.into())
        }
    }
    pub fn name(&self) -> String {
        format!("{}<->{}", self.0, self.1)
    }
}
#[derive(Clone, Debug)]
pub struct MethodLimit {
    pub base: u64,
    pub paths: u64,
    pub per_member: u64,
    pub measured: bool,
}
impl MethodLimit {
    pub fn ceiling(&self, path_json_bytes: u64, members: u64) -> u64 {
        self.base
            .saturating_add(self.paths.saturating_mul(path_json_bytes))
            .saturating_add(self.per_member.saturating_mul(members))
    }
}
#[derive(Clone, Debug)]
pub struct LinkRule {
    pub methods: BTreeMap<String, MethodLimit>,
    pub required: BTreeSet<String>,
}
pub type Table = BTreeMap<Pair, LinkRule>;
/// Methods whose ceilings come from their source and not from runs.
const NOT_MEASURED: [&str; 6] = [
    "session.done",
    "session.shutdown",
    "engine.describe",
    "proc.started",
    "proc.ended",
    "proc.restarting",
];
/// What the guardian tells core of an end, without its two paths: 2048 bytes for the other fields, and the 20 lines of
/// `lastLogLines`, each at most 8 KiB with the time at which the guardian read it and a space in front (30 bytes), and
/// its prefix, both marks, quotes and comma (29 bytes). Text that is no UTF-8 or that JSON escapes can exceed it.
const PROC_ENDED_BASE: u64 = 2048 + 20 * (8 * 1024 + utai_log::TIMESTAMP_BYTES as u64 + 1 + 29);
/// Room for a coded error: while audio stays off, core refuses a play or an export with the error of its end, for example
/// 437 bytes with a PROC_START_FAILED whose cleanup failed too. Only a client of core gets that answer, and no run has
/// measured it.
pub const REFUSAL_BASE: u64 = 704;
/// What a client asks of core that needs audio.
const REFUSABLE: [&str; 2] = ["transport.command", "export.start"];
/// The rule of a link of a client of core: its requests for audio have the room of a refusal and are not measured.
fn with_refusals(mut rule: LinkRule) -> LinkRule {
    for method in REFUSABLE {
        if let Some(limit) = rule.methods.get_mut(method) {
            limit.base = limit.base.max(REFUSAL_BASE);
            limit.measured = false;
        }
    }
    rule
}
fn rule(entries: &[(&str, u64, u64)], required: &[&str], measured: bool) -> LinkRule {
    LinkRule {
        methods: entries
            .iter()
            .map(|(method, paths, per_member)| {
                (
                    (*method).into(),
                    MethodLimit {
                        base: match *method {
                            "session.hello" => 600,
                            "session.heartbeat" => 180,
                            "session.done" | "session.shutdown" => 128,
                            "diag.jobMembers" => 128,
                            "diag.kill" => 256,
                            "engine.loadProject" => 1120,
                            "transport.command" => 208,
                            "transport.stateChanged" => 256,
                            "transport.position" => 192,
                            "transport.stopAll" => 160,
                            "export.run" => 528,
                            "export.progress" => 304,
                            "export.finished" => 256,
                            "doc.newTestProject" => 336,
                            "doc.changed" => 160,
                            "engine.status" => 432,
                            "export.start" => 304,
                            // Room for a coded error: the page asks at its start, and core may not be there yet.
                            "settings.get" | "doc.getSnapshot" => 1024,
                            "task.updated" => 592,
                            "proc.started" => 304,
                            "proc.restarting" => 288,
                            "proc.ended" => PROC_ENDED_BASE,
                            _ => 2048,
                        },
                        paths: *paths,
                        per_member: *per_member,
                        measured: measured && !NOT_MEASURED.contains(method),
                    },
                )
            })
            .collect(),
        required: required.iter().map(|s| (*s).into()).collect(),
    }
}
/// Source-derived allow-lists, with ceilings measured in three ordinary diagnostic runs.
pub fn table() -> Table {
    let mut table = BTreeMap::new();
    table.insert(
        Pair::new("core", "audio"),
        rule(
            &[
                ("session.hello", 0, 0), // core: Connection::client in core/links.rs::audio.
                ("engine.describe", 2, 0), // core: runtime.rs::audio_linked; the paths of one export that went on.
                ("engine.loadProject", 1, 0), // core: runtime.rs::load.
                ("transport.command", 0, 0), // core: runtime.rs::request and forward.
                ("transport.stateChanged", 0, 0), // audio: Runtime::transport and output-loss handling.
                ("transport.position", 0, 0),     // audio: runtime.rs::tell_position.
                ("export.run", 2, 0), // core: runtime.rs::start_export; target and temporary paths.
                ("export.progress", 0, 0), // audio: export worker messages, runtime dispatcher.
                ("export.finished", 0, 0), // audio: export worker terminal result.
            ],
            &[
                "session.hello",
                "engine.describe",
                "engine.loadProject",
                "transport.command",
                "transport.stateChanged",
                "export.run",
                "export.finished",
            ],
            true,
        ),
    );
    table.insert(
        Pair::new("core", "test"),
        with_refusals(rule(
            &[
                ("session.hello", 0, 0),          // test: Client::connect.
                ("doc.newTestProject", 1, 0),     // test: wavPlayback request.
                ("doc.changed", 0, 0),            // core: document replacement broadcast.
                ("engine.status", 0, 0), // core: retained engine status and audio-link changes.
                ("transport.command", 0, 0), // test: play, seek, stop.
                ("transport.stateChanged", 0, 0), // core: unchanged audio broadcast.
                ("export.start", 1, 0),  // test: float32 export request.
                ("task.updated", 0, 0),  // core: task creation, progress, completion.
            ],
            &[
                "session.hello",
                "doc.newTestProject",
                "transport.command",
                "transport.stateChanged",
                "export.start",
                "task.updated",
            ],
            true,
        )),
    );
    for peer in ["core", "audio"] {
        let mut methods = vec![
            ("session.hello", 0, 0),     // core/audio: guardian connection startup.
            ("session.heartbeat", 0, 0), // core/audio: dispatcher heartbeat timer.
            ("session.shutdown", 0, 0),  // guardian: runtime.rs::tell_to_end.
            ("session.done", 0, 0),      // core/audio: orderly shutdown.
        ];
        if peer == "core" {
            methods.extend([
                ("proc.started", 0, 0), // guardian: runtime.rs::created, and the state when core is ready.
                ("proc.ended", 2, 0), // guardian: runtime.rs::end and ::look_for_late_ends; dumpPath and stdioLogPath.
                ("proc.restarting", 0, 0), // guardian: runtime.rs::decide.
            ]);
        }
        // guardian: runtime.rs::stop_playback. To audio also runtime.rs::audio_linked, always, and to core only what no audio
        // process took.
        methods.push(("transport.stopAll", 0, 0));
        let mut required = vec!["session.hello"];
        if peer == "audio" {
            required.push("transport.stopAll");
        }
        table.insert(Pair::new("guardian", peer), rule(&methods, &required, true));
    }
    table.insert(
        Pair::new("guardian", "shell"),
        rule(
            &[
                ("session.hello", 0, 0),       // shell: guardian.rs::connect.
                ("session.heartbeat", 0, 0),   // shell: guardian.rs, the timer of the main thread.
                ("session.done", 0, 0),        // shell: guardian.rs::say_goodbye.
                ("shell.ready", 0, 0),         // shell: views.rs::page_loaded.
                ("shell.pinCheck", 6, 0), // shell: views.rs::check_engine; two modules, the browser process, three folders.
                ("shell.refused", 1, 0),  // shell: main.rs, Refusal::last_words.
                ("shell.rendererGone", 0, 0), // shell: wire.rs::process_failed.
                ("proc.ended", 2, 0), // guardian: as to core, but only of a core that stays off.
                ("shell.windowsBefore", 0, 0), // shell: guardian.rs::windows_before.
                ("shell.windows", 0, 0), // shell: views.rs::tell_windows; about 170 bytes for a window of the slice page.
            ],
            &["session.hello"],
            false,
        ),
    );
    table.insert(
        Pair::new("guardian", "test"),
        rule(
            &[
                ("session.hello", 0, 0),     // test: diagnostic client.
                ("session.heartbeat", 0, 0), // test: optional liveness notification.
                ("session.done", 0, 0),      // test: optional completion notification.
                ("diag.jobMembers", 0, 320), // test: repeated membership capture; guardian answers each identity.
                ("diag.kill", 0, 0),         // test: orderly link shutdown sequence.
            ],
            &["session.hello", "diag.jobMembers", "diag.kill"],
            true,
        ),
    );
    table.insert(
        Pair::new("core", "shell"),
        with_refusals(rule(
            &[
                ("session.hello", 0, 0),          // shell: core connection startup.
                ("transport.command", 0, 0), // shell: ui/test-pages/slice/SlicePage.tsx play, pause and stop.
                ("export.start", 1, 0),      // shell: same page's export.
                ("settings.get", 0, 0),      // shell: same page asks for its language.
                ("doc.getSnapshot", 2, 0), // shell: same page asks for the document and what became of its file.
                ("task.list", 0, 0), // shell: same page asks how the exports are after each new link.
                ("engine.status", 0, 0), // core: status sent to every client.
                ("doc.changed", 0, 0), // core: document broadcast, including harness-made projects.
                ("transport.stateChanged", 0, 0), // core: audio state broadcast.
                ("task.updated", 0, 0), // core: export task broadcast.
            ],
            &[
                "session.hello",
                "transport.command",
                "transport.stateChanged",
                "export.start",
                "task.updated",
            ],
            false,
        )),
    );
    table
}

#[derive(Clone, Debug)]
pub struct ExpectedEnd {
    pub pair: Pair,
    pub end: String,
    pub peer_pid: u32,
    pub required: Option<BTreeSet<String>>,
}
impl ExpectedEnd {
    pub fn new(a: &str, b: &str, end: &str, peer_pid: u32) -> Self {
        Self {
            pair: Pair::new(a, b),
            end: end.into(),
            peer_pid,
            required: None,
        }
    }
}
#[derive(Clone, Debug)]
pub struct CountedEnd {
    pub pair: Option<Pair>,
    pub end: String,
    pub peer_pid: Option<u32>,
    pub file: String,
    pub line: usize,
    pub stats: Option<SessionStatsResult>,
    pub uncounted_frames: Option<u64>,
    pub uncounted_bytes: Option<u64>,
    pub unsent_frames: Option<u64>,
    pub inbound_waits: Option<u64>,
    pub discarded_events: Option<u64>,
    pub panicked_threads: Option<u64>,
    pub invalid_fields: Vec<String>,
    pub seconds: Option<f64>,
}
impl CountedEnd {
    fn finding(&self, code: &str, detail: impl Into<String>, method: Option<&str>) -> Finding {
        let mut finding = Finding::new(code, detail).location(&self.file, self.line, "link.stats");
        finding.end = Some(self.end.clone());
        finding.link = self.pair.as_ref().map(Pair::name);
        finding.method = method.map(str::to_string);
        finding
    }
}

/// JSONL is one adapter. Unknown fields such as shell generation are deliberately retained by neither adapter nor rules.
pub fn read(lines: &[Line], expected: &[ExpectedEnd]) -> Vec<CountedEnd> {
    let mut first: BTreeMap<String, i64> = BTreeMap::new();
    for line in lines {
        if let (Some(role), Some(t)) = (
            line.value["role"].as_str(),
            line.value["t"].as_str().and_then(timestamp_ms),
        ) {
            first
                .entry(role.into())
                .and_modify(|old| *old = (*old).min(t))
                .or_insert(t);
        }
    }
    lines
        .iter()
        .filter(|line| line.value["evt"] == "link.stats")
        .map(|line| {
            let fields = &line.value["f"];
            let end = line.value["role"].as_str().unwrap_or("unknown").to_string();
            let peer = fields["peer"].as_str();
            let peer_pid = fields["peerPid"]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok());
            let mut invalid_fields = Vec::new();
            if peer.is_none() {
                invalid_fields.push("peer".into());
            }
            if peer_pid.is_none() {
                invalid_fields.push("peerPid".into());
            }
            let mut number = |key: &str| {
                let n = fields[key].as_u64();
                if n.is_none() {
                    invalid_fields.push(key.into());
                }
                n
            };
            let uncounted_frames = number("uncountedFrames");
            let uncounted_bytes = number("uncountedBytes");
            let unsent_frames = number("unsentFrames");
            let inbound_waits = number("inboundWaits");
            let discarded_events = number("discardedEvents");
            let panicked_threads = number("panickedThreads");
            let stats = serde_json::from_value(fields["stats"].clone()).ok();
            if stats.is_none() {
                invalid_fields.push("stats".into());
            }
            // A malformed identity field is a field finding, without a cascading missing-link finding.
            let pair = peer.map(|peer| Pair::new(&end, peer)).or_else(|| {
                expected
                    .iter()
                    .find(|e| e.end == end && Some(e.peer_pid) == peer_pid)
                    .map(|e| e.pair.clone())
            });
            let seconds = line.value["t"]
                .as_str()
                .and_then(timestamp_ms)
                .zip(first.get(&end))
                .map(|(end, start)| (end - start) as f64 / 1000.0)
                .filter(|s| *s > 0.0);
            CountedEnd {
                pair,
                end,
                peer_pid,
                file: line.file.clone(),
                line: line.number,
                stats,
                uncounted_frames,
                uncounted_bytes,
                unsent_frames,
                inbound_waits,
                discarded_events,
                panicked_threads,
                invalid_fields,
                seconds,
            }
        })
        .collect()
}

pub struct Context {
    pub tap_frames: u64,
    pub path_json_bytes: u64,
    pub members: u64,
}
pub struct Verdict {
    pub rows: Vec<Value>,
    pub links: Vec<Value>,
    pub findings: Vec<Finding>,
}
pub fn judge(
    ends: &[CountedEnd],
    expected: &[ExpectedEnd],
    table: &Table,
    context: &Context,
    wait: &Deadline,
) -> Result<Verdict> {
    if ends.is_empty() {
        return Err(wait.fail("empty counted-end input"));
    }
    if expected.is_empty() {
        return Err(wait.fail("empty expected-link list"));
    }
    let shell_pair = Pair::new("core", "shell");
    if expected.iter().any(|e| e.pair == shell_pair)
        && !expected
            .iter()
            .any(|e| e.pair == shell_pair && e.end == "core")
    {
        return Err(wait.fail("the core end must be required for a shell link"));
    }
    let budget = u128::from(context.tap_frames) * 8 * 5 / 100;
    let mut verdict = Verdict {
        rows: vec![],
        links: vec![],
        findings: vec![],
    };
    if context.tap_frames == 0 {
        verdict.findings.push(Finding::new(
            "LINK_BUDGET_INPUT",
            "zero played frames cannot prove a byte budget",
        ));
    }
    for required in expected {
        let matching = ends
            .iter()
            .filter(|end| {
                end.end == required.end
                    && (end.peer_pid == Some(required.peer_pid)
                        || (end.pair.as_ref() == Some(&required.pair)
                            && end.invalid_fields.iter().any(|f| f == "peerPid")))
            })
            .count();
        if matching != 1 {
            let mut finding = Finding::new(
                if matching == 0 {
                    "LINK_MISSING"
                } else {
                    "LINK_DUPLICATE"
                },
                format!(
                    "expected one link.stats for peerPid {}, found {matching}",
                    required.peer_pid
                ),
            );
            finding.link = Some(required.pair.name());
            finding.end = Some(required.end.clone());
            verdict.findings.push(finding);
        }
    }
    for end in ends {
        if !end.invalid_fields.is_empty() {
            verdict.findings.push(end.finding(
                "LINK_FIELDS",
                format!(
                    "missing or invalid fields: {}",
                    end.invalid_fields.join(", ")
                ),
                None,
            ));
        }
        for (value, code, key) in [
            (
                end.uncounted_frames,
                "LINK_UNCOUNTED_FRAMES",
                "uncountedFrames",
            ),
            (
                end.uncounted_bytes,
                "LINK_UNCOUNTED_BYTES",
                "uncountedBytes",
            ),
            (
                end.panicked_threads,
                "LINK_PANICKED_THREADS",
                "panickedThreads",
            ),
        ] {
            if value.is_some_and(|v| v != 0) {
                verdict
                    .findings
                    .push(end.finding(code, format!("{key} is not zero"), None));
            }
        }
        let Some(pair) = &end.pair else { continue };
        let Some(rule) = table.get(pair) else {
            verdict.findings.push(end.finding(
                "LINK_UNKNOWN_PAIR",
                "pair of roles has no rule",
                None,
            ));
            continue;
        };
        let Some(stats) = &end.stats else { continue };
        let required = expected
            .iter()
            .find(|e| e.end == end.end && e.pair == *pair && Some(e.peer_pid) == end.peer_pid)
            .and_then(|e| e.required.as_ref())
            .unwrap_or(&rule.required);
        let missing: Vec<_> = required
            .iter()
            .filter(|method| {
                stats
                    .by_method
                    .get(*method)
                    .is_none_or(|s| s.msgs_in == 0 && s.msgs_out == 0)
            })
            .cloned()
            .collect();
        if !missing.is_empty() {
            verdict.findings.push(end.finding(
                "LINK_REQUIRED",
                format!(
                    "required methods counted no message: {}",
                    missing.join(", ")
                ),
                None,
            ));
        }
        let mut bytes = 0_u128;
        for (method, row) in &stats.by_method {
            bytes += u128::from(row.bytes_in) + u128::from(row.bytes_out);
            let ceiling = if matches!(method.as_str(), "<unknown>" | "<protocol>") {
                None
            } else {
                rule.methods
                    .get(method)
                    .map(|limit| limit.ceiling(context.path_json_bytes, context.members))
            };
            if ceiling.is_none() {
                verdict.findings.push(end.finding(
                    "LINK_METHOD",
                    "method is not allowed on this link",
                    Some(method),
                ));
            } else if ceiling.is_some_and(|ceiling| row.max_bytes > ceiling) {
                verdict.findings.push(end.finding(
                    "LINK_CEILING",
                    format!(
                        "largest message {} exceeds ceiling {}",
                        row.max_bytes,
                        ceiling.unwrap_or(0)
                    ),
                    Some(method),
                ));
            }
            verdict.rows.push(json!({"link":pair.name(),"end":end.end,"file":end.file,"line":end.line,"method":method,
                "msgsIn":row.msgs_in,"bytesIn":row.bytes_in,"msgsOut":row.msgs_out,"bytesOut":row.bytes_out,"maxBytes":row.max_bytes,"ceiling":ceiling,
                "measured":rule.methods.get(method).map(|m| m.measured).unwrap_or(false)}));
        }
        if context.tap_frames != 0 && bytes > budget {
            verdict.findings.push(end.finding(
                "LINK_BUDGET",
                format!("{bytes} body bytes exceed budget {budget}"),
                None,
            ));
        }
        verdict.links.push(json!({"link":pair.name(),"end":end.end,"totalBytes":bytes.to_string(),"budget":budget.to_string(),
            "bytesPerSecond":end.seconds.map(|seconds| bytes as f64 / seconds), "rateBasis":"process log span", "CONTROL_TRAFFIC_BYTES_PER_SEC":CONTROL_TRAFFIC_BYTES_PER_SEC,
            "unsentFrames":end.unsent_frames,"inboundWaits":end.inbound_waits,"discardedEvents":end.discarded_events}));
    }
    Ok(verdict)
}

pub fn timestamp_ms(t: &str) -> Option<i64> {
    let number = |range: std::ops::Range<usize>| t.get(range)?.parse::<i64>().ok();
    if t.len() != 29
        || t.get(4..5)? != "-"
        || t.get(7..8)? != "-"
        || t.get(10..11)? != "T"
        || t.get(19..20)? != "."
    {
        return None;
    }
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second, millis) = (
        number(11..13)?,
        number(14..16)?,
        number(17..19)?,
        number(20..23)?,
    );
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let months = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=12).contains(&month)
        || !(1..=months[(month - 1) as usize]).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let before = year - 1;
    let days = before * 365 + before / 4 - before / 100
        + before / 400
        + months[..(month - 1) as usize].iter().sum::<i64>()
        + day
        - 1;
    let offset = number(24..26)? * 60 + number(27..29)?;
    let offset = match t.get(23..24)? {
        "+" => offset,
        "-" => -offset,
        _ => return None,
    };
    Some((((days * 24 + hour) * 60 + minute - offset) * 60 + second) * 1000 + millis)
}

/// Convenient construction for adapters that already decoded a stats table.
pub fn counted(
    pair: Pair,
    end: &str,
    peer_pid: u32,
    methods: BTreeMap<String, MethodStats>,
) -> CountedEnd {
    CountedEnd {
        pair: Some(pair),
        end: end.into(),
        peer_pid: Some(peer_pid),
        file: "third-source".into(),
        line: 1,
        stats: Some(SessionStatsResult {
            since_qpc: 1,
            by_method: methods,
        }),
        uncounted_frames: Some(0),
        uncounted_bytes: Some(0),
        unsent_frames: Some(0),
        inbound_waits: Some(0),
        discarded_events: Some(0),
        panicked_threads: Some(0),
        invalid_fields: vec![],
        seconds: Some(1.0),
    }
}
