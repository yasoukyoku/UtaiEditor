// SPDX-License-Identifier: GPL-3.0-or-later
//! The journal thread. It alone touches the journal, so that heartbeats, playback and snapshots go on whatever the disk
//! does.
use super::{
    format::{self, Content, Group, Header, Rest, SetAside, Unusable},
    store::Store,
};
use crate::{links, platform, runtime::write_log};
use serde_json::{Value, json};
use std::{
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};
use utai_doc::Document;
use utai_errors::ErrorCode;
use utai_log::{Level, Logger};
use utai_protocol::types::ErrorObject;
use utai_storage::{Failure, PATIENCE, Waited, kept_name};
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_FILE_EXISTS};

/// The journal is started anew when it has grown by this much, or by its base if that is longer.
pub(crate) const GROWTH: u64 = 4 << 20;
/// A group that takes longer than this is logged.
const SLOW: Duration = Duration::from_secs(1);

pub(crate) enum Job {
    /// Opens the journal, at the start and again as long as there is no document.
    Open,
    /// Records a group. The document is the one after its last command.
    Append(Group, Arc<Document>),
    /// Starts the journal anew with the document of `doc.newTestProject`, under a new id. Its header says that it is a
    /// test. No release has this job, so none can write that.
    #[cfg(any(test, feature = "diag"))]
    Begin(Arc<Document>),
    /// Sets the journal aside and starts with an empty document. Only a user can ask for this, when there is none, and
    /// no page can yet.
    #[cfg(test)]
    New,
}

/// Each job gets one, in the order of the jobs.
#[derive(Debug)]
pub(crate) struct Answer {
    pub outcome: Outcome,
    /// The file that was set aside in this run, by this core or by one before it.
    pub set_aside: Option<SetAside>,
    /// What is wrong with a file that could not be set aside yet. The document is the one before the damage.
    pub damage: Option<String>,
}

#[derive(Debug)]
pub(crate) enum Outcome {
    /// For `Open` and `New`: the document, or why there is none.
    Opened(Result<Arc<Document>, Fault>),
    /// For `Append` and `Begin`: the change is on the disk, or it was refused.
    Recorded(Result<(), Refused>),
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
            };
            for job in receive {
                if !answer(journal.run(job)) {
                    break;
                }
                // Only now, because nobody waits for it.
                journal.shorten();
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
}

/// What core knows of the journal. If the store has none open and there is no doubt, there was no file at the opening.
#[derive(Clone)]
struct State {
    header: Header,
    recorded: Arc<Document>,
    /// How much the journal may grow, and the length at which it is started anew.
    growth: u64,
    limit: u64,
    /// Why the file has to be read again before anything is written to it.
    doubt: Option<Fault>,
    /// What is wrong with the file as long as it cannot be set aside.
    damage: Option<String>,
    /// A group that was refused and that may be in the file all the same, and where it would begin.
    refused: Option<(u64, Vec<u8>)>,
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
        }
    }
}

/// A journal that was read, before anything is done about what stands behind its last good record.
struct Found {
    content: Content,
    /// Why nothing can be written to it.
    read_only: Option<Fault>,
}

fn at_line(line: u64, why: &str) -> String {
    format!("Line {line} of the journal: {why}.")
}

impl<S: Store> Journal<S> {
    fn run(&mut self, job: Job) -> Answer {
        let outcome = match job {
            Job::Open => {
                self.state = None;
                let opened = self.open();
                self.opened(opened)
            }
            #[cfg(test)]
            Job::New => {
                self.state = None;
                let opened = self.new_document();
                self.opened(opened)
            }
            Job::Append(group, document) => Outcome::Recorded(self.append(&group, document)),
            #[cfg(any(test, feature = "diag"))]
            Job::Begin(document) => Outcome::Recorded(self.begin(document)),
        };
        let state = self.state.as_ref();
        let set_aside = state.and_then(|state| state.header.set_aside.clone());
        Answer {
            outcome,
            set_aside: set_aside.filter(|aside| aside.run == self.run),
            damage: state.and_then(|state| state.damage.clone()),
        }
    }
    fn opened(&mut self, opened: Result<State, Fault>) -> Outcome {
        if opened.is_err() {
            // The user can put a good copy in the place of a file that gives no document.
            self.store.close();
        }
        Outcome::Opened(opened.map(|state| {
            let document = state.recorded.clone();
            self.state = Some(state);
            document
        }))
    }

    fn open(&mut self) -> Result<State, Fault> {
        let until = Instant::now() + PATIENCE;
        self.claim(until)?;
        Ok(match self.look(until)? {
            Some(found) => self.settle(found),
            None => State::new(Header::new(platform::uuid()), Arc::default(), 0),
        })
    }
    fn claim(&mut self, until: Instant) -> Result<(), Fault> {
        let claimed = self.store.claim(until);
        claimed.map_err(|failure| self.cannot_read(&failure))
    }

    /// Opens and reads the file, if there is one. This is the one way from the file to a document.
    fn look(&mut self, until: Instant) -> Result<Option<Found>, Fault> {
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
        let mut content = self.read()?;
        if self.cut_refused(&content.header.document)? {
            content = self.read()?;
        }
        Ok(Some(Found { content, read_only }))
    }
    fn read(&mut self) -> Result<Content, Fault> {
        let read = format::read(self.store.content());
        let waited = self.store.waited();
        let ok = !matches!(read, Err(Unusable::Read(_)));
        self.held(self.store.path(), waited, ok);
        read.map_err(|why| self.unusable(why))
    }
    /// Cuts off a group that was refused if the journal of this document ends with it, and says if it did. The sender
    /// was told that it is not recorded. If something stands behind it, another core took it for a good one.
    fn cut_refused(&mut self, document: &str) -> Result<bool, Fault> {
        let Some(State {
            header,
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
        if header.document != document || rest != *line {
            return Ok(false);
        }
        let cut = self.store.cut(*end);
        cut.map_err(|failure| self.cannot_write(&failure))?;
        Ok(true)
    }

    /// Takes the document of the file over. What stands behind its last good record is cut off or set aside; if that
    /// cannot be done now, the document can be read, and the state is in doubt.
    fn settle(&mut self, found: Found) -> State {
        let Found { content, read_only } = found;
        let mut state = State::new(content.header, Arc::new(content.document), content.base_end);
        state.doubt = read_only;
        match content.rest {
            Rest::Damage { line, why } => {
                let detail = at_line(line, &why);
                let (header, document) = (state.header.clone(), state.recorded.clone());
                match self.keep_damaged(header, document, detail.clone(), state.doubt.take()) {
                    Ok(anew) => state = anew,
                    Err(fault) => (state.doubt, state.damage) = (Some(fault), Some(detail)),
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

    #[cfg(test)]
    fn new_document(&mut self) -> Result<State, Fault> {
        let until = Instant::now() + PATIENCE;
        self.claim(until)?;
        let there = self.store.open(false, until);
        let there = there.map_err(|failure| self.cannot_read(&failure))?;
        let header = Header::new(platform::uuid());
        if !there {
            return Ok(State::new(header, Arc::default(), 0));
        }
        let detail = "The user began a new document.".into();
        self.set_aside(header, Arc::default(), detail)
    }

    fn append(&mut self, group: &Group, document: Arc<Document>) -> Result<(), Refused> {
        self.trust()?;
        if self.store.end().is_none() {
            let state = self.state();
            let (header, recorded) = (state.header.clone(), state.recorded.clone());
            let started = self.start(header, recorded, None);
            self.take(started)?;
        }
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

    /// Before anything is written: reads the file again if there is a doubt, and looks for one if there was none, since
    /// a user can have put a copy there. Core never writes what it has in memory over a file that it has not read.
    ///
    /// If the file has something else, the file wins, and the change is refused. If it has less of the same document, or
    /// cannot be read as a journal any more, it is kept under another name, and core goes on with what it has.
    fn trust(&mut self) -> Result<(), Refused> {
        let until = Instant::now() + PATIENCE;
        let doubt = match self.state().doubt.clone() {
            Some(doubt) => {
                self.claim(until)?;
                doubt
            }
            None if self.store.end().is_some() => return Ok(()),
            None => {
                let path = self.store.path().into();
                let os_error = ERROR_FILE_EXISTS;
                let doubt = Fault::CannotWrite { path, os_error };
                self.state().doubt.insert(doubt).clone()
            }
        };
        let found = match self.look(until) {
            Ok(Some(found)) => found,
            Ok(None) => {
                // The next step puts a file there that begins with `recorded`.
                let state = self.state();
                (state.doubt, state.refused) = (None, None);
                return Ok(());
            }
            Err(Fault::Corrupt { detail, .. }) => {
                let detail = format!("The beginning of the journal: {detail}.");
                return self.keep_ours(detail, None);
            }
            Err(fault) => return Err(fault.into()),
        };
        let state = self.state();
        let ours = state.recorded.revision();
        let there = found.content.document.revision();
        if found.content.header.document == state.header.document && there < ours {
            let detail = match &found.content.rest {
                Rest::Damage { line, why } => at_line(*line, why),
                _ => format!("The journal ends at revision {there}, not at {ours}."),
            };
            return self.keep_ours(detail, found.read_only);
        }
        let found = self.settle(found);
        let state = self.state();
        if found.recorded != state.recorded {
            let instead = Some(found.recorded.clone());
            *state = found;
            return Err(Refused {
                fault: doubt,
                instead,
            });
        }
        *state = State {
            limit: state.limit.max(found.limit),
            ..found
        };
        match &state.doubt {
            Some(fault) => Err(fault.clone().into()),
            None => Ok(()),
        }
    }
    fn keep_ours(&mut self, detail: String, read_only: Option<Fault>) -> Result<(), Refused> {
        let detail = format!("{detail} Core still had the whole document.");
        let state = self.state();
        let (header, recorded) = (state.header.clone(), state.recorded.clone());
        let started = self.keep_damaged(header, recorded, detail, read_only);
        Ok(self.take(started)?)
    }

    /// Starts the journal anew when it has grown enough. If that fails, nothing is lost: the old file is opened again,
    /// and the next try comes after the same growth.
    fn shorten(&mut self) {
        let (Some(end), Some(state)) = (self.store.end(), &mut self.state) else {
            return;
        };
        if state.doubt.is_some() || end < state.limit {
            return;
        }
        let (header, recorded) = (state.header.clone(), state.recorded.clone());
        state.limit = end + state.growth;
        let started = self.start(header, recorded, None);
        let replaced = started.is_ok();
        let Err(Fault::CannotWrite { path, os_error }) = self.take(started) else {
            return;
        };
        let fields = json!({"path":path,"os_error":os_error,"replaced":replaced});
        self.log(Level::Warn, "journal.notStartedAnew", fields, None);
        // At once, because nobody holds the file now. That it has something else is for the next change to say.
        let state = self.state.clone();
        if self.trust().is_err_and(|refused| refused.instead.is_some()) {
            self.state = state;
        }
    }

    /// Puts a journal that begins with this document in the place of the file. When the new one is there but could not
    /// be flushed or opened again, its state is in doubt.
    fn start(
        &mut self,
        mut header: Header,
        document: Arc<Document>,
        keep: Option<&Path>,
    ) -> Result<State, Fault> {
        header.set_aside.take_if(|aside| aside.run != self.run);
        let bytes = format::begin(&mut header, &document);
        let mut state = State::new(header, document, bytes.len() as u64);
        match self.store.start(&bytes, keep, Instant::now() + PATIENCE) {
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
    /// Starts the journal anew and keeps the old file under another name.
    fn set_aside(
        &mut self,
        mut header: Header,
        document: Arc<Document>,
        detail: String,
    ) -> Result<State, Fault> {
        let kept = kept_name(self.store.path());
        header.set_aside = Some(SetAside {
            run: self.run.clone(),
            path: self.store.path().to_string_lossy().into(),
            kept_as: kept.to_string_lossy().into(),
            detail,
        });
        self.start(header, document, Some(&kept))
    }
    /// The same for a damaged file, which stays where it is if it can only be read.
    fn keep_damaged(
        &mut self,
        header: Header,
        document: Arc<Document>,
        detail: String,
        read_only: Option<Fault>,
    ) -> Result<State, Fault> {
        let mut fields =
            json!({"path":self.store.path(),"revision":document.revision(),"detail":detail});
        let started = match read_only {
            Some(fault) => Err(fault),
            None => self.set_aside(header, document, detail),
        };
        if let Ok(state) = &started {
            fields["keptAs"] = json!(state.header.set_aside.as_ref().map(|aside| &aside.kept_as));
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
    /// How long files are held on the machines of users is only known from this line.
    fn held(&self, path: &Path, waited: Option<Waited>, ok: bool) {
        if let Some(waited) = waited {
            let fields = json!({"path":path,"tries":waited.tries,"waited_ms":waited.time.as_millis() as u64,
                "os_error":waited.os_error,"ok":ok});
            self.log(Level::Warn, "storage.held", fields, None);
        }
    }
    fn log(&self, level: Level, event: &str, fields: Value, code: Option<ErrorCode>) {
        write_log(&self.log, level, event, fields, code.map(ErrorCode::as_str));
    }
}
