// SPDX-License-Identifier: GPL-3.0-or-later
//! `clock`: the pages of three windows follow a playing record, while a renderer, the engine and the writer end and a page
//! is loaded again.
use super::{
    Case, Session, Verdict, Window,
    judge::{self, Evidence, Kept, PageId, Span, Writing},
    page::{self, Answer},
    writer::{Course, Kind, Writer},
};
use crate::{
    application::Outcome,
    shell_layout::{Layout, ShellKind},
    stacked,
};
use serde_json::{Value, json};
use std::{
    path::Path,
    time::{Duration, Instant},
};
use utai_harness::{Result, client, logs::Line};

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub minutes: u32,
    /// Also gives the records to each page over a channel of Tauri, and records what arrives.
    pub channel: bool,
    /// The shell is a build without the diagnostic methods.
    pub no_diag: bool,
}
impl Options {
    /// Whether the shell serves the two diagnostic methods.
    fn diagnostic(self, kind: ShellKind) -> bool {
        kind == ShellKind::Tauri && !self.no_diag
    }
}
/// The rate of a course that the kit makes up for a record that stands still.
const RATE: i64 = 48_000;
/// The time after which a control that stands still is red.
const CONTROL: Duration = Duration::from_secs(20);
/// The time after which a page that never shows a record is red.
const SHOWN: Duration = Duration::from_millis(judge::FIRST_MS as u64 + 1_000);

pub fn run(root: &Path, child: &Path, layout: &Layout, options: Options) -> Result<Outcome> {
    let kind = layout.kind;
    let case = Case {
        name: "clock",
        root,
        child,
        layout,
        limit: Duration::from_secs(u64::from(options.minutes) * 60 + 240),
    };
    let steps = |session: &mut Session<'_>, windows: Vec<Window>, evidence: &mut Seen| {
        let steps = Steps {
            session,
            windows,
            evidence,
            writer: None,
            mapped: false,
            kind,
            options,
        };
        steps.run()
    };
    super::run(&case, steps, |seen, lines| {
        let checks = judge::course(kind, options.diagnostic(kind), &seen.judged, lines);
        let recorded = recorded(seen, options, lines);
        *lines = without_own_losses(lines, seen);
        Verdict {
            gate: Some(seen.judged.control()),
            checks,
            not_asked: vec![],
            recorded,
        }
    })
}

/// What the steps saw.
#[derive(Default)]
struct Seen {
    judged: Evidence,
    /// The windows whose renderer the kit has ended, and those whose engine it has.
    lost: Vec<&'static str>,
    engine_lost: Vec<String>,
    /// What each page said of the types and lengths of its values, by the source.
    values: Vec<Value>,
    /// Which windows had told the page of the main one that their page goes away: after a page was loaded again, and at the
    /// end of the case.
    gone: Vec<String>,
}

/// The lines without the losses that the case caused, which the rule on unexpected events must not see.
fn without_own_losses(lines: &[Line], seen: &Seen) -> Vec<Line> {
    let mut engine: Vec<&str> = seen.engine_lost.iter().map(String::as_str).collect();
    stacked::without_own_losses(lines, &seen.lost)
        .into_iter()
        .filter(|line| {
            let fields = &line.value["f"];
            let own = (line.value["evt"] == "shell.rendererGone"
                && fields["kind"] == "browserProcessExited")
                .then(|| engine.iter().position(|id| fields["windowId"] == **id))
                .flatten();
            if let Some(own) = own {
                engine.remove(own);
            }
            own.is_none()
        })
        .collect()
}

/// The characters of one record in the script with which Tauri calls back a page for a channel: it writes the bytes of
/// a message of under 1024 bytes as decimal numbers. The number of the callback is a random one of up to ten digits.
fn characters(record: &[u8]) -> usize {
    let (callback, numbers) = (u32::MAX, json!(record));
    format!(
        "window.__TAURI_INTERNALS__.runCallback({callback}, \
         {{ message: new Uint8Array({numbers}).buffer, index: 0 }})"
    )
    .len()
}
fn recorded(seen: &Seen, options: Options, lines: &[Line]) -> Value {
    let fields = |event: &str| -> Vec<Value> {
        let lines = lines.iter().filter(|line| line.value["evt"] == event);
        lines.map(|line| line.value["f"].clone()).collect()
    };
    let writers = seen.judged.writers.len();
    let looks = seen.judged.looks.len();
    let readings: Vec<_> = seen
        .judged
        .readings
        .iter()
        .map(|reading| {
            let read = reading.read.map(|read| {
                json!({"counter":read.counter,"playhead":read.playhead,"roundTripUs":read.round_trip_us})
            });
            json!({"page":reading.page.to_string(),"writer":reading.epoch,"before":reading.before,"after":reading.after,"read":read})
        })
        .collect();
    let mut recorded = json!({"minutes":options.minutes,"looks":looks,"readings":readings,"writers":writers,"connected":fields("clock.connected"),"lost":fields("clock.lost"),"copied":fields("clock.copied"),"values":seen.values,"pagesThatSaidGoodbye":seen.gone});
    if options.channel {
        let record = utai_protocol::clock::vector_record().encode();
        recorded["channelCharacters"] = json!(characters(&record));
    }
    recorded
}

struct Steps<'a, 'b> {
    session: &'a mut Session<'b>,
    windows: Vec<Window>,
    evidence: &'a mut Seen,
    writer: Option<Writer>,
    /// Whether the writer has the buffer of the pages mapped.
    mapped: bool,
    kind: ShellKind,
    options: Options,
}
impl Steps<'_, '_> {
    fn run(mut self) -> Result<()> {
        let begun = Instant::now();
        let first = self.windows[0].clone();
        self.arrived(&first);
        self.open()?;
        self.control()?;
        if self.evidence.judged.control().closed {
            // Nothing that follows would be worth anything.
            return Ok(());
        }
        self.start_writer()?;
        self.follow(Duration::from_secs(5))?;
        self.open()?;
        self.follow(Duration::from_secs(3))?;
        self.playheads()?;
        self.diagnostics()?;
        self.follow(Duration::from_secs(3))?;
        self.lose_renderer()?;
        self.follow(Duration::from_secs(3))?;
        self.playheads()?;
        self.reload()?;
        self.follow(Duration::from_secs(3))?;
        self.playheads()?;
        if self.kind == ShellKind::Tauri {
            self.lose_engine()?;
            self.follow(Duration::from_secs(3))?;
            self.playheads()?;
            self.map()?;
        }
        self.change_writer()?;
        self.follow(Duration::from_secs(3))?;
        self.playheads()?;
        self.close_window()?;
        let minutes = Duration::from_secs(u64::from(self.options.minutes) * 60);
        // At least one round, also if the steps have taken all of the time.
        loop {
            self.follow(Duration::from_secs(10).min(minutes.saturating_sub(begun.elapsed())))?;
            self.playheads()?;
            if begun.elapsed() >= minutes {
                break;
            }
        }
        self.values()?;
        self.goodbyes()?;
        self.end_writer()
    }
    fn goodbyes(&mut self) -> Result<()> {
        let gone = self.session.read(&self.windows[0], "gone")?;
        self.evidence.gone.push(gone);
        Ok(())
    }

    fn arrived(&mut self, window: &Window) {
        let from = self.session.now();
        let page = (window.page.clone(), Span { from, to: None });
        self.evidence.judged.pages.push(page);
    }
    /// Nothing is expected of these pages from now on.
    fn leave(&mut self, gone: impl Fn(&PageId) -> bool) {
        let now = self.session.now();
        for (page, span) in &mut self.evidence.judged.pages {
            if gone(page) {
                span.to.get_or_insert(now);
            }
        }
    }
    fn open(&mut self) -> Result<()> {
        self.session.open(&mut self.windows)?;
        let window = self.windows[self.windows.len() - 1].clone();
        self.arrived(&window);
        Ok(())
    }
    fn follow(&mut self, time: Duration) -> Result<()> {
        let evidence = &mut self.evidence.judged;
        self.session
            .follow(&self.windows, self.mapped, time, evidence)
    }
    fn playheads(&mut self) -> Result<()> {
        let judged = &mut self.evidence.judged;
        let writer = judged.writers.last().cloned();
        let writer = writer.ok_or_else(|| self.session.wait.fail("no writer"))?;
        self.session.playheads(&self.windows, &writer, judged)
    }

    fn begin(&mut self, epoch: u32, control: bool, course: Course) {
        let from = self.session.now();
        self.evidence.judged.writers.push(Writing {
            epoch,
            control,
            course,
            span: Span { from, to: None },
        });
    }
    /// A record that stands still, against a course that does not: both verdicts must be red.
    fn control(&mut self) -> Result<()> {
        let epoch = self.session.epoch();
        self.writer = Some(self.session.write(Kind::Static { epoch }, None)?);
        let course = Course {
            start: client::qpc(self.session.wait)?,
            frequency: client::hello(self.session.wait)?.qpc_frequency,
            rate: RATE,
        };
        self.begin(epoch, true, course);
        self.follow(CONTROL)?;
        self.playheads()?;
        self.end_writer()
    }
    fn start_writer(&mut self) -> Result<()> {
        let epoch = self.session.epoch();
        let writer = self.session.write(Kind::Paced { epoch }, None)?;
        let course = writer
            .course
            .ok_or_else(|| self.session.wait.fail("no course"))?;
        self.writer = Some(writer);
        self.begin(epoch, false, course);
        Ok(())
    }
    fn end_writer(&mut self) -> Result<()> {
        let now = self.session.now();
        self.unmap();
        if let Some(writer) = self.evidence.judged.writers.last_mut() {
            writer.span.to = Some(now);
        }
        match self.writer.take() {
            Some(writer) => writer.end(self.session.wait),
            None => Ok(()),
        }
    }

    /// The writer maps the buffer and every page can read its own record too, or somebody refuses it.
    fn map(&mut self) -> Result<()> {
        if !self.options.diagnostic(self.kind) {
            return Ok(());
        }
        let main = self.windows[0].clone();
        let writer = self
            .writer
            .as_mut()
            .ok_or_else(|| self.session.wait.fail("no writer"))?;
        let unmapped = self.session.map(&main, writer)?;
        let judged = &mut self.evidence.judged;
        if let Some(why) = unmapped {
            judged.unmapped.push(why);
            return Ok(());
        }
        let epoch = judged.writers.last().map_or(0, |writer| writer.epoch);
        let from = self.session.now();
        judged.mapped.push((epoch, Span { from, to: None }));
        self.mapped = true;
        self.follow(SHOWN)
    }
    fn unmap(&mut self) {
        let now = self.session.now();
        if let Some((_, span)) = self.evidence.judged.mapped.last_mut() {
            span.to.get_or_insert(now);
        }
        self.mapped = false;
    }
    fn diagnostics(&mut self) -> Result<()> {
        self.map()?;
        let main = self.windows[0].clone();
        if !self.options.diagnostic(self.kind) {
            for button in ["map", "channel"] {
                let (_, _, answer) = self.session.ask(&main, button, super::ANSWER)?;
                self.evidence.judged.refusals.push((button, answer));
            }
        } else if self.options.channel {
            for window in self.windows.clone() {
                self.session.given(&window, "channel")?;
            }
        }
        Ok(())
    }
    /// What the pages say of the types and lengths of their values.
    fn values(&mut self) -> Result<()> {
        for window in self.windows.clone() {
            for source in ["clock", "mapped", "channel"] {
                let values = self.session.read(&window, &format!("{source}-values"))?;
                let records = self.session.read(&window, &format!("{source}-records"))?;
                self.evidence.values.push(json!({"page":window.page.to_string(),"source":source,"values":values,"records":records}));
            }
        }
        Ok(())
    }

    /// The renderer of the newest window ends: in shell A by a write into the buffer, which is read-only for the page.
    fn lose_renderer(&mut self) -> Result<()> {
        self.values()?;
        let old = self.windows[2].clone();
        let losses = |session: &Session<'_>| -> Result<Vec<Line>> {
            let mut lines = stacked::new_losses(&session.shell_lines()?, 0);
            lines.retain(|line| line.value["f"]["windowId"] == "w3");
            Ok(lines)
        };
        let before = losses(self.session)?.len();
        self.leave(|page| *page == old.page);
        let pressed = if self.kind == ShellKind::Tauri {
            // The press may fail with the renderer.
            self.session.press(&old, "write-byte")
        } else {
            let newest = self.session.engine_processes(Some("renderer"))?;
            let newest = newest.last().copied();
            let newest = newest.ok_or_else(|| self.session.wait.fail("no renderer"))?;
            self.session.end_process(newest)
        };
        let wait = self.session.wait.capped(
            "renderer loss",
            "the shell's line for w3",
            Duration::from_secs(10),
        );
        let loss = loop {
            if let Some(loss) = losses(self.session)?.get(before) {
                break loss.clone();
            }
            if let Err(over) = wait.pause() {
                pressed?;
                if self.kind == ShellKind::Tauri {
                    let shown = self.session.read(&old, "write-byte-answer")?;
                    let Answer::Given(_, answer) = self.session.data(page::answer(&shown))? else {
                        return Err(wait.fail(format!("write-byte: {shown}")));
                    };
                    self.evidence.judged.read_only = Some(answer);
                }
                return Err(over);
            }
        };
        self.evidence.lost.push("w3");
        if self.kind == ShellKind::Tauri {
            let code = &loss.value["f"]["exitCode"];
            let code = code.as_str().unwrap_or("no exit code");
            self.evidence.judged.read_only = Some(code.into());
        }
        self.loaded_again(2)
    }
    /// The page of the second window is loaded again, as if by `location.reload`. Its `read` was pressed before, which
    /// tells the new page from it.
    fn reload(&mut self) -> Result<()> {
        let old = self.windows[1].clone();
        self.leave(|page| *page == old.page);
        self.session.press(&old, "reload")?;
        self.loaded_again(1)?;
        self.goodbyes()
    }
    fn loaded_again(&mut self, at: usize) -> Result<()> {
        let old = self.windows[at].clone();
        let page = PageId {
            load: old.page.load + 1,
            ..old.page
        };
        self.windows[at] = self.session.ready(&old.handle, page)?;
        let new = self.windows[at].clone();
        self.arrived(&new);
        Ok(())
    }

    /// The browser process of shell A ends, and the same shell opens its windows again on a new engine.
    fn lose_engine(&mut self) -> Result<()> {
        let browser = self.session.engine_processes(None)?;
        let [browser] = browser[..] else {
            return Err(self.session.wait.fail("one browser process"));
        };
        let old: Vec<_> = self.windows.iter().map(|w| w.handle.clone()).collect();
        self.evidence.engine_lost = self.windows.iter().map(|w| w.page.window.clone()).collect();
        self.leave(|_| true);
        self.unmap();
        self.session.end_process(browser)?;
        let windows = self.session.windows(old.len(), &old)?;
        self.session
            .spread(windows.iter().map(|(_, handle)| handle.clone()))?;
        let engine = self.session.engine(self.windows[0].page.engine)?;
        self.windows.clear();
        for (window, handle) in windows {
            let page = PageId {
                window,
                engine,
                load: 1,
            };
            let window = self.session.ready(&handle, page)?;
            self.arrived(&window);
            self.windows.push(window);
        }
        let guardian = self.session.app.logs("guardian", self.session.wait)?;
        let starts = guardian.iter().filter(|line| {
            line.value["evt"] == "proc.started" && line.value["f"]["instance"] == "shell"
        });
        self.evidence.judged.shell_starts = Some(starts.count());
        Ok(())
    }

    /// The writer ends, the pages keep its last record, and a new one takes its place.
    fn change_writer(&mut self) -> Result<()> {
        self.end_writer()?;
        // The last record arrives and the pages show it.
        self.session.pause(Duration::from_secs(1))?;
        let mut kept = Kept {
            epoch: self.session.epochs,
            at: self.session.now(),
            pages: Vec::new(),
        };
        let last = |session: &mut Session<'_>, window: &Window| -> Result<page::Last> {
            let shown = session.read(window, "clock-last")?;
            session.data(page::last(&shown))
        };
        let mut first = Vec::new();
        for window in &self.windows {
            first.push(last(self.session, window)?);
        }
        self.session.pause(Duration::from_millis(judge::KEPT_MS))?;
        for (window, one) in self.windows.iter().zip(first) {
            let two = last(self.session, window)?;
            let age = self.session.read(window, "clock-last-good-age")?;
            let age = self.session.data(page::age(&age))?;
            kept.pages.push((window.page.clone(), [one, two], age));
        }
        self.evidence.judged.kept = Some(kept);
        self.start_writer()
    }

    /// One of the windows goes; in shell A it first releases its buffer.
    fn close_window(&mut self) -> Result<()> {
        let window = self.windows.remove(1);
        self.leave(|page| *page == window.page);
        if self.kind == ShellKind::Tauri {
            match self.session.ask(&window, "release", super::ANSWER)?.2 {
                Answer::Given(_, _) => {}
                other => return Err(self.session.wait.fail(format!("release: {other:?}"))),
            }
            let wait = self.session.wait.capped(
                "clock page",
                "the reading of the released buffer",
                Duration::from_secs(5),
            );
            let mut values = self.session.read(&window, "clock-values")?;
            while values != "ArrayBuffer 0" && wait.pause().is_ok() {
                values = self.session.read(&window, "clock-values")?;
            }
            self.evidence.judged.released = Some(values);
        }
        let shell = self.session.shell;
        use crate::application::Page as _;
        self.session.page.close(
            &window.handle,
            shell,
            &mut self.session.guardian,
            self.session.wait,
        )?;
        self.session.windows(self.windows.len(), &[])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_losses_that_the_case_caused_are_left_out() {
        let line = |event: &str, window: &str, kind: &str| Line {
            file: "shell.jsonl".into(),
            number: 1,
            value: json!({"role":"shell","evt":event,"f":{"windowId":window,"kind":kind}}),
        };
        let renderer = |window| line("shell.rendererGone", window, "renderProcessExited");
        let engine = |window| line("shell.rendererGone", window, "browserProcessExited");
        let lines = [
            renderer("w3"),
            engine("main"),
            engine("w2"),
            engine("w3"),
            line("shell.failed", "main", "browserProcessExited"),
        ];
        let seen = Seen {
            lost: vec!["w3"],
            engine_lost: vec!["main".into(), "w2".into(), "w3".into()],
            ..Seen::default()
        };
        let left = |lines: &[Line], seen: &Seen| -> Vec<Value> {
            let left = without_own_losses(lines, seen);
            left.into_iter().map(|line| line.value).collect()
        };
        // Another event stays, whatever it says.
        assert_eq!(left(&lines, &seen), [lines[4].value.clone()]);
        // One more loss of the same window or of the engine, and that of a window that the case left alone.
        for more in [renderer("w3"), engine("w2"), renderer("main")] {
            let mut lines = lines.to_vec();
            lines[4] = more.clone();
            assert_eq!(left(&lines, &seen), [more.value]);
        }
        // Without an end by the case every loss counts.
        assert_eq!(left(&lines, &Seen::default()).len(), 5);
    }

    #[test]
    fn a_record_on_a_channel_costs_the_whole_call() {
        let script = "window.__TAURI_INTERNALS__.runCallback(4294967295, \
                      { message: new Uint8Array([1,20,255]).buffer, index: 0 })";
        assert_eq!(characters(&[1, 20, 255]), script.len());
    }
}
