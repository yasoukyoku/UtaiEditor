// SPDX-License-Identifier: GPL-3.0-or-later
//! The document as core has it: the recorded one, the changes that wait for their record, and the requests that came
//! before the journal was open (docs/dev/core.md, "The document at work"). Nothing here touches a file or a pipe.
use crate::{
    journal::{Fault, Group, Job, SETTLED_AFTER, entry},
    runtime::app_error,
};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};
use utai_doc::Document;
use utai_errors::ErrorCode;
use utai_ipc::Id;
use utai_protocol::{methods::DOC_RECOVER, types::*};

/// So many changes and exports can be without an answer, and so many requests can wait for the opening, or so many bytes
/// of them. What comes on top is refused at once.
const WAITING: usize = 1024;
const WAITING_BYTES: usize = 4 << 20;
/// How long a request waits for the opening, and an export for the changes before it.
pub(crate) const WAIT_LIMIT: Duration = Duration::from_secs(10);
/// How long core leaves a journal alone that it could not read, before it tries again by itself.
const AGAIN: Duration = Duration::from_secs(5);

pub(crate) enum State {
    /// The journal thread is reading the journal, or puts a new one in its place.
    Opening(Opening),
    Open(Open),
    Closed(Closed),
}
impl State {
    /// What the journal thread has to do now although nobody asked for it.
    pub fn due(&mut self, now: Instant) -> Option<Job> {
        match self {
            State::Closed(closed) if closed.is_due(now) => Some(Job::Open { again: false }),
            State::Open(open) => {
                let settled = open.settled.take_if(|at| now >= *at);
                settled.map(|_| Job::Settled)
            }
            _ => None,
        }
    }
}

#[derive(Default)]
pub(crate) struct Opening {
    /// Why there was no document before. Nothing at the start of core.
    pub before: Option<ErrorObject>,
    /// Whether the journal thread puts a new journal in the place of the old one, as the user chose.
    pub new: bool,
    /// Whether core has opened the journal again by itself, now or before.
    pub tried: bool,
    /// When it is time for that if this one, which the user wants, does not help.
    pub again: Option<Instant>,
    pub early: Early,
}

/// There is no document.
pub(crate) struct Closed {
    pub error: ErrorObject,
    /// When core tries again by itself.
    again: Option<Instant>,
    /// Whether core has tried again by itself already.
    tried: bool,
}
impl Closed {
    /// `tried` and `again` are those of the opening that has ended so.
    pub fn new(error: ErrorObject, now: Instant, tried: bool, again: Option<Instant>) -> Self {
        // Whatever keeps core from reading the file can go away. A damaged or a newer file stays what it is.
        let held = error.code == ErrorCode::StorageCannotRead.as_str();
        Self {
            error,
            again: held.then(|| again.unwrap_or(now + AGAIN)),
            tried,
        }
    }
    /// The opening that begins with this job. One that the user wants does not put off that of core.
    pub fn opening(&self, job: &Job) -> Opening {
        let by_itself = matches!(job, Job::Open { again: false });
        Opening {
            before: Some(self.error.clone()),
            new: matches!(job, Job::New | Job::Before),
            tried: self.tried || by_itself,
            again: self.again.filter(|_| !by_itself),
            early: Early::default(),
        }
    }
    /// Whether the document can be there in a moment, as when a virus scanner looks at the journal.
    pub fn is_brief(&self) -> bool {
        self.again.is_some() && !self.tried
    }
    /// Whether core has to try again by itself now.
    fn is_due(&self, now: Instant) -> bool {
        self.again.is_some_and(|again| now >= again)
    }
    /// Whether the user can choose the document as it was before the record at which core ended.
    pub fn has_before(&self) -> bool {
        self.error.params.get("before") == Some(&json!(true))
    }
}

/// Who gets the answer.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Asker {
    pub session: u64,
    pub id: Id,
}

pub(crate) struct Request {
    pub asker: Asker,
    /// When it came. A request can wait for more than one opening, and for all of them together no longer than for one.
    pub at: Instant,
    pub method: String,
    pub params: Value,
}
impl Request {
    /// One that comes now.
    pub fn new(session: u64, id: Id, method: String, params: Value) -> Self {
        Self {
            asker: Asker { session, id },
            at: Instant::now(),
            method,
            params,
        }
    }
    /// Whether it waits for the end of the opening itself, which is its answer.
    pub fn is_again(&self) -> bool {
        self.method == DOC_RECOVER && self.params["choice"] == json!(DocRecoverChoice::Again)
    }
}

/// The requests that need the document and came before it was there, in their order.
#[derive(Default)]
pub(crate) struct Early(VecDeque<(usize, Request)>);
impl Early {
    pub fn add(&mut self, request: Request) -> Result<(), ErrorObject> {
        let bytes = request.params.to_string().len();
        let waiting: usize = self.0.iter().map(|(bytes, _)| bytes).sum();
        room(self.0.len(), waiting + bytes)?;
        self.0.push_back((bytes, request));
        Ok(())
    }
    /// Takes the requests that wait no longer.
    pub fn take(&mut self, ends: impl Fn(&Request) -> bool) -> Vec<Asker> {
        let mut askers = vec![];
        self.0.retain(|(_, request)| {
            let ends = ends(request);
            if ends {
                askers.push(request.asker.clone());
            }
            !ends
        });
        askers
    }
    pub fn expired(&mut self, now: Instant) -> Vec<Asker> {
        self.take(|request| is_late(request.at, now))
    }
    pub fn into_requests(self) -> impl Iterator<Item = Request> {
        self.0.into_iter().map(|(_, request)| request)
    }
}

/// One job for the journal thread, and who waits for it.
pub(crate) struct Batch {
    pub change: Change,
    /// The document after its last command.
    pub document: Arc<Document>,
    /// The exports that came between its last command and the next one, and so want this document.
    pub exports: Vec<Export>,
    bytes: usize,
}
pub(crate) enum Change {
    Commands(Group, Vec<Command>),
    #[cfg(any(test, feature = "diag"))]
    TestProject(Asker),
}
/// A command that was applied, with the revision after it.
pub(crate) struct Command {
    pub asker: Asker,
    pub client_seq: u64,
    pub revision: u64,
    pub resolved: DocCommand,
}
pub(crate) struct Export {
    pub asker: Asker,
    pub at: Instant,
    pub request: ExportStart,
}

pub(crate) struct Open {
    /// The document that the journal has. Everything that is told or read comes from it.
    recorded: Arc<Document>,
    /// The first one is on its way to the disk. Without any, the recorded document is also the latest one.
    batches: VecDeque<Batch>,
    /// What the user has to know about the file.
    set_aside: Option<DocSetAside>,
    /// When the opening that gave the document counts as one that did not end core. Nothing once that was said.
    settled: Option<Instant>,
}
impl Open {
    pub fn new(recorded: Arc<Document>) -> Self {
        Self {
            recorded,
            batches: VecDeque::new(),
            set_aside: None,
            settled: None,
        }
    }
    /// The same after an opening that ends now and that the journal thread has marked.
    pub fn marked(recorded: Arc<Document>, now: Instant) -> Self {
        Self {
            settled: Some(now + SETTLED_AFTER),
            ..Self::new(recorded)
        }
    }
    pub fn document(&self) -> &Arc<Document> {
        &self.recorded
    }
    pub fn snapshot(&self) -> DocSnapshot {
        DocSnapshot {
            set_aside: self.set_aside.clone(),
            ..self.recorded.snapshot()
        }
    }
    /// Takes what the journal says about its file, and returns whether that is news.
    pub fn hear(&mut self, set_aside: Option<DocSetAside>) -> bool {
        let news = self.set_aside != set_aside;
        self.set_aside = set_aside;
        news
    }
    /// The document with every change that core has taken. A new command applies to it.
    fn latest(&self) -> &Arc<Document> {
        self.batches
            .back()
            .map_or(&self.recorded, |batch| &batch.document)
    }
    pub fn waits(&self) -> bool {
        !self.batches.is_empty()
    }
    fn room(&self, bytes: usize) -> Result<(), ErrorObject> {
        let count = |batch: &Batch| {
            let changes = match &batch.change {
                Change::Commands(_, commands) => commands.len(),
                #[cfg(any(test, feature = "diag"))]
                Change::TestProject(_) => 1,
            };
            changes + batch.exports.len()
        };
        let waiting: usize = self.batches.iter().map(|batch| batch.bytes).sum();
        room(self.batches.iter().map(count).sum(), waiting + bytes)
    }

    /// Takes a command. If nothing is on its way, it goes at once, alone, and the job for it is returned. Otherwise it goes
    /// with the others that wait.
    pub fn apply(
        &mut self,
        asker: Asker,
        request: DocApply,
        ids: &mut dyn FnMut() -> String,
    ) -> Result<Option<Job>, ErrorObject> {
        let (document, resolved) = self.latest().after(&request.command, ids)?;
        let text = entry(&resolved);
        self.room(text.len())?;
        let document = Arc::new(document);
        let command = Command {
            asker,
            client_seq: request.client_seq,
            revision: document.revision(),
            resolved,
        };
        // A batch has one document, so one that an export wants takes no more commands.
        let last = self.batches.iter_mut().skip(1).next_back();
        if let Some(last) = last.filter(|batch| batch.exports.is_empty())
            && let Change::Commands(group, commands) = &mut last.change
            && group.add(&text)
        {
            commands.push(command);
            last.document = document;
            last.bytes += text.len();
            return Ok(None);
        }
        let mut group = Group::default();
        group.add(&text);
        let change = Change::Commands(group, vec![command]);
        Ok(self.push(change, document, text.len()))
    }
    #[cfg(any(test, feature = "diag"))]
    pub fn new_test_project(
        &mut self,
        asker: Asker,
        request: &TestProject,
    ) -> Result<Option<Job>, ErrorObject> {
        self.room(0)?;
        let mut document = Document::clone(self.latest());
        document.new_test_project(request)?;
        Ok(self.push(Change::TestProject(asker), Arc::new(document), 0))
    }
    /// Lets an export wait for the changes before it. If there are none, it is returned and can begin.
    pub fn export(&mut self, export: Export) -> Result<Option<Export>, ErrorObject> {
        let bytes = export.request.output_path.len();
        self.room(bytes)?;
        let Some(last) = self.batches.back_mut() else {
            return Ok(Some(export));
        };
        last.bytes += bytes;
        last.exports.push(export);
        Ok(None)
    }
    /// Takes the exports that have waited too long. The changes go on waiting, because nobody knows yet what becomes of
    /// them.
    pub fn expired(&mut self, now: Instant) -> Vec<Asker> {
        let mut askers = vec![];
        for batch in &mut self.batches {
            batch.exports.retain(|export| {
                let late = is_late(export.at, now);
                if late {
                    batch.bytes -= export.request.output_path.len();
                    askers.push(export.asker.clone());
                }
                !late
            });
        }
        askers
    }
    fn push(&mut self, change: Change, document: Arc<Document>, bytes: usize) -> Option<Job> {
        self.batches.push_back(Batch {
            change,
            document,
            exports: vec![],
            bytes,
        });
        if self.batches.len() > 1 {
            return None;
        }
        self.next_job()
    }
    fn next_job(&mut self) -> Option<Job> {
        let first = self.batches.front_mut()?;
        let document = first.document.clone();
        Some(match &mut first.change {
            Change::Commands(group, _) => Job::Append(std::mem::take(group), document),
            #[cfg(any(test, feature = "diag"))]
            Change::TestProject(_) => Job::Begin(document),
        })
    }

    /// The first batch is recorded. Returns it, and the job for the next one.
    pub fn recorded(&mut self) -> (Batch, Option<Job>) {
        let batch = self.batches.pop_front().expect("a batch was on its way");
        self.recorded = batch.document.clone();
        (batch, self.next_job())
    }
    /// The first batch is not recorded, so nothing that builds on it can be. Returns who waited, in their order. If the
    /// journal has another document, that is the recorded one from now on.
    pub fn refused(&mut self, instead: Option<Arc<Document>>) -> Vec<Asker> {
        if let Some(document) = instead {
            self.recorded = document;
        }
        let mut askers = vec![];
        for batch in self.batches.drain(..) {
            match batch.change {
                Change::Commands(_, commands) => {
                    askers.extend(commands.into_iter().map(|command| command.asker))
                }
                #[cfg(any(test, feature = "diag"))]
                Change::TestProject(asker) => askers.push(asker),
            }
            askers.extend(batch.exports.into_iter().map(|export| export.asker));
        }
        askers
    }
}

fn is_late(at: Instant, now: Instant) -> bool {
    now.saturating_duration_since(at) >= WAIT_LIMIT
}
fn room(count: usize, bytes: usize) -> Result<(), ErrorObject> {
    if count < WAITING && bytes <= WAITING_BYTES {
        return Ok(());
    }
    let detail = "Core has no room for another request before the document is saved.";
    Err(utai_ipc::timeout("core", 0, detail))
}

/// What the user is told of a journal that did not take a change, or that gives no document.
pub(crate) fn error(fault: &Fault, change: bool) -> ErrorObject {
    match fault {
        Fault::CannotRead { path, os_error } if !change => app_error(
            ErrorCode::StorageCannotRead,
            json!({"path":path,"os_error":os_error}),
            "The journal could not be read.",
        ),
        // Without a change, only the choice of a new journal writes.
        Fault::CannotWrite { path, os_error } if !change => app_error(
            ErrorCode::JournalNotKept,
            json!({"path":path,"os_error":os_error}),
            "The journal could not be kept under another name, so no new one took its place.",
        ),
        Fault::NotReplayed {
            path,
            starts,
            before,
        } => app_error(
            ErrorCode::JournalNotReplayed,
            json!({"path":path,"starts":starts,"before":before}),
            "Core ended each time while it opened the journal or shortly after, so it did not open it again.",
        ),
        // Before some changes the journal is read again.
        Fault::CannotRead { path, os_error } | Fault::CannotWrite { path, os_error } => app_error(
            ErrorCode::JournalWriteFailed,
            json!({"path":path,"os_error":os_error}),
            // An export that waited for the change gets this too.
            "A change could not be recorded in the journal. It was not made, and nothing that waited for it was begun.",
        ),
        Fault::Newer { path, format } => app_error(
            ErrorCode::StorageFormatNewer,
            json!({"path":path,"format":format}),
            "A newer version of UtaiEditor wrote the journal.",
        ),
        Fault::Corrupt { path, detail } => app_error(
            ErrorCode::StorageCorrupt,
            json!({"path":path}),
            &format!("The journal is damaged: {detail}."),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::from_value;

    fn asker(id: i64) -> Asker {
        Asker {
            session: 1,
            id: Id::Number(id),
        }
    }
    fn track(name: &str) -> DocApply {
        let command = json!({"op":"track.add","fields":{"name":name,"kind":"audio"}});
        from_value(json!({"clientSeq":0,"command":command})).unwrap()
    }
    fn export(id: i64) -> Export {
        let request = json!({"outputPath":"out.wav","format":"wav","bitDepth":24,"sampleFormat":"int",
            "includeMetronome":false});
        Export {
            asker: asker(id),
            at: Instant::now(),
            request: from_value(request).unwrap(),
        }
    }
    fn add(open: &mut Open, id: i64) -> Option<Job> {
        let mut ids = || format!("00000000-0000-4000-8000-{id:012}");
        open.apply(asker(id), track("Audio"), &mut ids).unwrap()
    }
    /// The revision of the document of a job, and the number of its commands.
    fn shape(job: Option<Job>) -> (u64, u64) {
        match job {
            Some(Job::Append(group, document)) => (document.revision(), group.commands()),
            Some(Job::Begin(document)) => (document.revision(), 0),
            _ => panic!("no change"),
        }
    }
    fn revisions(batch: &Batch) -> Vec<(i64, u64)> {
        let Change::Commands(_, commands) = &batch.change else {
            panic!("no commands");
        };
        let revision = |command: &Command| match command.asker.id {
            Id::Number(id) => (id, command.revision),
            _ => panic!("no number"),
        };
        commands.iter().map(revision).collect()
    }
    fn code(error: ErrorObject) -> (String, Value) {
        (error.code, json!(error.params))
    }
    fn full() -> (String, Value) {
        let params = json!({"component":"core","timeout_ms":0});
        ("IPC_TIMEOUT".into(), params)
    }

    #[test]
    fn a_lone_command_goes_at_once_and_what_waits_goes_together() {
        let mut open = Open::new(Arc::default());
        assert_eq!(shape(add(&mut open, 1)), (1, 1));
        for id in 2..=6 {
            assert!(add(&mut open, id).is_none());
        }
        // Nothing of it is in the document that anybody gets to see.
        assert_eq!(
            (open.document().revision(), open.latest().revision()),
            (0, 6)
        );
        let (batch, next) = open.recorded();
        assert_eq!(revisions(&batch), [(1, 1)]);
        assert_eq!(open.document().revision(), 1);
        assert_eq!(shape(next), (6, 5));
        let (batch, next) = open.recorded();
        assert_eq!(revisions(&batch), [(2, 2), (3, 3), (4, 4), (5, 5), (6, 6)]);
        assert!(next.is_none() && !open.waits());
        assert_eq!(open.document().tracks().len(), 6);
        assert_eq!(shape(add(&mut open, 7)), (7, 1));
    }

    #[test]
    fn an_export_gets_the_document_of_the_commands_before_it_and_no_later_one() {
        let mut open = Open::new(Arc::default());
        assert!(open.export(export(1)).unwrap().is_some());
        add(&mut open, 2);
        assert!(open.export(export(3)).unwrap().is_none());
        add(&mut open, 4);
        assert!(open.export(export(5)).unwrap().is_none());
        add(&mut open, 6);
        let mut seen = vec![];
        while open.waits() {
            let (batch, _) = open.recorded();
            let exports = batch.exports.iter().map(|export| export.asker.clone());
            seen.push((batch.document.revision(), exports.collect::<Vec<_>>()));
        }
        assert_eq!(
            seen,
            [(1, vec![asker(3)]), (2, vec![asker(5)]), (3, vec![])]
        );
    }

    #[test]
    fn an_export_waits_ten_seconds_for_the_changes_before_it_and_they_go_on_waiting() {
        let mut open = Open::new(Arc::default());
        let start = Instant::now();
        let limit = Duration::from_secs(10);
        let bytes = |open: &Open| open.batches.iter().map(|b| b.bytes).sum::<usize>();
        for id in [1, 2] {
            add(&mut open, id);
        }
        let without = bytes(&open);
        for (id, at) in [(3, start), (4, start + Duration::from_secs(1))] {
            let export = Export { at, ..export(id) };
            assert!(open.export(export).unwrap().is_none());
        }
        assert_eq!(
            open.expired(start + limit - Duration::from_millis(1)),
            vec![]
        );
        assert_eq!(open.expired(start + limit), [asker(3)]);
        assert_eq!(open.expired(start + 2 * limit), [asker(4)]);
        assert_eq!(bytes(&open), without);
        // The group of the second change takes commands again.
        assert!(add(&mut open, 5).is_none());
        assert_eq!(shape(open.recorded().1), (3, 2));
        assert!(open.recorded().0.exports.is_empty());
    }

    #[test]
    fn a_group_that_is_full_goes_with_the_document_after_its_own_last_command() {
        let mut open = Open::new(Arc::default());
        let format = json!({"op":"project.setFormat","fields":{"sampleRateHz":48000,"bpm":120}});
        let format = from_value(json!({"clientSeq":0,"command":format})).unwrap();
        open.apply(asker(1), format, &mut String::new).unwrap();
        add(&mut open, 2);
        let track = open.latest().tracks()[0].track_id.clone();
        let clip = |open: &mut Open, id: i64| {
            let path = format!(r"\\server\share\{}.wav", "x".repeat(400 << 10));
            let fields = json!({"trackId":track,"sourcePath":path,"sourceStartFrame":0,"timelineStartTick":0,
                "lengthFrames":1000});
            let command = json!({"op":"clip.add","fields":fields});
            let request = from_value(json!({"clientSeq":0,"command":command})).unwrap();
            let mut ids = || format!("00000000-0000-4000-8000-{id:012}");
            open.apply(asker(id), request, &mut ids)
        };
        for id in 3..=12 {
            assert!(clip(&mut open, id).unwrap().is_none());
        }
        // The eleventh is over 4 MiB, and nothing of it stays.
        assert_eq!(code(clip(&mut open, 13).err().unwrap()), full());
        assert_eq!(open.latest().revision(), 12);
        let mut shapes = vec![];
        while let (_, Some(next)) = open.recorded() {
            shapes.push(shape(Some(next)));
        }
        assert_eq!(shapes, [(4, 3), (6, 2), (8, 2), (10, 2), (12, 2)]);
        assert_eq!(open.document().revision(), 12);
        assert!(clip(&mut open, 14).unwrap().is_some());
    }

    #[test]
    fn a_thousand_and_twenty_four_may_wait() {
        let mut open = Open::new(Arc::default());
        for id in 0..1022 {
            add(&mut open, id);
        }
        assert!(open.export(export(1022)).unwrap().is_none());
        add(&mut open, 1023);
        let mut ids = || String::from("00000000-0000-4000-8000-999999999999");
        let refused = open.apply(asker(1024), track("Audio"), &mut ids);
        assert_eq!(code(refused.err().unwrap()), full());
        assert_eq!(code(open.export(export(1025)).err().unwrap()), full());
        // Where there is room it would be refused for its parameters.
        let project = json!({"template":"wavPlayback","seed":1,"params":{}});
        let project: TestProject = from_value(project).unwrap();
        let refused = open.new_test_project(asker(1026), &project);
        assert_eq!(code(refused.err().unwrap()), full());
        // A command that is not valid gets its own error.
        let refused = open.apply(asker(1027), track(""), &mut ids);
        assert_eq!(refused.err().unwrap().code, "DOC_COMMAND_INVALID");
        assert_eq!(open.latest().revision(), 1023);
    }

    #[test]
    fn a_change_that_is_not_recorded_takes_everything_behind_it_along() {
        let mut open = Open::new(Arc::default());
        add(&mut open, 1);
        open.recorded();
        for id in 2..=4 {
            add(&mut open, id);
        }
        assert!(open.export(export(5)).unwrap().is_none());
        assert_eq!(open.refused(None), [2, 3, 4, 5].map(asker));
        assert_eq!(
            (open.document().revision(), open.latest().revision()),
            (1, 1)
        );
        // The next one builds on what is recorded.
        assert_eq!(shape(add(&mut open, 6)), (2, 1));

        // The journal has another document, which can have a lower revision.
        let other = Arc::new(Document::default());
        assert_eq!(open.refused(Some(other.clone())), [asker(6)]);
        assert!(Arc::ptr_eq(open.document(), &other) && Arc::ptr_eq(open.latest(), &other));
        assert_eq!(shape(add(&mut open, 7)), (1, 1));
    }

    #[test]
    fn a_test_project_is_a_job_of_its_own_and_goes_on_counting() {
        let mut open = Open::new(Arc::default());
        let params = json!({"wavPath":r"\\server\share\a.wav","lengthFrames":1000});
        let project = json!({"template":"wavPlayback","seed":1,"params":params});
        let project: TestProject = from_value(project).unwrap();
        add(&mut open, 1);
        let job = open.new_test_project(asker(2), &project).unwrap();
        assert!(job.is_none());
        assert!(add(&mut open, 3).is_none());
        let (_, next) = open.recorded();
        assert_eq!(shape(next), (4, 0));
        let (batch, next) = open.recorded();
        assert!(matches!(batch.change, Change::TestProject(to) if to == asker(2)));
        assert_eq!(shape(next), (5, 1));
    }

    #[test]
    fn a_request_waits_ten_seconds_for_all_openings_together() {
        let start = Instant::now();
        let request = |id, at, bytes| Request {
            asker: asker(id),
            at,
            method: "doc.apply".into(),
            params: json!("x".repeat(bytes)),
        };
        let second = start + Duration::from_secs(1);
        let mut early = Early::default();
        // The first one waited for another opening already, behind the one that led to this opening.
        early.add(request(2, second, 10)).unwrap();
        early.add(request(1, start, 10)).unwrap();
        let limit = Duration::from_secs(10);
        assert_eq!(
            early.expired(start + limit - Duration::from_millis(1)),
            vec![]
        );
        assert_eq!(early.expired(start + limit), [asker(1)]);
        assert_eq!(early.expired(second + limit), [asker(2)]);
        assert_eq!(early.expired(second + limit), vec![]);

        for id in 0..4 {
            early.add(request(id, start, (1 << 20) - 2)).unwrap();
        }
        assert_eq!(code(early.add(request(4, start, 0)).unwrap_err()), full());
        let waited: Vec<_> = early.into_requests().map(|request| request.asker).collect();
        assert_eq!(waited, [0, 1, 2, 3].map(asker));
        let mut early = Early::default();
        for id in 0..1024 {
            early.add(request(id, start, 0)).unwrap();
        }
        assert_eq!(
            code(early.add(request(1024, start, 0)).unwrap_err()),
            full()
        );
    }

    #[test]
    fn an_opening_counts_until_core_has_had_the_document_for_a_while() {
        let start = Instant::now();
        let after = SETTLED_AFTER;
        let mut state = State::Open(Open::marked(Arc::default(), start));
        assert!(
            state
                .due(start + after - Duration::from_millis(1))
                .is_none()
        );
        assert!(matches!(state.due(start + after), Some(Job::Settled)));
        assert!(state.due(start + 2 * after).is_none(), "said twice");
        // A journal that the user has just begun has no mark.
        let mut state = State::Open(Open::new(Arc::default()));
        assert!(state.due(start + 2 * after).is_none());
    }

    #[test]
    fn every_fault_of_the_journal_has_an_error_for_the_user() {
        let path = std::path::PathBuf::from("journal");
        let read = Fault::CannotRead {
            path: path.clone(),
            os_error: 33,
        };
        let write = Fault::CannotWrite {
            path: path.clone(),
            os_error: 112,
        };
        let newer = Fault::Newer {
            path: path.clone(),
            format: 2,
        };
        let not_replayed = |before| Fault::NotReplayed {
            path: "journal".into(),
            starts: 2,
            before,
        };
        let detail = "the checksum is wrong".into();
        let corrupt = Fault::Corrupt { path, detail };
        let read_params = json!({"path":"journal","os_error":33});
        let write_params = json!({"path":"journal","os_error":112});
        for (fault, change, name, params) in [
            (&read, false, "STORAGE_CANNOT_READ", read_params.clone()),
            (&read, true, "JOURNAL_WRITE_FAILED", read_params),
            (&write, false, "JOURNAL_NOT_KEPT", write_params.clone()),
            (&write, true, "JOURNAL_WRITE_FAILED", write_params),
            (
                &newer,
                false,
                "STORAGE_FORMAT_NEWER",
                json!({"path":"journal","format":2}),
            ),
            (
                &newer,
                true,
                "STORAGE_FORMAT_NEWER",
                json!({"path":"journal","format":2}),
            ),
            (
                &corrupt,
                false,
                "STORAGE_CORRUPT",
                json!({"path":"journal"}),
            ),
        ] {
            assert_eq!(code(error(fault, change)), (name.into(), params));
        }
        // Core tries again by itself what can go away by itself, and nothing else.
        let now = Instant::now();
        let again = Duration::from_secs(5);
        for (fault, tries, before) in [
            (&read, true, false),
            (&newer, false, false),
            (&corrupt, false, false),
            (&not_replayed(true), false, true),
            (&not_replayed(false), false, false),
        ] {
            // Audio is left alone only until core has tried again once.
            assert!(!Closed::new(error(fault, false), now, true, None).is_brief());
            let closed = Closed::new(error(fault, false), now, false, None);
            assert_eq!(closed.is_brief(), tries, "{fault:?}");
            assert_eq!(closed.has_before(), before, "{fault:?}");
            let mut closed = State::Closed(closed);
            let early = closed.due(now + again - Duration::from_millis(1));
            assert!(early.is_none());
            let due = matches!(closed.due(now + again), Some(Job::Open { again: false }));
            assert_eq!(due, tries, "{fault:?}");
        }
        // The tries of the user do not put off that of core, and do not hide that it has failed.
        let fails = |closed: Closed, job, at: Instant| {
            let opening = closed.opening(&job);
            Closed::new(error(&read, false), at, opening.tried, opening.again)
        };
        let mut closed = Closed::new(error(&read, false), now, false, None);
        for (own, time) in [(false, 5), (true, 11)] {
            for second in 1..5 {
                let at = now + Duration::from_secs(time - 5 + second);
                closed = fails(closed, Job::Open { again: true }, at);
                assert!(!closed.is_due(at));
                assert_eq!(closed.is_brief(), !own);
            }
            let due = now + Duration::from_secs(time);
            assert!(closed.is_due(due));
            // This try takes a second.
            closed = fails(
                closed,
                Job::Open { again: false },
                due + Duration::from_secs(1),
            );
        }
        let params = json!({"path":"journal","starts":2,"before":true});
        let refused = code(error(&not_replayed(true), false));
        assert_eq!(refused, ("JOURNAL_NOT_REPLAYED".into(), params));
        let detail = error(&corrupt, false).english_detail;
        assert_eq!(detail, "The journal is damaged: the checksum is wrong.");
    }
}
