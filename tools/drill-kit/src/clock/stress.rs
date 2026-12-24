// SPDX-License-Identifier: GPL-3.0-or-later
//! `clock-stress`: the page reads for half a minute at a time what a writer writes at full speed, first from a writer
//! that does it right and then from two that do not.
use super::{
    Case, Session, Verdict, Window,
    judge::{self, NoMapping, Own, Stress},
    page::{self, Answer, Tally},
    writer::{Kind, Writer},
};
use crate::{
    application::Outcome,
    shell_layout::{Layout, ShellKind},
};
use serde_json::json;
use std::{path::Path, time::Duration};
use utai_harness::Result;

/// The page counts for 30 s.
const COUNTED: Duration = Duration::from_secs(60);

pub fn run(root: &Path, child: &Path, layout: &Layout) -> Result<Outcome> {
    let kind = layout.kind;
    let case = Case {
        name: "clock-stress",
        root,
        child,
        layout,
        limit: Duration::from_secs(300),
    };
    let steps = |session: &mut Session<'_>, windows: Vec<Window>, evidence: &mut Stress| {
        steps(session, &windows[0], kind, evidence)
    };
    super::run(&case, steps, |evidence, _| {
        let not_asked = match &evidence.mapped {
            Some(Err(why @ NoMapping::Refused(_))) => vec![format!(
                "the writer's own record: {why}; so nothing shows that the page counts wrong checksums"
            )],
            _ => vec![],
        };
        Verdict {
            gate: None,
            checks: judge::stress(kind, evidence),
            not_asked,
            recorded: json!(null),
        }
    })
}

/// The controls come last, because a bad record that an ended control leaves behind would count against the good writer.
fn steps(
    session: &mut Session<'_>,
    main: &Window,
    kind: ShellKind,
    evidence: &mut Stress,
) -> Result<()> {
    // Shell B gets a message for each notice, and the page cannot take one for each record.
    let notify = (kind == ShellKind::Electron).then_some(1);
    let mut writer = session.write(Kind::Sequence, notify)?;
    evidence.copy = Some(count(session, main, "stress-copy")?);
    if kind == ShellKind::Tauri {
        evidence.mapped = Some(mapped(session, main, &mut writer)?);
    }
    writer.end(session.wait)?;
    let writer = session.write(Kind::Mixed, notify)?;
    evidence.mixed = Some(count(session, main, "stress-copy")?);
    writer.end(session.wait)?;
    if matches!(evidence.mapped, Some(Ok(_))) {
        let mut writer = session.write(Kind::Early, None)?;
        evidence.early = Some(mapped(session, main, &mut writer)?);
        writer.end(session.wait)?;
    }
    Ok(())
}
fn mapped(session: &mut Session<'_>, main: &Window, writer: &mut Writer) -> Result<Own> {
    match session.map(main, writer)? {
        Some(why) => Ok(Err(why)),
        None => count(session, main, "stress-mapped").map(Ok),
    }
}
fn count(session: &mut Session<'_>, main: &Window, button: &str) -> Result<Tally> {
    let (_, _, answer) = session.ask(main, button, COUNTED)?;
    // The number of changes tells of a time in between at which the page was hidden.
    session.sight(main)?;
    match answer {
        Answer::Given(_, counts) => session.data(page::tally(&counts)),
        other => Err(session.wait.fail(format!("{button}: {other:?}"))),
    }
}
