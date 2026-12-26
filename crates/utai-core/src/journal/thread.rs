// SPDX-License-Identifier: GPL-3.0-or-later
//! The journal thread. It alone touches the journal, so that heartbeats, playback and snapshots go on whatever the disk
//! does.
use super::{
    format::{self, Content, Group, Header, Rest, SetAside, Unusable},
    mark,
    store::Store,
};
use crate::{links, platform, runtime::write_log};
use serde_json::{Value, json};
use std::{
    io::{self, Read, Seek, SeekFrom},
    os::windows::fs::FileExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};
use utai_doc::Document;
use utai_errors::ErrorCode;
use utai_log::{Level, Logger};
use utai_protocol::types::{DocSetAside, DocSetAsideReason, ErrorObject};
use utai_storage::{Failure, PATIENCE, Waited, kept_name};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_FILE_EXISTS, ERROR_FILE_NOT_FOUND,
};

/// The journal is started anew when it has grown by this much, or by its base if that is longer.
pub(crate) const GROWTH: u64 = 4 << 20;
/// A group that takes longer than this is logged.
const SLOW: Duration = Duration::from_secs(1);
/// How often the thread tries by itself to cut off a refused group. The next change can be hours away, and UtaiEditor can
/// be closed before that without a word to core.
const CUT_AGAIN: Duration = Duration::from_secs(1);

pub(crate) enum Job {
    /// Opens the journal, at the start and again as long as there is no document. If `again` is set, the user asked for
    /// it, and it does not matter how the openings before ended, also for the next tries as long as the file is held.
    Open { again: bool },
    /// Core has had the document of an `Open` for a while, so that opening has not ended core.
    Settled,
    /// Records a group. The document is the one after its last command.
    Append(Group, Arc<Document>),
    /// Starts the journal anew with the document of `doc.newTestProject`, under a new id. Its header says that it is a
    /// test. No release has this job, so none can write that.
    #[cfg(any(test, feature = "diag"))]
    Begin(Arc<Document>),
    /// Sets the journal aside and starts with an empty document. Only a user can ask for this, when there is none.
    New,
    /// The same with the document as it was before the record at which the last opening ended core.
    Before,
    /// The last job of a core that was asked to end: the disk has to have what was recorded, and nothing that was refused.
    End,
}

/// Each job gets one, in the order of the jobs.
#[derive(Debug)]
pub(crate) struct Answer {
    pub outcome: Outcome,
    /// The file that was set aside in this run, by this core or by one before it, or the damaged one that could not be
    /// set aside yet. The document is then the one before the damage.
    pub set_aside: Option<DocSetAside>,
    /// Whether this core has the lock, and with it all that lies in the folder.
    pub locked: bool,
}

#[derive(Debug)]
pub(crate) enum Outcome {
    /// For `Open`: the document, or why there is none.
    Opened(Result<Arc<Document>, Fault>),
    /// For `New` and `Before`: the document of the new journal, or why the old file is still the journal.
    New(Result<Arc<Document>, Fault>),
    Settled,
    /// For `Append` and `Begin`: the change is on the disk, or it was refused.
    Recorded(Result<(), Refused>),
    /// For `End`.
    Ended(Result<(), Fault>),
}

#[derive(Debug)]
pub(crate) struct Refused {
    pub fault: Fault,
    /// The journal has another document than core. From now on this one counts.
    pub instead: Option<Arc<Document>>,
}
impl From<Fault> for Refused {
    fn from(fault: Fault) -> Self {
        Self {
            fault,
            instead: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Fault {
    /// The lock or the journal is held or cannot be read. The one fault that can go away by itself.
    CannotRead {
        path: PathBuf,
        os_error: u32,
    },
    /// A newer version wrote the journal.
    Newer {
        path: PathBuf,
        format: u32,
    },
    /// The header or the base is damaged.
    Corrupt {
        path: PathBuf,
        detail: String,
    },
    CannotWrite {
        path: PathBuf,
        os_error: u32,
    },
    /// So many openings in a row ended core, so it was not opened again.
    NotReplayed {
        path: PathBuf,
        starts: u32,
        /// Whether `Before` has something to leave out.
        before: bool,
    },
}
impl Fault {
    fn path(&self) -> &Path {
        match self {
            Fault::CannotRead { path, .. }
            | Fault::NotReplayed { path, .. }
            | Fault::Newer { path, .. }
            | Fault::Corrupt { path, .. }
            | Fault::CannotWrite { path, .. } => path,
        }
    }
}

/// Starts the thread. It ends, and gives the lock back, when the sender of the jobs is gone or `answer` returns false.
pub(crate) fn start(
    store: impl Store,
    run: String,
    log: Arc<Logger>,
    mut answer: impl FnMut(Answer) -> bool + Send + 'static,
) -> Result<mpsc::Sender<Job>, ErrorObject> {
    let (jobs, receive) = mpsc::channel();
    thread::Builder::new()
        .name("core journal".into())
        .spawn(move || {
            let mut journal = Journal {
                store,
                run,
                log,
                state: None,
                failed: None,
                was_there: false,
                asked: false,
                ended: Ended::default(),
            };
            loop {
                let job = if journal.can_cut_refused() {
                    receive.recv_timeout(CUT_AGAIN)
                } else {
                    receive.recv().map_err(|_| RecvTimeoutError::Disconnected)
                };
                match job {
                    Ok(job) => {
                        if !answer(journal.run(job)) {
                            break;
                        }
                        // Only now, because nobody waits for it.
                        journal.shorten();
                    }
                    Err(RecvTimeoutError::Timeout) => journal.cut_again(),
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        })
        .map_err(links::thread_error)?;
    Ok(jobs)
}

struct Journal<S> {
    store: S,
    run: String,
    log: Arc<Logger>,
    /// Nothing as long as there is no document.
    state: Option<State>,
    /// Why the last opening gave no document.
    failed: Option<Fault>,
    /// Whether an opening has found a journal that gives no document.
    was_there: bool,
    /// Whether the user asked for an opening and none has got as far as the mark since: the file can have been held.
    asked: bool,
    ended: Ended,
}

/// What this core knew of the openings that had ended core when it did not open the journal.
#[derive(Default)]
struct Ended {
    starts: u32,
    /// The place of the last one.
    place: u64,
    /// How long the journal was, by which another file in its place shows.
    length: Option<u64>,
}

/// What core knows of the journal. If the store has none open and there is no doubt, there was no file at the opening.
#[derive(Clone)]
struct State {
    header: Header,
    recorded: Arc<Document>,
    /// How much the journal may grow, and the length at which it is started anew. 0 is at once, and after each change until
    /// it works: its header has to get what the next core of this run has to tell the user.
    growth: u64,
    limit: u64,
    /// Why the file has to be read again before anything is written to it.
    doubt: Option<Fault>,
    /// What is wrong with the file as long as it cannot be set aside.
    damage: Option<String>,
    /// A group that was refused and that may be in the file all the same, and where it would begin.
    refused: Option<(u64, Vec<u8>)>,
    /// The file beside the journal with the document of core, once it was written because the journal does not have it.
    kept: Option<PathBuf>,
}

impl State {
    fn new(header: Header, recorded: Arc<Document>, base_end: u64) -> Self {
        let growth = GROWTH.max(base_end);
        Self {
            header,
            recorded,
            growth,
            limit: base_end + growth,
            doubt: None,
            damage: None,
            refused: None,
            kept: None,
        }
    }
    /// Whether no change was ever recorded.
    fn is_new(&self) -> bool {
        *self.recorded == Document::default()
    }
    /// Why a file is set aside while core has this document. Nothing is lost by that, but what the document already
    /// lacked at the opening stays lost.
    fn reason(&self) -> DocSetAsideReason {
        match self.damage {
            Some(_) => DocSetAsideReason::Damaged,
            None => DocSetAsideReason::Altered,
        }
    }
}

/// A journal that was read, before anything is done about what stands behind its last good record.
struct Found {
    content: Content,
    /// Why nothing can be written to it.
    read_only: Option<Fault>,
}

/// What a file that was read again has, against what was recorded.
enum There {
    /// The same document. Something can stand behind it.
    Same(Found),
    /// There is no file.
    Nothing,
    /// Less of the document, or no journal any more, and why. Core goes on with what it has, and the file is kept.
    Less(String),
    /// Another document, or more of the same one. The file wins: another core can have written it.
    Another(Found),
}

fn at_line(line: u64, why: &str) -> String {
    format!("Line {line} of the journal: {why}.")
}
fn another(revision: u64) -> String {
    format!("The journal has another document, at revision {revision}.")
}

impl<S: Store> Journal<S> {
    fn run(&mut self, job: Job) -> Answer {
        let outcome = match job {
            Job::Open { again } => {
                self.state = None;
                let opened = self.open(again);
                Outcome::Opened(self.opened(opened))
            }
            Job::Settled => {
                self.unmark();
                Outcome::Settled
            }
            Job::New => {
                self.state = None;
                let begun = self.new_document();
                Outcome::New(self.begun_anew(begun))
            }
            Job::Before => {
                self.state = None;
                let begun = self.document_before();
                Outcome::New(self.begun_anew(begun))
            }
            Job::Append(group, document) => Outcome::Recorded(self.append(&group, document)),
            #[cfg(any(test, feature = "diag"))]
            Job::Begin(document) => Outcome::Recorded(self.begin(document)),
            Job::End => Outcome::Ended(self.end()),
        };
        Answer {
            outcome,
            set_aside: self.told(),
            locked: self.store.has_lock(),
        }
    }
    /// What the user has to know about the file.
    fn told(&self) -> Option<DocSetAside> {
        let state = self.state.as_ref()?;
        if let Some(detail) = &state.damage {
            return Some(DocSetAside {
                reason: DocSetAsideReason::Damaged,
                path: self.store.path().to_string_lossy().into(),
                kept_as: None,
                detail: detail.clone(),
            });
        }
        let aside = state.header.set_aside.clone();
        let aside = aside.filter(|aside| aside.run == self.run)?;
        Some(DocSetAside {
            reason: aside.reason,
            path: aside.path,
            kept_as: Some(aside.kept_as),
            detail: aside.detail,
        })
    }
    fn opened(&mut self, opened: Result<State, Fault>) -> Result<Arc<Document>, Fault> {
        self.failed = opened.as_ref().err().cloned();
        if let Err(fault) = &opened {
            self.was_there |= fault.path() == self.store.path();
            // The user can put a good copy in the place of a file that gives no document.
            self.store.close();
        }
        opened.map(|state| {
            let document = state.recorded.clone();
            self.state = Some(state);
            document
        })
    }

    /// What the user chose. If it failed, the mark stays as the old file does, so the next core does not open that either.
    fn begun_anew(&mut self, begun: Result<State, Fault>) -> Result<Arc<Document>, Fault> {
        let begun = self.opened(begun);
        if begun.is_ok() {
            self.unmark();
        }
        begun
    }

    fn open(&mut self, again: bool) -> Result<State, Fault> {
        self.asked |= again;
        let until = Instant::now() + PATIENCE;
        self.claim(until)?;
        match self.look(until, Self::read_marked)? {
            Some(mut found) => {
                // A core that was asked to end set a file aside, and nobody could be told. This run tells it, and so the
                // header gets its id.
                let aside = found.content.header.set_aside.as_mut();
                let untold = aside.filter(|aside| aside.run.is_empty());
                let is_news = untold.is_some();
                if let Some(aside) = untold {
                    aside.run.clone_from(&self.run);
                }
                let mut state = self.settle(found, DocSetAsideReason::Damaged);
                if is_news {
                    state.limit = 0;
                }
                Ok(state)
            }
            // Somebody took it away, and it may come back. Only `New` goes on without it.
            None if self.was_there => Err(self.gone()),
            None => Ok(State::new(Header::new(platform::uuid()), Arc::default(), 0)),
        }
    }
    fn gone(&self) -> Fault {
        Fault::CannotRead {
            path: self.store.path().into(),
            os_error: ERROR_FILE_NOT_FOUND,
        }
    }
    fn claim(&mut self, until: Instant) -> Result<(), Fault> {
        let claimed = self.store.claim(until);
        claimed.map_err(|failure| self.cannot_read(&failure))
    }

    /// Opens and reads the file, if there is one.
    fn look(
        &mut self,
        until: Instant,
        read: impl FnOnce(&mut Self) -> Result<Content, Fault>,
    ) -> Result<Option<Found>, Fault> {
        let mut read_only = None;
        let mut there = self.store.open(true, until);
        if let Err(failure) = &there
            && failure.os_error == ERROR_ACCESS_DENIED as i32
        {
            read_only = Some(self.cannot_write(failure));
            there = self.store.open(false, until);
        }
        if !there.map_err(|failure| self.cannot_read(&failure))? {
            return Ok(None);
        }
        let content = read(self)?;
        Ok(Some(Found { content, read_only }))
    }
    /// Reads the file, if the last openings did not all end core or the user asked for it. Meanwhile, and until the
    /// document has been there for a while, a mark says how far this one got ([`mark`]). Without one it goes on too, and
    /// only does not count.
    fn read_marked(&mut self) -> Result<Content, Fault> {
        let last = self.store.mark();
        let asked = std::mem::take(&mut self.asked);
        let starts = match mark::next(last.as_deref(), &self.run) {
            mark::Next::Replay(starts) => starts,
            // It counts too: if it ends core as well, the next core asks the user at once.
            mark::Next::Refuse { starts, .. } if asked => starts + 1,
            mark::Next::Refuse { starts, place } => {
                let fields = json!({"starts":starts,"place":place});
                self.log(Level::Warn, "journal.notReplayed", fields, None);
                self.ended = Ended {
                    starts,
                    place,
                    length: self.store.end(),
                };
                return Err(self.not_replayed(place > 0));
            }
        };
        let run = self.run.clone();
        let mut mark = self.store.begin_mark();
        let read = self.replay(None, |place| {
            if let Ok(file) = &mark
                && let Err(error) = file.seek_write(mark::line(&run, starts, place).as_bytes(), 0)
            {
                mark = Err(error);
            }
        });
        if let Err(error) = mark {
            self.log_mark(&error);
        }
        if read.is_err() {
            // This opening has come to its end, and core goes on.
            self.unmark();
        }
        read
    }
    fn read(&mut self) -> Result<Content, Fault> {
        self.replay(None, |_| {})
    }
    /// This is the one way from the file to a document.
    fn replay(&mut self, leave_out: Option<u64>, at: impl FnMut(u64)) -> Result<Content, Fault> {
        let read = format::read(self.store.content(), leave_out, at);
        let waited = self.store.waited();
        let ok = !matches!(read, Err(Unusable::Read(_)));
        self.held(self.store.path(), waited, ok);
        read.map_err(|why| self.unusable(why))
    }
    fn not_replayed(&self, before: bool) -> Fault {
        Fault::NotReplayed {
            path: self.store.path().into(),
            starts: self.ended.starts,
            before,
        }
    }
    fn unmark(&mut self) {
        if let Err(error) = self.store.remove_mark(Instant::now() + PATIENCE) {
            self.log_mark(&error);
        }
    }
    fn log_mark(&self, error: &io::Error) {
        let fields = json!({"os_error":error.raw_os_error()});
        self.log(Level::Warn, "journal.markFailed", fields, None);
    }
    /// Reads the file for a core that has a document.
    fn read_again(&mut self) -> Result<Content, Fault> {
        let content = self.read()?;
        let state = self.state();
        if state.header.document != content.header.document {
            // Nothing in it is ours to cut off, whatever it ends with.
            state.refused = None;
        } else if self.cut_refused()? {
            return self.read();
        }
        Ok(content)
    }
    /// Whether a group that was refused can be in the file, and the file is open.
    fn can_cut_refused(&self) -> bool {
        let state = self.state.as_ref();
        state.is_some_and(|state| state.refused.is_some()) && self.store.end().is_some()
    }
    /// Tries the cut once more that failed. It takes the file as it is open, so no other core can have it meanwhile. The
    /// doubt stays: the next change reads the file all the same.
    fn cut_again(&mut self) {
        if self.can_cut_refused() && self.cut_refused().is_ok() {
            self.state().refused = None;
        }
    }
    /// Cuts off a group that was refused if the open file ends with it, and says if it did. The sender was told that it is
    /// not recorded. If something stands behind it, another core took it for a good one.
    fn cut_refused(&mut self) -> Result<bool, Fault> {
        let Some(State {
            refused: Some((end, line)),
            ..
        }) = &self.state
        else {
            return Ok(false);
        };
        let mut rest = Vec::new();
        let mut content = self.store.content();
        let read = content
            .seek(SeekFrom::Start(*end))
            .and_then(|_| content.take(line.len() as u64 + 1).read_to_end(&mut rest));
        read.map_err(|error| self.unusable(error.into()))?;
        if rest != *line {
            return Ok(false);
        }
        let cut = self.store.cut(*end);
        cut.map_err(|failure| self.cannot_write(&failure))?;
        Ok(true)
    }

    /// Takes the document of the file over. What stands behind its last good record is cut off or set aside, with this
    /// reason; if that cannot be done now, the document can be read, and the state is in doubt.
    fn settle(&mut self, found: Found, reason: DocSetAsideReason) -> State {
        let Found { content, read_only } = found;
        let mut state = State::new(content.header, Arc::new(content.document), content.base_end);
        state.doubt = read_only;
        match content.rest {
            Rest::Damage { line, why } => {
                let detail = at_line(line, &why);
                let (header, document) = (state.header.clone(), state.recorded.clone());
                let lost = reason == DocSetAsideReason::Damaged;
                match self.keep_damaged(header, document, reason, detail.clone()) {
                    Ok(anew) => state = anew,
                    Err(fault) => {
                        (state.doubt, state.damage) = (Some(fault), lost.then_some(detail))
                    }
                }
            }
            Rest::Torn if state.doubt.is_none() => {
                let bytes = self.store.end().map(|end| end - content.end);
                match self.store.cut(content.end) {
                    Ok(()) => {
                        let fields = json!({"path":self.store.path(),"bytes":bytes,
                            "revision":state.recorded.revision()});
                        self.log(Level::Info, "journal.tailCut", fields, None);
                    }
                    Err(failure) => state.doubt = Some(self.cannot_write(&failure)),
                }
            }
            // A core that ended before its flush leaves a whole record that is not recorded yet.
            Rest::Nothing if state.doubt.is_none() => {
                let flushed = self.store.flush();
                state.doubt = flushed.err().map(|failure| self.cannot_write(&failure));
            }
            Rest::Nothing | Rest::Torn => {}
        }
        state
    }

    /// The old file always stays, under another name. If it cannot, it stays the journal.
    fn new_document(&mut self) -> Result<State, Fault> {
        let until = Instant::now() + PATIENCE;
        self.claim(until)?;
        let there = self.store.open(false, until);
        let there = there.map_err(|failure| self.cannot_read(&failure))?;
        let header = Header::new(platform::uuid());
        if !there {
            return Ok(State::new(header, Arc::default(), 0));
        }
        let kept = kept_name(self.store.path());
        let detail = "The user began a new document.".into();
        self.set_aside(
            header,
            Arc::default(),
            &kept,
            DocSetAsideReason::New,
            detail,
        )
    }
    /// The journal up to the record before the one at which the last opening ended core, or before the last one if that
    /// came after the replay. No mark is written: if this ends core too, the next one still does not open the old file.
    fn document_before(&mut self) -> Result<State, Fault> {
        let until = Instant::now() + PATIENCE;
        self.claim(until)?;
        let there = self.store.open(false, until);
        if !there.map_err(|failure| self.cannot_read(&failure))? {
            return Err(self.gone());
        }
        if self.store.end() != self.ended.length {
            // The user has put another file there, and the place says nothing about that one.
            return Err(self.not_replayed(false));
        }
        let content = self.replay(Some(self.ended.place), |_| {})?;
        let Rest::Damage { line, why } = content.rest else {
            // Core has started the journal anew since then.
            return Err(self.not_replayed(false));
        };
        let kept = kept_name(self.store.path());
        let aside = self.aside(&kept, DocSetAsideReason::Before, at_line(line, &why));
        let mut header = content.header;
        header.set_aside = Some(aside);
        // The base and the records stay as they are, so that the one before can be left out too if that ends core as well.
        let mut bytes = format::first_line(&header);
        let base_end = bytes.len() as u64 + content.base_end - content.header_end;
        let mut old = self.store.content();
        let read = old
            .seek(SeekFrom::Start(content.header_end))
            .and_then(|begin| old.take(content.end - begin).read_to_end(&mut bytes));
        read.map_err(|error| self.unusable(error.into()))?;
        let state = State::new(header, Arc::new(content.document), base_end);
        self.put(&bytes, state, Some(&kept))
    }

    fn append(&mut self, group: &Group, document: Arc<Document>) -> Result<(), Refused> {
        self.trust()?;
        let revision = self.state().recorded.revision() + group.commands();
        assert_eq!(
            document.revision(),
            revision,
            "a group without its document"
        );
        let line = group.line(Some(revision));
        let end = self.store.end().expect("the journal is open");
        let begun = Instant::now();
        let appended = self.store.append(&line, begun + PATIENCE);
        let time = begun.elapsed();
        if time > SLOW {
            let fields = json!({"revision":revision,"bytes":line.len(),"ms":time.as_millis() as u64,
                "ok":appended.is_ok()});
            self.log(Level::Warn, "journal.waited", fields, None);
        }
        match appended {
            Ok(waited) => {
                self.held(self.store.path(), waited, true);
                self.state().recorded = document;
                Ok(())
            }
            Err(failure) => {
                let fault = self.cannot_write(&failure);
                if self.store.cut(end).is_err() {
                    let state = self.state();
                    state.doubt = Some(fault.clone());
                    state.refused = Some((end, line));
                }
                Err(fault.into())
            }
        }
    }
    #[cfg(any(test, feature = "diag"))]
    fn begin(&mut self, document: Arc<Document>) -> Result<(), Refused> {
        self.trust()?;
        let mut header = Header::new(platform::uuid());
        header.test = true;
        let started = self.start(header, document.clone(), None);
        // If only the last step failed, the old document is gone from the disk all the same.
        let instead = started.is_ok().then_some(document);
        let taken = self.take(started);
        taken.map_err(|fault| Refused { fault, instead })
    }

    /// Before anything is written the file has to have the document of core. If there is none, this makes one.
    fn trust(&mut self) -> Result<(), Refused> {
        match self.compare()? {
            Some(there) => self.resolve(there),
            None => Ok(()),
        }
    }
    /// Reads the file again if there is a doubt, and looks for one if there was none, since a user can have put a copy
    /// there. Core never writes what it has in memory over a file that it has not read. Nothing if there is no doubt.
    ///
    /// If the file is of somebody else, the document of core is in a file of its own when this returns, or this fails.
    fn compare(&mut self) -> Result<Option<There>, Fault> {
        let until = Instant::now() + PATIENCE;
        if self.state().doubt.is_some() {
            self.claim(until)?;
        } else if self.store.end().is_some() {
            return Ok(None);
        } else {
            let path = self.store.path().into();
            let os_error = ERROR_FILE_EXISTS;
            self.state().doubt = Some(Fault::CannotWrite { path, os_error });
        }
        let found = match self.look(until, Self::read_again) {
            Ok(Some(found)) => found,
            Ok(None) => return Ok(Some(There::Nothing)),
            Err(Fault::Corrupt { detail, .. }) => {
                let detail = format!("The beginning of the journal: {detail}.");
                return Ok(Some(There::Less(detail)));
            }
            Err(fault) => {
                if matches!(fault, Fault::Newer { .. }) {
                    self.keep_own("A newer version wrote the journal.")?;
                }
                return Err(fault);
            }
        };
        let state = self.state();
        let ours = state.recorded.revision();
        let there = found.content.document.revision();
        Ok(Some(
            if found.content.header.document == state.header.document && there < ours {
                There::Less(match &found.content.rest {
                    Rest::Damage { line, why } => at_line(*line, why),
                    _ => format!("The journal ends at revision {there}, not at {ours}."),
                })
            } else if found.content.document == *state.recorded {
                There::Same(found)
            } else {
                self.keep_own(&another(there))?;
                There::Another(found)
            },
        ))
    }
    fn resolve(&mut self, there: There) -> Result<(), Refused> {
        let mut found = match there {
            There::Same(found) => found,
            There::Nothing => {
                let state = self.state();
                let (header, recorded) = (state.header.clone(), state.recorded.clone());
                let started = self.start(header, recorded, None);
                return self.write_again(started);
            }
            There::Less(detail) => {
                let state = self.state();
                let (header, recorded) = (state.header.clone(), state.recorded.clone());
                let reason = state.reason();
                let started = self.keep_damaged(header, recorded, reason, detail);
                return self.write_again(started);
            }
            There::Another(found) => return self.give_way(found),
        };
        let state = self.state();
        let (reason, limit) = (state.reason(), state.limit);
        // The file can still lack what the user has to know.
        found.content.header.set_aside = state.header.set_aside.clone();
        let found = self.settle(found, reason);
        let state = self.state();
        let limit = if limit == 0 {
            0
        } else {
            limit.max(found.limit)
        };
        *state = State { limit, ..found };
        match &state.doubt {
            Some(fault) => Err(fault.clone().into()),
            None => Ok(()),
        }
    }
    /// Goes on with a journal that has the document of core again. As long as there is none, a file beside it has to do.
    fn write_again(&mut self, started: Result<State, Fault>) -> Result<(), Refused> {
        if started.is_err() {
            // Whether this works or not, the next change tries the journal again.
            let _ =
                self.keep_own("The journal has less than core, and could not be written again.");
        }
        Ok(self.take(started)?)
    }
    /// Goes on with the document of the file. If the file is damaged and cannot be set aside, core stays with its own one,
    /// and the next change tries it again.
    fn give_way(&mut self, found: Found) -> Result<(), Refused> {
        let mut found = self.settle(found, DocSetAsideReason::Damaged);
        if let (Some(fault), Some(_)) = (&found.doubt, &found.damage) {
            return Err(fault.clone().into());
        }
        if let Some(kept) = self.state().kept.clone() {
            let mut detail = another(found.recorded.revision());
            if let Some(aside) = &found.header.set_aside
                && (aside.run == self.run && aside.reason == DocSetAsideReason::Damaged)
            {
                let (kept, why) = (&aside.kept_as, &aside.detail);
                detail.push_str(&format!(
                    " A part of it was damaged, and that file is kept as {kept}. {why}"
                ));
            }
            let aside = self.aside(&kept, DocSetAsideReason::Replaced, detail);
            found.header.set_aside = Some(aside);
            found.limit = 0;
        }
        let instead = Some(found.recorded.clone());
        let before = std::mem::replace(self.state(), found);
        let fault = before.doubt.expect("the file was read because of it");
        Err(Refused { fault, instead })
    }
    /// Writes the document of core to a file of its own beside the journal, if a change of it was ever confirmed. This comes
    /// before anything else is tried, since core can end at any time, and it is done once.
    fn keep_own(&mut self, detail: &str) -> Result<(), Fault> {
        let state = self.state();
        if state.is_new() || state.kept.is_some() {
            return Ok(());
        }
        let (mut header, revision) = (state.header.clone(), state.recorded.revision());
        let bytes = format::begin(&mut header, &state.recorded);
        let kept = kept_name(self.store.path());
        match self.store.keep(&kept, &bytes, Instant::now() + PATIENCE) {
            Ok(waited) => self.held(&kept, waited, true),
            // It is there with all that it has to have, and nobody needs to open it now.
            Err(failure) if failure.replaced => self.held(&kept, failure.waited, true),
            Err(failure) => return Err(self.cannot_write(&failure)),
        }
        let fields =
            json!({"path":self.store.path(),"keptAs":kept,"revision":revision,"detail":detail});
        self.log(Level::Warn, "journal.replaced", fields, None);
        self.state().kept = Some(kept);
        Ok(())
    }

    /// Starts the journal anew when it has grown enough, or when its header lacks something. If that fails, the old file is
    /// opened again, and the next try comes after the same growth, or after the next change.
    fn shorten(&mut self) {
        let (Some(end), Some(state)) = (self.store.end(), &mut self.state) else {
            return;
        };
        if state.doubt.is_some() || end < state.limit {
            return;
        }
        let (header, recorded) = (state.header.clone(), state.recorded.clone());
        if state.limit > 0 {
            state.limit = end + state.growth;
        }
        let started = self.start(header, recorded, None);
        let replaced = started.is_ok();
        let Err(Fault::CannotWrite { path, os_error }) = self.take(started) else {
            return;
        };
        let fields = json!({"path":path,"os_error":os_error,"replaced":replaced});
        self.log(Level::Warn, "journal.notStartedAnew", fields, None);
        // At once, because nobody holds the file now. That it has something else is for the next change to say.
        match self.compare() {
            Ok(None | Some(There::Another(_))) | Err(_) => {}
            Ok(Some(there)) => {
                let _ = self.resolve(there);
            }
        }
    }

    fn end(&mut self) -> Result<(), Fault> {
        let ended = self.leave_in_order();
        // It ends because it was asked to.
        self.unmark();
        ended
    }
    /// If there is a doubt about the file, this is the last time to read it again. Whoever sent a group that was refused
    /// was told that it is not recorded, and the next core would take it for a good one. And what was recorded is lost if
    /// no file has it. Everything else that is wrong with the file is for the next core, which tells the user of it.
    fn leave_in_order(&mut self) -> Result<(), Fault> {
        // Before the file is given back for a moment, in which another core could take the refused group for a good one.
        self.cut_again();
        let state = self.state.as_ref();
        if state.is_none_or(|state| state.doubt.is_none()) {
            return Ok(());
        }
        // Nobody asks this core any more, so the next run has to tell what becomes of the file now.
        self.run.clear();
        let there = match self.compare() {
            // Without a change of its own core has nothing that a file could lack.
            Ok(Some(there)) if !self.state().is_new() => there,
            // With a newer format too the document of core is in a file of its own by now.
            Ok(_) | Err(Fault::Newer { .. }) => return Ok(()),
            Err(fault) => return Err(fault),
        };
        if let There::Same(_) = there {
            return Ok(());
        }
        match self.resolve(there) {
            Err(Refused {
                fault,
                instead: None,
            }) => Err(fault),
            _ => {
                // The header of another document still lacks what the user has to know.
                self.shorten();
                Ok(())
            }
        }
    }

    /// Puts a journal that begins with this document in the place of the file.
    fn start(
        &mut self,
        mut header: Header,
        document: Arc<Document>,
        keep: Option<&Path>,
    ) -> Result<State, Fault> {
        header.set_aside.take_if(|aside| aside.run != self.run);
        let bytes = format::begin(&mut header, &document);
        let state = State::new(header, document, bytes.len() as u64);
        self.put(&bytes, state, keep)
    }
    /// Puts a journal with these bytes, from which this state comes, in the place of the file. When it is there but could
    /// not be flushed or opened again, its state is in doubt.
    fn put(&mut self, bytes: &[u8], mut state: State, keep: Option<&Path>) -> Result<State, Fault> {
        match self.store.start(bytes, keep, Instant::now() + PATIENCE) {
            Ok(waited) => self.held(self.store.path(), waited, true),
            Err(failure) => {
                let fault = self.cannot_write(&failure);
                if !failure.replaced {
                    return Err(fault);
                }
                state.doubt = Some(fault);
            }
        }
        Ok(state)
    }
    /// Goes on with a journal that was started anew. If there is no new one, the state stays.
    fn take(&mut self, started: Result<State, Fault>) -> Result<(), Fault> {
        match started {
            Ok(state) => {
                let doubt = state.doubt.clone();
                self.state = Some(state);
                doubt.map_or(Ok(()), Err)
            }
            Err(fault) => {
                if self.store.end().is_none() {
                    self.state().doubt = Some(fault.clone());
                }
                Err(fault)
            }
        }
    }
    /// Starts the journal anew and keeps the old file under this name.
    fn set_aside(
        &mut self,
        mut header: Header,
        document: Arc<Document>,
        kept: &Path,
        reason: DocSetAsideReason,
        detail: String,
    ) -> Result<State, Fault> {
        // Nothing is lost with an altered file, so it does not hide one of this run with which something may be.
        let told = header.set_aside.as_ref();
        let told = told.filter(|aside| aside.run == self.run && aside.reason != reason);
        if reason != DocSetAsideReason::Altered || told.is_none() {
            header.set_aside = Some(self.aside(kept, reason, detail));
        }
        self.start(header, document, Some(kept))
    }
    fn aside(&self, kept: &Path, reason: DocSetAsideReason, detail: String) -> SetAside {
        SetAside {
            run: self.run.clone(),
            path: self.store.path().to_string_lossy().into(),
            kept_as: kept.to_string_lossy().into(),
            reason,
            detail,
        }
    }
    /// The same for a damaged file. One that has to stay where it is gets closed, so that the user can move it away.
    fn keep_damaged(
        &mut self,
        header: Header,
        document: Arc<Document>,
        reason: DocSetAsideReason,
        mut detail: String,
    ) -> Result<State, Fault> {
        if reason == DocSetAsideReason::Altered {
            detail.push_str(" Core still had the whole document.");
        }
        let mut fields =
            json!({"path":self.store.path(),"revision":document.revision(),"detail":detail});
        let kept = kept_name(self.store.path());
        let started = self.set_aside(header, document, &kept, reason, detail);
        match &started {
            Ok(_) => fields["keptAs"] = json!(kept),
            Err(_) => self.store.close(),
        }
        let code = Some(ErrorCode::StorageCorrupt);
        self.log(Level::Warn, "journal.damaged", fields, code);
        started
    }

    fn state(&mut self) -> &mut State {
        self.state.as_mut().expect("a change needs a document")
    }
    fn cannot_read(&self, failure: &Failure) -> Fault {
        self.held(&failure.path, failure.waited, false);
        Fault::CannotRead {
            path: failure.path.clone(),
            os_error: failure.os_error as u32,
        }
    }
    fn cannot_write(&self, failure: &Failure) -> Fault {
        self.held(&failure.path, failure.waited, failure.replaced);
        Fault::CannotWrite {
            path: failure.path.clone(),
            os_error: failure.os_error as u32,
        }
    }
    fn unusable(&self, why: Unusable) -> Fault {
        let path = self.store.path().into();
        match why {
            Unusable::Read(error) => Fault::CannotRead {
                path,
                os_error: error.raw_os_error().unwrap_or(0) as u32,
            },
            Unusable::Newer(format) => Fault::Newer { path, format },
            Unusable::Corrupt(detail) => Fault::Corrupt { path, detail },
        }
    }
    /// How long files are held on the machines of users is only known from this line. There is one, and not one for each
    /// try, for a file that keeps the journal closed all the time.
    fn held(&self, path: &Path, waited: Option<Waited>, ok: bool) {
        if let Some(waited) = waited {
            let fault = Fault::CannotRead {
                path: path.into(),
                os_error: waited.os_error as u32,
            };
            if !ok && self.failed.as_ref() == Some(&fault) {
                return;
            }
            let fields = json!({"path":path,"tries":waited.tries,"waited_ms":waited.time.as_millis() as u64,
                "os_error":waited.os_error,"ok":ok});
            self.log(Level::Warn, "storage.held", fields, None);
        }
    }
    fn log(&self, level: Level, event: &str, fields: Value, code: Option<ErrorCode>) {
        write_log(&self.log, level, event, fields, code.map(ErrorCode::as_str));
    }
}
