// SPDX-License-Identifier: GPL-3.0-or-later
//! The crash matrix: each cell lets a process of the product end in one way under a guardian of its own, and judges its
//! end, the windows, the dumps, the records and the logs (docs/dev/drill-kit.md, "Crash matrix").
pub mod cells;
pub mod drive;
pub mod judge;

use crate::{
    Check, Status,
    application::{check_json, epoch_ms},
    check_line,
    stacked::round_exit,
};
use cells::{CELLS, Cell};
use drive::Place;
use judge::{Exit, Process, Seen, not_run};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use utai_harness::{
    Deadline,
    run::{RUN_PARENT_MAX_BYTES, check_parent},
};
use utai_ipc::RunId;

const USAGE: &str =
    "arguments: crash --programs DIR --out DIR [--cells NAME,...] [--rounds N (1..30)]";
/// With all cells this many rounds still have folder names of three digits.
const ROUNDS_MAX: u32 = 30;
const _: () = assert!(CELLS.len() * ROUNDS_MAX as usize <= 999);
/// A root is as long as the run folder of the harness, `h.<run8>`, so the same limit for the parent holds.
const _: () = assert!(r"\c.0123\001".len() == r"\h.01234567".len());
/// No cell begins later than this after the start of its round, so that a round ends within three minutes even if the last
/// cell, which has at most two starts, takes all its time.
const ROUND_LIMIT: Duration = Duration::from_secs(90);
const _: () = assert!(
    ROUND_LIMIT.as_secs() + 2 * (drive::START_LIMIT.as_secs() + drive::CLEAN_UP.as_secs()) <= 180
);
/// Every program that a cell starts.
const PROGRAMS: [&str; 5] = [
    "UtaiEditor.exe",
    "test-child.exe",
    "test-missing-dll.exe",
    "utai-core.exe",
    "audio.exe",
];
/// One JSON object per line; the kinds are `start`, `cell` and `summary`.
pub const RECORD: &str = "matrix.jsonl";

#[derive(Debug)]
pub struct Options {
    pub programs: PathBuf,
    pub out: PathBuf,
    pub cells: Vec<&'static Cell>,
    pub rounds: u32,
}
impl Options {
    pub fn parse(arguments: &[String]) -> Result<Self, String> {
        let (mut programs, mut out, mut cells, mut rounds) = (None, None, None, None);
        for pair in arguments.chunks(2) {
            let [option, value] = pair else {
                return Err(USAGE.into());
            };
            match option.as_str() {
                "--programs" if programs.is_none() => programs = Some(PathBuf::from(value)),
                "--out" if out.is_none() => out = Some(PathBuf::from(value)),
                "--cells" if cells.is_none() => cells = Some(named(value)?),
                "--rounds" if rounds.is_none() => {
                    let number = value.parse().ok();
                    let number = number.filter(|number| (1..=ROUNDS_MAX).contains(number));
                    rounds = Some(number.ok_or(USAGE)?);
                }
                _ => return Err(USAGE.into()),
            }
        }
        Ok(Self {
            programs: programs.ok_or(USAGE)?,
            out: out.ok_or(USAGE)?,
            cells: cells.unwrap_or_else(|| CELLS.iter().collect()),
            rounds: rounds.unwrap_or(1),
        })
    }
}
/// The cells of a list, in the order of the matrix.
fn named(list: &str) -> Result<Vec<&'static Cell>, String> {
    let names: Vec<_> = list.split(',').collect();
    let cells: Vec<_> = CELLS
        .iter()
        .filter(|cell| names.contains(&cell.name))
        .collect();
    if cells.len() == names.len() {
        return Ok(cells);
    }
    let known: Vec<_> = CELLS.iter().map(|cell| cell.name).collect();
    Err(format!(
        "arguments: --cells takes each of these names at most once: {}",
        known.join(", ")
    ))
}

/// Runs the matrix and returns the exit code of the command. An error means that no cell was begun.
pub fn run(arguments: &[String]) -> Result<u8, String> {
    let options = Options::parse(arguments)?;
    let programs = folder(&options.programs, "the folder of --programs")?;
    for program in PROGRAMS {
        if !programs.join(program).is_file() {
            return Err(format!("the folder of --programs has no {program}"));
        }
    }
    let out = folder(&options.out, "the folder of --out")?;
    let folder = new_folder(&out)?;
    let mut record = Recorder(
        File::create_new(folder.join(RECORD)).map_err(|error| os("CreateFileW record", &error))?,
    );
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    println!("run {name}");
    let names: Vec<_> = options.cells.iter().map(|cell| cell.name).collect();
    record.add(&json!({
        "kind": "start", "run": name, "kit": env!("CARGO_PKG_VERSION"), "atMs": epoch_ms(),
        "rounds": options.rounds, "cells": names,
    }))?;
    let place = Place {
        folder: &folder,
        programs: &programs,
        slower: 1,
    };
    let from = Instant::now();
    let mut checks = Vec::new();
    let mut number = 0;
    for round in 1..=options.rounds {
        let round_from = Instant::now();
        for cell in &options.cells {
            number += 1;
            let line = if round_from.elapsed() < ROUND_LIMIT {
                one(&place, cell, round, number, &mut checks)
            } else {
                let late = not_run(format!(
                    "the round has already taken {} s",
                    ROUND_LIMIT.as_secs()
                ));
                let line = json!({
                    "kind": "cell", "cell": cell.name, "round": round, "checks": [check_json(&late)],
                });
                checks.push(late);
                line
            };
            print(&line);
            // A folder that cannot take the record is no reason to leave the other cells out.
            if let Err(error) = record.add(&line) {
                println!("could not judge CELL_RUN {error}");
                checks.push(not_run(error));
            }
        }
    }
    let count = |status| checks.iter().filter(|check| check.status == status).count();
    let code = round_exit(&checks);
    let summary = json!({
        "kind": "summary", "exitCode": code, "cells": number, "ms": from.elapsed().as_millis() as u64,
        "passed": count(Status::Pass), "findings": count(Status::Finding),
        "notJudged": count(Status::CouldNotJudge),
    });
    println!("verdict {summary}");
    if let Err(error) = record.add(&summary) {
        println!("could not judge CELL_RUN {error}");
        return Ok(if code == 0 { 4 } else { code });
    }
    Ok(code)
}

/// Runs and judges one cell. The result is its line of the record; the checks are added to `all`.
fn one(place: &Place, cell: &Cell, round: u32, number: usize, all: &mut Vec<Check>) -> Value {
    let from = Instant::now();
    let (name, seen) = drive::cell(place, cell, round, number);
    let root = place.folder.join(&name).to_string_lossy().into_owned();
    let judged = judge_cell(cell, &seen);
    let starts: Vec<_> = seen
        .iter()
        .zip(&judged)
        .map(|(seen, checks)| start_json(seen, checks, &root))
        .collect();
    all.extend(judged.into_iter().flatten());
    json!({
        "kind": "cell", "cell": cell.name, "round": round, "folder": name,
        "ms": from.elapsed().as_millis() as u64, "starts": starts,
    })
}
/// The checks of each start of the guardian.
pub fn judge_cell(cell: &Cell, seen: &[Seen]) -> Vec<Vec<Check>> {
    seen.iter()
        .zip(cell.expected())
        .map(|(seen, expected)| match seen {
            Ok(evidence) => judge::judge(&expected, evidence),
            Err(failed) => judge::judge_not_run(failed),
        })
        .collect()
}

/// One line for the cell, and one for each check that did not pass.
fn print(line: &Value) {
    let place = format!(
        "{} {}",
        line["cell"].as_str().unwrap_or_default(),
        line["round"]
    );
    let of_starts = line["starts"].as_array().into_iter().flatten();
    let checks: Vec<_> = of_starts
        .chain([line])
        .filter_map(|holder| holder["checks"].as_array())
        .flatten()
        .filter(|check| check["result"] != "pass")
        .collect();
    let result = if checks.is_empty() {
        "pass"
    } else {
        "not passed"
    };
    println!("{result} {place} {} ms", line["ms"].as_u64().unwrap_or(0));
    for check in checks {
        let detail = check["detail"].as_str().unwrap_or_default();
        println!("{} {place}: {detail}", check_line(check));
    }
}

/// The record names no title, account or machine, and paths only by their last part.
fn start_json(seen: &Seen, checks: &[Check], root: &str) -> Value {
    let checks: Vec<_> = checks.iter().map(check_json).collect();
    let evidence = match seen {
        Ok(evidence) => evidence,
        Err(failed) => {
            let mut processes = failed.processes.iter().map(process_json);
            let guardian = processes.next();
            let children: Vec<_> = processes.collect();
            return json!({"guardian": guardian, "children": children, "checks": checks});
        }
    };
    let children: Vec<_> = evidence.children.iter().map(process_json).collect();
    let dumps: Vec<_> = evidence.dumps.iter().map(|dump| dump.json(root)).collect();
    let records: Vec<_> = evidence
        .records
        .iter()
        .map(|record| {
            let fields = record.fields.as_ref().ok();
            let field = |name: &str| fields.map_or(Value::Null, |fields| fields[name].clone());
            json!({
                "name": record.file, "dump": field("dumpFile"), "trigger": field("trigger"),
                "reason": field("noDumpReason"), "problem": record.fields.as_ref().err(),
            })
        })
        .collect();
    let windows = evidence.windows.as_ref().map(|windows| {
        let one = |window: &judge::NewWindow| json!({"pid": window.pid, "class": window.class, "program": window.owner});
        windows.iter().filter(|window| evidence.is_judged(window)).map(one).collect::<Vec<_>>()
    });
    let mut line = json!({
        "run": evidence.run, "guardian": process_json(&evidence.guardian), "children": children,
        "goneMs": evidence.gone.as_millis() as u64, "windows": windows.unwrap_or_default(), "dumps": dumps, "records": records, "checks": checks,
    });
    if let Some(left) = &evidence.left {
        line["left"] = json!({"before": left.before, "after": left.after});
    }
    if !evidence.told.is_empty() {
        let told = evidence.told.iter();
        let told =
            told.map(|told| json!({"log": told.log, "evt": told.event, "about": told.about}));
        line["told"] = told.collect();
    }
    if !evidence.loads.is_empty() {
        line["loads"] = evidence.loads.clone().into();
    }
    if !evidence.notes.is_empty() {
        line["notes"] = evidence.notes.clone().into();
    }
    line
}
fn process_json(process: &Process) -> Value {
    let mut line = json!({
        "instance": process.instance, "program": process.program, "pid": process.pid,
        "processStartTime": process.start, "begunMs": process.begun_ms, "endedMs": process.ended_ms,
        "tookMs": process.took.map(|took| took.as_millis() as u64),
    });
    if let Some((thread, words)) = &process.trigger {
        line["thread"] = (*thread).into();
        line["trigger"] = words.as_str().into();
    }
    match &process.exit {
        Exit::Unknown => {}
        Exit::Code(code) => line["exitCode"] = judge::code(*code).into(),
        Exit::Ended(fields) => {
            for field in ["exitCode", "exitCodeName", "endClass", "noDumpReason"] {
                if !fields[field].is_null() {
                    line[field] = fields[field].clone();
                }
            }
        }
    }
    line
}

/// The record file; each line is there at once, so a kit that ends early leaves those of the cells that it finished.
struct Recorder(File);
impl Recorder {
    fn add(&mut self, line: &Value) -> Result<(), String> {
        writeln!(self.0, "{line}").map_err(|error| os("WriteFile record", &error))
    }
}

fn os(call: &str, error: &io::Error) -> String {
    format!("{call}: OS {}", error.raw_os_error().unwrap_or(0))
}
fn folder(path: &Path, what: &str) -> Result<PathBuf, String> {
    let path = fs::canonicalize(path).map_err(|error| format!("{what}: {}", os("open", &error)))?;
    if path.is_dir() {
        Ok(path)
    } else {
        Err(format!("{what} is no folder"))
    }
}
/// Makes `c.<four digits>` in the canonical folder `out`, with digits that no other run has taken.
pub fn new_folder(out: &Path) -> Result<PathBuf, String> {
    let wait = Deadline::after("prepare matrix", "a new folder", Duration::from_secs(10));
    check_parent(out, &wait).map_err(|_| {
        format!("the path of --out may have {RUN_PARENT_MAX_BYTES} bytes, so that the crash socket of a cell fits")
    })?;
    let mut last = String::new();
    for _ in 0..100 {
        let id = RunId::generate().map_err(|error| os("BCryptGenRandom", &error))?;
        let folder = out.join(format!("c.{}", &id.as_str()[..4]));
        match fs::create_dir(&folder) {
            Ok(()) => return Ok(folder),
            Err(error) => last = os("CreateDirectoryW", &error),
        }
    }
    Err(format!("no new folder in the folder of --out: {last}"))
}

#[cfg(test)]
mod tests {
    use super::{cells::Act, *};

    fn parse(arguments: &[&str]) -> Result<Options, String> {
        let arguments: Vec<_> = arguments.iter().map(|&argument| argument.into()).collect();
        Options::parse(&arguments)
    }

    #[test]
    fn the_command_line_names_cells_and_rounds_once() {
        let all = parse(&["--programs", "p", "--out", "o"]).unwrap();
        assert_eq!((all.cells.len(), all.rounds), (CELLS.len(), 1));
        let two = [
            "--out",
            "o",
            "--programs",
            "p",
            "--rounds",
            "3",
            "--cells",
            "panic,abort",
        ];
        let two = parse(&two).unwrap();
        let names: Vec<_> = two.cells.iter().map(|cell| cell.name).collect();
        assert_eq!((names, two.rounds), (vec!["abort", "panic"], 3));
        for wrong in [
            &["--rounds", "0"][..],
            &["--rounds", "31"],
            &["--rounds", "many"],
            &["--rounds"],
            &["--cells", "panic,panic"],
            &["--cells", "panic,"],
            &["--cells", ""],
            &["--cells", "nonsense"],
            &["--out", "again"],
            &["--other", "x"],
        ] {
            let arguments = [&["--programs", "p", "--out", "o"], wrong].concat();
            assert!(parse(&arguments).is_err(), "{wrong:?}");
        }
        assert!(parse(&["--out", "o"]).is_err());
        assert!(parse(&["--programs", "p"]).is_err());
    }

    #[test]
    fn every_cell_has_its_own_name() {
        let mut names: Vec<_> = CELLS.iter().map(|cell| cell.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), CELLS.len());
        for cell in CELLS {
            let starts = if matches!(cell.act, Act::Inject(_) | Act::EndGuardian) {
                2
            } else {
                1
            };
            assert_eq!(cell.expected().len(), starts, "{}", cell.name);
        }
    }

    #[test]
    fn a_cell_that_could_not_run_keeps_its_processes_and_is_no_pass() {
        let judged = |processes: Vec<Process>| {
            let seen = Err(judge::NotRun {
                error: "no program".into(),
                processes,
            });
            let checks = judge_cell(&CELLS[0], std::slice::from_ref(&seen)).concat();
            (round_exit(&checks), start_json(&seen, &checks, ""))
        };
        let (code, line) = judged(Vec::new());
        assert_eq!((code, &line["guardian"]), (4, &Value::Null));
        assert_eq!(line["checks"][0]["code"], "CELL_RUN");
        assert_eq!(line["checks"][0]["detail"], "no program");
        let process = |instance: &str, pid: u32| Process {
            instance: instance.into(),
            pid,
            ..Process::default()
        };
        let running = vec![process("guardian", 4), process("core", 8)];
        let (code, line) = judged(running.clone());
        assert_eq!(code, 4);
        assert_eq!(line["guardian"]["pid"], 4);
        assert_eq!(line["children"][0]["pid"], 8);
        // Nothing had made this one end, so its end is a finding.
        let mut ended = running;
        ended[1].exit = Exit::Ended(json!({"exitCode": "0xC0000005"}));
        let (code, line) = judged(ended.clone());
        assert_eq!(
            (code, &line["checks"][1]["code"]),
            (1, &json!("CELL_ENDED"))
        );
        assert_eq!(line["children"][0]["exitCode"], "0xC0000005");
        ended[1].begun_ms = Some(1);
        assert_eq!(judged(ended).0, 4);
    }
}
