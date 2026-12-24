// SPDX-License-Identifier: GPL-3.0-or-later
//! Shell-page counts are another adapter for the harness's counted-end judge.
use crate::{Check, Error, Status};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use utai_harness::{
    Deadline,
    finding::Finding,
    logs::Line,
    verdict::{
        self, Context, CountedEnd, ExpectedEnd, LinkRule, MethodLimit, Pair, Table, Verdict,
    },
};

pub fn table() -> Table {
    let mut table = verdict::table();
    let test = &table[&Pair::new("core", "test")];
    let shell = &table[&Pair::new("core", "shell")];
    let settings = shell.methods["settings.get"].base;
    let snapshot = shell.methods["doc.getSnapshot"].base;
    let tasks = shell.methods["task.list"].base;
    // Room for the coded error with which core refuses a play or an export while audio stays off.
    let transport = shell.methods["transport.command"].base;
    let export = shell.methods["export.start"].base.max(334);
    let mut methods = BTreeMap::new();
    for (name, base, paths) in [
        ("shell.qpcSync", 188, 0), // page: shellBridge.ts clock resync; relay.rs answers it.
        ("shell.openWindow", 236, 0), // page: SlicePage.tsx open-window; hop.rs routes to shell.
        // shell: core_relay.rs tells how the link is, with the coded error for which there is none.
        ("shell.coreLink", 1024, 0),
        ("transport.command", transport, 0), // page: SlicePage.tsx play/pause/stop; hop.rs TO_CORE.
        ("transport.stateChanged", 234, 0),  // core: hop.rs FROM_CORE, fanned out by views.rs.
        ("export.start", export, 1), // page: SlicePage.tsx float WAV export; hop.rs TO_CORE.
        ("settings.get", settings, 0), // page: language.ts of the slice page; hop.rs TO_CORE.
        ("doc.getSnapshot", snapshot, 2), // page: document.ts of the slice page; hop.rs TO_CORE.
        ("task.list", tasks, 0),     // page: core.ts of the slice page; hop.rs TO_CORE.
        ("task.updated", test.methods["task.updated"].base, 0), // core: hop.rs FROM_CORE.
        ("engine.status", test.methods["engine.status"].base, 0), // core: hop.rs FROM_CORE.
        ("doc.changed", test.methods["doc.changed"].base, 0), // core: hop.rs FROM_CORE.
    ] {
        methods.insert(
            name.into(),
            MethodLimit {
                base,
                paths,
                per_member: 0,
                measured: false,
            },
        );
    }
    table.insert(
        Pair::new("shell", "page"),
        LinkRule {
            methods,
            required: required(&[
                "shell.qpcSync",
                "shell.coreLink",
                "transport.command",
                "transport.stateChanged",
                "export.start",
                "task.updated",
            ]),
        },
    );
    table
}
pub fn required(methods: &[&str]) -> BTreeSet<String> {
    methods.iter().map(|name| (*name).into()).collect()
}

#[derive(Clone, Debug)]
pub struct PageExpected {
    pub window: String,
    pub engine: u32,
    pub ordinal: u32,
    pub required: BTreeSet<String>,
}
impl PageExpected {
    /// A page that needs these methods, and `shell.coreLink`: the shell tells each page of the link with its first
    /// message, also one that starts while the link stays as it is.
    pub fn new(window: &str, engine: u32, ordinal: u32, methods: &[&str]) -> Self {
        let mut required = required(methods);
        required.insert("shell.coreLink".into());
        Self {
            window: window.into(),
            engine,
            ordinal,
            required,
        }
    }
    pub fn expected(&self) -> Result<ExpectedEnd, Error> {
        let mut end = ExpectedEnd::new(
            "shell",
            "page",
            "shell",
            page_peer(&self.window, self.engine, self.ordinal)?,
        );
        end.required = Some(self.required.clone());
        Ok(end)
    }
}
/// Pack three bounded indices plus a low discriminator into a numeric peer id.
/// An ordinal is necessary because renderer reloads end several pages of the
/// same engine/window. This number is an adapter identity, never an OS pid.
pub fn page_peer(window: &str, engine: u32, ordinal: u32) -> Result<u32, Error> {
    let window = if window == "main" {
        1
    } else {
        window
            .strip_prefix('w')
            .and_then(|value| value.parse::<u32>().ok())
            .filter(|value| *value >= 2)
            .ok_or_else(|| Error::data("page identity", "main or numbered window id"))?
    };
    if !(1..=1023).contains(&window)
        || !(1..=1023).contains(&engine)
        || !(1..=1023).contains(&ordinal)
    {
        return Err(Error::data(
            "page identity",
            "window, engine and page indices in 1..1023",
        ));
    }
    Ok(window << 22 | engine << 12 | ordinal << 2 | 1)
}
pub struct Pages {
    pub ends: Vec<CountedEnd>,
    pub expected: Vec<ExpectedEnd>,
    pub findings: Vec<Finding>,
    pub records: Vec<Value>,
}
pub fn read(lines: &[Line], expected: &[PageExpected]) -> Result<Pages, Error> {
    let expected_ends = expected
        .iter()
        .map(PageExpected::expected)
        .collect::<Result<Vec<_>, _>>()?;
    let mut result = Pages {
        ends: Vec::new(),
        expected: expected_ends,
        findings: Vec::new(),
        records: Vec::new(),
    };
    let mut engines = BTreeMap::<String, u32>::new();
    let mut ordinals = BTreeMap::<(String, u32), u32>::new();
    let mut counts = BTreeMap::<String, usize>::new();
    let first = lines
        .iter()
        .filter(|line| line.value["role"] == "shell")
        .filter_map(|line| line.value["t"].as_str().and_then(verdict::timestamp_ms))
        .min();
    for line in lines.iter().filter(|line| line.value["role"] == "shell") {
        let fields = &line.value["f"];
        if line.value["evt"] == "window.opened" {
            if let (Some(window), Some(engine)) = (
                fields["window"].as_str(),
                fields["engine"]
                    .as_u64()
                    .and_then(|value| u32::try_from(value).ok()),
            ) {
                engines.insert(window.into(), engine);
            }
            continue;
        }
        let (window, engine) = match line.value["evt"].as_str() {
            Some("page.replaced") => {
                let (window, engine) = fields["view"]
                    .as_str()
                    .and_then(|view| view.rsplit_once(':'))
                    .ok_or_else(|| {
                        Error::data("page count reader", "view with window and engine")
                    })?;
                let engine = engine
                    .parse::<u32>()
                    .map_err(|_| Error::data("page count reader", "numeric engine in view"))?;
                (window.to_string(), engine)
            }
            Some("window.closed") => {
                let window = fields["window"]
                    .as_str()
                    .ok_or_else(|| Error::data("page count reader", "window id"))?;
                (window.to_string(), *engines.get(window).unwrap_or(&1))
            }
            _ => continue,
        };
        engines
            .entry(window.clone())
            .and_modify(|value| *value = (*value).max(engine))
            .or_insert(engine);
        let ordinal = ordinals.entry((window.clone(), engine)).or_default();
        *ordinal += 1;
        let peer = page_peer(&window, engine, *ordinal)?;
        *counts.entry(window.clone()).or_default() += 1;
        let mut invalid = Vec::new();
        let stats = if fields["stats"].is_null() {
            if result.expected.iter().any(|end| end.peer_pid == peer) {
                result.findings.push(
                    Finding::new(
                        "PAGE_STATS_NULL",
                        "a page was expected but the shell reported no page counters",
                    )
                    .location(&line.file, line.number, "stats"),
                );
            }
            None
        } else {
            match serde_json::from_value(fields["stats"].clone()) {
                Ok(stats) => Some(stats),
                Err(_) => {
                    invalid.push("stats".into());
                    None
                }
            }
        };
        let seconds = line.value["t"]
            .as_str()
            .and_then(verdict::timestamp_ms)
            .zip(first)
            .map(|(end, start)| (end - start) as f64 / 1000.0)
            .filter(|seconds| *seconds > 0.0);
        result.ends.push(CountedEnd {
            pair: Some(Pair::new("shell", "page")),
            end: "shell".into(),
            peer_pid: Some(peer),
            file: line.file.clone(),
            line: line.number,
            stats,
            uncounted_frames: None,
            uncounted_bytes: None,
            unsent_frames: None,
            inbound_waits: None,
            discarded_events: None,
            panicked_threads: None,
            invalid_fields: invalid,
            seconds,
        });
        result.records.push(json!({"window":window,"engine":engine,"ordinal":ordinal,"peerPid":peer,"event":line.value["evt"],"missedNotifications":fields.get("missedNotifications"),
            "uncountedFrames":null,"uncountedBytes":null,"panickedThreads":null,"counterAvailability":"not reported"}));
    }
    for (window, count) in counts {
        let wanted = expected.iter().filter(|page| page.window == window).count();
        if count > wanted {
            result.findings.push(Finding::new(
                "PAGE_END_COUNT",
                format!("window {window} ended {count} pages, expected {wanted}"),
            ));
        }
    }
    Ok(result)
}
pub fn expected_process_links(core: u32, audio: u32, shell: u32, test: u32) -> Vec<ExpectedEnd> {
    let mut ends = vec![
        ExpectedEnd::new("core", "audio", "core", audio),
        ExpectedEnd::new("core", "test", "core", test),
        ExpectedEnd::new("guardian", "audio", "guardian", audio),
        ExpectedEnd::new("guardian", "core", "guardian", core),
        ExpectedEnd::new("guardian", "test", "guardian", test),
        ExpectedEnd::new("core", "shell", "core", shell),
        ExpectedEnd::new("core", "shell", "shell", core),
    ];
    ends[1].required = Some(required(&[
        "session.hello",
        "doc.newTestProject",
        "transport.stateChanged",
        "task.updated",
    ]));
    // The test ends nothing: the goodbye of the shell does.
    ends[4].required = Some(required(&["session.hello", "diag.jobMembers"]));
    ends
}
/// The guardian's end of its link with a shell that came on the screen and was closed by its user. The shell's own end is
/// in no log.
pub fn expected_shell_session(shell: u32) -> ExpectedEnd {
    let mut end = ExpectedEnd::new("guardian", "shell", "guardian", shell);
    end.required = Some(required(&[
        "session.hello",
        "session.heartbeat",
        "shell.pinCheck",
        "shell.ready",
        "session.done",
    ]));
    end
}
pub fn judge(
    lines: &[Line],
    processes: &[ExpectedEnd],
    pages: &[PageExpected],
    context: &Context,
    wait: &Deadline,
) -> utai_harness::Result<(Verdict, Vec<Value>)> {
    let pages = read(lines, pages).map_err(|error| wait.fail(error.to_string()))?;
    let mut expected = processes.to_vec();
    for page in &pages.expected {
        if processes
            .iter()
            .any(|end| end.end == page.end && end.peer_pid == page.peer_pid)
        {
            return Err(wait.fail("synthetic page identity collides with a process peer"));
        }
    }
    expected.extend(pages.expected);
    let mut ends = verdict::read(lines, processes);
    ends.extend(pages.ends);
    let mut verdict = if ends.is_empty() {
        Verdict {
            rows: vec![],
            links: vec![],
            findings: expected
                .iter()
                .map(|end| {
                    let mut finding =
                        Finding::new("LINK_MISSING", "expected counted end has no line");
                    finding.link = Some(end.pair.name());
                    finding.end = Some(end.end.clone());
                    finding
                })
                .collect(),
        }
    } else {
        verdict::judge(&ends, &expected, &table(), context, wait)?
    };
    verdict.findings.extend(pages.findings);
    Ok((verdict, pages.records))
}

pub const CONTROL: &[(&str, &str, &str)] = &[
    ("audio<->core", "core", "transport.stateChanged"),
    ("core<->test", "core", "transport.stateChanged"),
    ("core<->shell", "core", "transport.stateChanged"),
    ("core<->shell", "shell", "transport.stateChanged"),
    ("page<->shell", "shell", "transport.stateChanged"),
];
pub fn assess_control(findings: &[Finding], leak: bool) -> Check {
    let mut observed = Vec::new();
    let mut wrong = false;
    for finding in findings {
        let triple = (
            finding.link.as_deref().unwrap_or(""),
            finding.end.as_deref().unwrap_or(""),
            finding.method.as_deref().unwrap_or(""),
        );
        if finding.code == "LINK_CEILING" && CONTROL.contains(&triple) {
            observed.push(triple);
        } else if finding.code == "LINK_BUDGET"
            && CONTROL
                .iter()
                .any(|item| Some(item.0) == finding.link.as_deref())
        {
        } else {
            wrong = true;
        }
    }
    let exact = CONTROL
        .iter()
        .all(|expected| observed.iter().filter(|actual| *actual == expected).count() == 1)
        && observed.len() == CONTROL.len();
    Check::new(
        "CONTROL_LEAK",
        if leak && !wrong && exact {
            Status::Pass
        } else {
            Status::Finding
        },
        format!(
            "expected five distinct leaking ends once each; observed {}, wrong reason {}, leaking build {}",
            observed.len(),
            wrong,
            leak
        ),
    )
}

/// The control expectation covers the complete start, including non-link checks.
pub fn assess_start_control(findings: &[Finding], checks: &[Check], leak: bool) -> Check {
    let mut all = findings.to_vec();
    all.extend(
        checks
            .iter()
            .filter(|check| check.status == Status::Finding)
            .map(|check| Finding::new(check.code, &check.detail)),
    );
    assess_control(&all, leak)
}
