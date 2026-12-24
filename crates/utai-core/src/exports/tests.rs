// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

const LATE: Duration = Duration::from_millis(AUDIO_REQUEST_TIMEOUT_MS);
const TASK: &str = "12345678-0000-4000-8000-000000000000";
const STATES: [State; 12] = [
    State::Recording,
    State::Asked,
    State::Running,
    State::Cancelling(By::Page),
    State::Cancelling(By::Core),
    State::Cancelling(By::Quit),
    State::Cancelled(By::Page),
    State::Cancelled(By::Core),
    State::Cancelled(By::Quit),
    State::Deciding(By::Core),
    State::Deciding(By::Quit),
    State::Settling,
];

/// A path on a drive. As one text, the privacy check would take it for one of a developer's machine.
pub(crate) fn on_a_drive(path: &str) -> String {
    format!("{}:\\{path}", 'C')
}
pub(crate) fn run_to(output: &str, task: &str) -> ExportRun {
    let run = json!({"taskId":task,"revision":1,"outputPath":output,"tempPath":partial_path(output, task),
        "format":"wav","bitDepth":16,"sampleFormat":"int","rangeFrames":{"startFrame":0,"endFrame":9},
        "includeMetronome":false,"startedAt":"2026-01-01T00:00:00.000+00:00"});
    serde_json::from_value(run).unwrap()
}
fn run() -> ExportRun {
    run_to(&on_a_drive("a.wav"), TASK)
}
fn refused() -> ErrorObject {
    app_error(ErrorCode::ExportRangeEmpty, json!({}), "refused")
}
/// Audio tells the end now. What it only knows from before can be a cancel of a page.
fn finished(outcome: Outcome) -> Event {
    finished_by(outcome, By::Quit)
}
fn finished_by(outcome: Outcome, by: By) -> Event {
    let finished = ExportFinished {
        task_id: TASK.into(),
        outcome,
        error: None,
    };
    Event::Finished(finished, by)
}
/// The next state and what core does, in short words.
fn follows(state: State, event: Event, quits: bool) -> (Option<State>, String) {
    let answer = |answer: Result<String, ErrorObject>| answer.unwrap_or_else(|error| error.code);
    let (next, acts) = step(state, event, &run(), quits);
    let words = acts.into_iter().map(|act| match act {
        Act::Run => "run".into(),
        Act::Answer(given) => format!("start:{}", answer(given.map(|()| "id".into()))),
        Act::Begin => "task".into(),
        Act::Cancel => "cancel".into(),
        Act::AnswerCancel(given) => format!("stop:{}", answer(given.map(|yes| yes.to_string()))),
        Act::Look => "look".into(),
        Act::End((state, error)) => {
            let code = error.map(|error| error.code).unwrap_or_default();
            format!("{state:?} {code}").trim_end().into()
        }
        Act::Forget => "forget".into(),
        Act::Mark(stage) => format!("mark {stage:?}"),
    });
    (next, words.collect::<Vec<_>>().join(", "))
}

#[test]
fn each_answer_and_each_silence_has_its_consequence() {
    use By::*;
    use State::*;
    let yes = || Event::Answered(Ok(true));
    let no = || Event::Answered(Ok(false));
    let settled = Event::Settled;
    let same = |state| (Some(state), "");
    for (state, event, (next, acts)) in [
        (Recording, Event::Recorded(Ok(())), (Some(Asked), "run")),
        (
            Recording,
            Event::Recorded(Err(refused())),
            (None, "start:EXPORT_RANGE_EMPTY, forget"),
        ),
        (
            Recording,
            Event::Waited(LATE),
            (None, "start:IPC_TIMEOUT, forget"),
        ),
        // Audio has not heard of it yet.
        (Recording, Event::LinkLost, same(Recording)),
        (Recording, Event::Forgotten, same(Recording)),
        (Recording, Event::Cancel, (Some(Recording), "stop:false")),
        (
            Asked,
            Event::Taken(Ok(())),
            (Some(Running), "start:id, task"),
        ),
        (
            Asked,
            Event::Taken(Err(refused())),
            (None, "start:EXPORT_RANGE_EMPTY, forget"),
        ),
        (
            Asked,
            Event::Waited(LATE),
            (Some(Cancelling(Core)), "start:IPC_TIMEOUT, task, cancel"),
        ),
        (
            Asked,
            Event::LinkLost,
            (Some(Running), "start:IPC_PEER_GONE, task"),
        ),
        (
            Asked,
            finished(Outcome::Completed),
            (None, "start:id, task, Completed, forget"),
        ),
        (Running, Event::Cancel, (Some(Cancelling(Page)), "cancel")),
        (Running, Event::LinkLost, same(Running)),
        (Running, Event::Waited(100 * LATE), same(Running)),
        (Running, Event::Forgotten, (Some(Settling), "look")),
        // Audio was asked to end, and core has not heard of that yet.
        (
            Running,
            finished(Outcome::Cancelled),
            (None, "Failed EXPORT_INTERRUPTED, mark Cancelled(Quit)"),
        ),
        // The core before had cancelled it, or this one over a link that has ended.
        (
            Running,
            finished_by(Outcome::Cancelled, Page),
            (None, "Cancelled, forget"),
        ),
        (Cancelling(Page), Event::Cancel, same(Cancelling(Page))),
        (
            Cancelling(Page),
            yes(),
            (Some(Cancelled(Page)), "stop:true, mark Cancelled(Page)"),
        ),
        (Cancelling(Page), no(), (Some(Running), "stop:false")),
        (
            Cancelling(Page),
            Event::Answered(Err(refused())),
            (Some(Running), "stop:EXPORT_RANGE_EMPTY"),
        ),
        (
            Cancelling(Page),
            Event::LinkLost,
            (Some(Running), "stop:IPC_PEER_GONE"),
        ),
        (
            Cancelling(Page),
            Event::Waited(LATE),
            (Some(Settling), "stop:IPC_TIMEOUT, look"),
        ),
        (
            Cancelling(Page),
            Event::Forgotten,
            (Some(Settling), "stop:false, look"),
        ),
        (
            Cancelling(Page),
            finished(Outcome::Completed),
            (None, "stop:false, Completed, forget"),
        ),
        (
            Cancelling(Page),
            finished(Outcome::Cancelled),
            (None, "stop:true, Cancelled, forget"),
        ),
        (
            Cancelling(Core),
            Event::Taken(Ok(())),
            same(Cancelling(Core)),
        ),
        (
            Cancelling(Core),
            Event::Taken(Err(refused())),
            (None, "stop:false, Failed EXPORT_RANGE_EMPTY, forget"),
        ),
        (
            Cancelling(Core),
            yes(),
            (Some(Cancelled(Core)), "stop:true, mark Cancelled(Core)"),
        ),
        (Cancelling(Core), no(), (Some(Deciding(Core)), "stop:false")),
        (
            Cancelling(Core),
            Event::Waited(LATE),
            (Some(Settling), "stop:IPC_TIMEOUT, look"),
        ),
        (
            Cancelled(Page),
            Event::Cancel,
            (Some(Cancelled(Page)), "stop:true"),
        ),
        (Cancelled(Page), Event::LinkLost, same(Cancelled(Page))),
        // The end is told before the look, which can take long.
        (
            Cancelled(Page),
            Event::Waited(LATE),
            (None, "Cancelled, mark Ended, look"),
        ),
        (
            Cancelled(Page),
            Event::Forgotten,
            (None, "Cancelled, mark Ended, look"),
        ),
        (
            Cancelled(Page),
            finished(Outcome::Cancelled),
            (None, "Cancelled, forget"),
        ),
        // The user did not cancel this one.
        (
            Cancelled(Core),
            Event::Waited(LATE),
            (None, "Failed IPC_TIMEOUT, mark Ended, look"),
        ),
        (
            Cancelled(Core),
            finished(Outcome::Cancelled),
            (None, "Failed IPC_TIMEOUT, forget"),
        ),
        // The core before had cancelled it at its end, and had told nobody.
        (
            Cancelled(Quit),
            Event::Forgotten,
            (None, "Failed EXPORT_INTERRUPTED, mark Ended, look"),
        ),
        (
            Cancelled(Quit),
            finished(Outcome::Cancelled),
            (None, "Failed EXPORT_INTERRUPTED, forget"),
        ),
        (
            Deciding(Core),
            Event::Cancel,
            (Some(Deciding(Core)), "stop:false"),
        ),
        (Deciding(Core), Event::LinkLost, (Some(Running), "")),
        (
            Deciding(Core),
            Event::Waited(LATE),
            (Some(Settling), "look"),
        ),
        (
            Deciding(Core),
            finished(Outcome::Completed),
            (None, "Completed, forget"),
        ),
        (
            Deciding(Core),
            finished(Outcome::Cancelled),
            (None, "Failed IPC_TIMEOUT, forget"),
        ),
        (
            Deciding(Core),
            Event::Taken(Err(refused())),
            (None, "Failed EXPORT_RANGE_EMPTY, forget"),
        ),
        (
            Settling,
            settled(Remains::Removed),
            (None, "Failed EXPORT_INTERRUPTED, forget"),
        ),
        // The next core looks again. Audio that was only slow can still make the file.
        (
            Settling,
            settled(Remains::Absent),
            (None, "Lost EXPORT_LOST, mark Ended"),
        ),
        (
            Settling,
            settled(Remains::Unknown),
            (None, "Lost EXPORT_LOST, mark Ended"),
        ),
        (
            Settling,
            Event::Waited(LATE),
            (None, "Lost EXPORT_LOST, mark Ended"),
        ),
        (Settling, Event::Forgotten, same(Settling)),
        (Settling, Event::LinkLost, same(Settling)),
        (Settling, Event::Cancel, (Some(Settling), "stop:false")),
        // Audio was only slow, and knows better than the look.
        (
            Settling,
            finished(Outcome::Completed),
            (None, "Completed, forget"),
        ),
        (
            Settling,
            finished(Outcome::Cancelled),
            (None, "Cancelled, forget"),
        ),
    ] {
        let follows = follows(state, event, false);
        assert_eq!(follows, (next, acts.to_owned()), "{state:?}");
    }
    for state in STATES {
        for quits in [false, true] {
            let still = Event::Waited(LATE - Duration::from_millis(1));
            assert_eq!(follows(state, still, quits), (Some(state), String::new()));
            if state == Recording {
                continue;
            }
            // What audio says of an end is the end, except that it cannot say who cancelled.
            let (next, acts) = follows(state, finished(Outcome::Failed), quits);
            assert_eq!(next, None);
            let end = if quits {
                "Failed EXPORT_FAILED, mark Cancelled(Quit)"
            } else {
                "Failed EXPORT_FAILED, forget"
            };
            assert!(acts.ends_with(end), "{state:?}: {acts}");
        }
    }
}

/// Core was asked to end. The windows may not hear of an end any more, so the next core tells it.
#[test]
fn a_quit_cancels_each_export_once_and_leaves_the_bad_news_to_the_next_core() {
    use By::*;
    use State::*;
    let same = |state| (Some(state), "");
    for (state, event, (next, acts)) in [
        (Running, Event::Quit, (Some(Cancelling(Quit)), "cancel")),
        // Audio has not answered `export.run`. It becomes a task first.
        (Asked, Event::Quit, same(Asked)),
        (Cancelling(Page), Event::Quit, same(Cancelling(Page))),
        (Cancelling(Quit), Event::Quit, same(Cancelling(Quit))),
        (Cancelled(Quit), Event::Quit, same(Cancelled(Quit))),
        (Deciding(Quit), Event::Quit, same(Deciding(Quit))),
        (Settling, Event::Quit, same(Settling)),
        (
            Cancelling(Quit),
            Event::Answered(Ok(true)),
            (Some(Cancelled(Quit)), "stop:true, mark Cancelled(Quit)"),
        ),
        // Audio is not asked again.
        (
            Cancelling(Quit),
            Event::Answered(Ok(false)),
            (Some(Deciding(Quit)), "stop:false"),
        ),
        (
            Cancelling(Quit),
            Event::Answered(Err(refused())),
            (Some(Deciding(Quit)), "stop:EXPORT_RANGE_EMPTY"),
        ),
        (
            Cancelled(Quit),
            finished(Outcome::Cancelled),
            (None, "Failed EXPORT_INTERRUPTED, mark Cancelled(Quit)"),
        ),
        // Audio has ended meanwhile, so the next core looks at the partial file.
        (
            Cancelled(Quit),
            Event::Forgotten,
            (None, "Failed EXPORT_INTERRUPTED, mark Cancelled(Quit)"),
        ),
        (
            Deciding(Quit),
            finished(Outcome::Completed),
            (None, "Completed, forget"),
        ),
        (
            Settling,
            Event::Settled(Remains::Removed),
            (None, "Failed EXPORT_INTERRUPTED, mark Cancelled(Quit)"),
        ),
        // The record is as it was.
        (
            Settling,
            Event::Settled(Remains::Absent),
            (None, "Lost EXPORT_LOST"),
        ),
        // The user knows what he cancelled.
        (
            Cancelled(Page),
            finished(Outcome::Cancelled),
            (None, "Cancelled, forget"),
        ),
        (
            Cancelled(Page),
            Event::Forgotten,
            (None, "Cancelled, mark Ended, look"),
        ),
    ] {
        let follows = follows(state, event, true);
        assert_eq!(follows, (next, acts.to_owned()), "{state:?}");
    }
}

/// Every order of events up to this length, whether they can come so or not.
const LENGTH: usize = 6;
/// What the pages, the table and the disk have of one export.
#[derive(Clone, Default)]
struct Heard {
    started: usize,
    /// Whether the page that wanted the export has its id.
    has_id: bool,
    is_task: bool,
    ended: Option<TaskState>,
    cancels: usize,
    accepted: bool,
    runs: usize,
    looks: usize,
    record: Option<Stage>,
    quits: bool,
}

#[test]
fn whatever_comes_in_whatever_order_everybody_gets_one_answer_and_no_end_changes() {
    fn event(number: usize) -> Event {
        match number {
            0 => Event::Taken(Ok(())),
            1 => Event::Taken(Err(refused())),
            2 => Event::Cancel,
            3 => Event::Answered(Ok(true)),
            4 => Event::Answered(Ok(false)),
            5 => Event::Waited(LATE),
            6 => Event::LinkLost,
            7 => finished(Outcome::Completed),
            8 => finished(Outcome::Cancelled),
            9 => Event::Forgotten,
            10 => Event::Settled(Remains::Removed),
            11 => Event::Settled(Remains::Absent),
            12 => Event::Settled(Remains::Unknown),
            13 => Event::Recorded(Ok(())),
            14 => Event::Recorded(Err(refused())),
            15 => finished_by(Outcome::Cancelled, By::Page),
            _ => Event::Quit,
        }
    }
    fn go(state: State, heard: &Heard, length: usize, run: &ExportRun, ends: &mut usize) {
        for number in 0..17 {
            // A page can only cancel what is a task.
            if number == 2 && !heard.is_task {
                continue;
            }
            let mut heard = heard.clone();
            heard.cancels += usize::from(number == 2);
            heard.quits |= number == 16;
            if (state, number) == (State::Recording, 13) {
                heard.record = Some(Stage::Open);
            }
            let (next, acts) = step(state, event(number), run, heard.quits);
            for act in acts {
                let of_the_disk = matches!(act, Act::Look | Act::Forget | Act::Mark(_));
                assert!(heard.ended.is_none() || of_the_disk, "an end is the end");
                match act {
                    Act::Run => heard.runs += 1,
                    Act::Answer(answer) => {
                        heard.started += 1;
                        heard.has_id = answer.is_ok();
                    }
                    Act::Begin => {
                        assert!(!heard.is_task);
                        heard.is_task = true;
                    }
                    Act::Cancel => assert!(heard.is_task),
                    Act::AnswerCancel(answer) => {
                        heard.cancels = 0;
                        heard.accepted |= answer == Ok(true);
                    }
                    Act::Look => {
                        // A look can stand still for ever, so the record says before it what the user knows.
                        assert!(next.is_some() || heard.record == Some(Stage::Ended));
                        heard.looks += 1;
                    }
                    Act::End((end, error)) => {
                        assert!(heard.is_task);
                        let says_why = end == TaskState::Failed || end == TaskState::Lost;
                        assert_eq!(error.is_some(), says_why);
                        // An accepted cancel is no loss, whatever else happens.
                        assert!(!heard.accepted || end != TaskState::Lost);
                        heard.ended = Some(end);
                    }
                    Act::Forget => heard.record = None,
                    Act::Mark(stage) => heard.record = Some(stage),
                }
            }
            // Audio is asked once, with a record on the disk, and the partial file is looked at once.
            let recorded = next != Some(State::Recording) && heard.has_id;
            assert!(heard.runs == 1 || !recorded);
            assert!(heard.runs <= 1 && heard.looks <= 1);
            // The page that asked for the export has one answer as soon as core knows what to say.
            let waits = matches!(next, Some(State::Recording | State::Asked));
            assert_eq!(heard.started, usize::from(!waits));
            // Who has no id has an error, and then there is no export, or it is a task that others see.
            assert!(!heard.has_id || heard.is_task);
            // The record says what the next core has to know if this one ends now.
            use TaskState::*;
            let untold = Some(Stage::Cancelled(By::Quit));
            let is_right = match (next, heard.ended.as_ref()) {
                (Some(State::Recording), _) | (None, None | Some(Completed)) => {
                    heard.record.is_none()
                }
                (Some(State::Cancelled(by)), _) => heard.record == Some(Stage::Cancelled(by)),
                (Some(_), _) => heard.record == Some(Stage::Open),
                (None, Some(Failed)) if heard.quits => heard.record == untold,
                (None, Some(Lost)) if heard.quits => heard.record == Some(Stage::Open),
                (None, Some(Lost)) => heard.record == Some(Stage::Ended),
                (None, Some(Failed)) if heard.record == untold => number == 8,
                (None, _) => [None, Some(Stage::Ended)].contains(&heard.record),
            };
            assert!(is_right, "{state:?} {number} {:?}", heard.record);
            let Some(next) = next else {
                assert_eq!(heard.cancels, 0, "a page waits for a cancel for ever");
                assert_eq!(heard.ended.is_some(), heard.is_task);
                *ends += 1;
                continue;
            };
            assert!(waits || heard.is_task);
            let waits = matches!(next, State::Cancelling(_));
            assert!(waits || heard.cancels == 0);
            if length > 1 {
                go(next, &heard, length - 1, run, ends);
            }
        }
    }
    let mut ends = 0;
    go(
        State::Recording,
        &Heard::default(),
        LENGTH,
        &run(),
        &mut ends,
    );
    assert!(ends > 1000);
}

#[test]
fn the_partial_file_lies_beside_the_new_one_and_has_the_beginning_of_the_task_id() {
    let path = partial_path("folder/file.wav", TASK);
    assert_eq!(path, "folder/file.wav.12345678.utai-partial");
}

#[test]
fn only_what_a_core_can_have_made_is_ours() {
    // The beginning of the path has three characters, and what comes behind the name has 22.
    let long = |units: usize| on_a_drive(&(r"a\".repeat(units / 2 - 2) + "a"));
    let longest = MAX_PATH_UNITS - ".12345678.utai-partial".len();
    let longest = longest - (longest % 2);
    let short = on_a_drive("a.wav");
    for output in [&short, r"\\server\share\a.wav", &long(longest)] {
        assert!(is_ours(&run_to(output, TASK)), "{}", output.len());
    }
    for output in [
        r"a.wav",
        r"\a.wav",
        r"C:a.wav",
        r"\\.\pipe\a.wav",
        &format!(r"\\.\{short}"),
        &on_a_drive(""),
        &on_a_drive(r"a\.."),
        &on_a_drive("a.wav:stream"),
        &on_a_drive("NUL"),
        &on_a_drive("com1.wav"),
        &on_a_drive("a\0.wav"),
        &long(longest + 2),
        &long(40_000),
    ] {
        assert!(!is_ours(&run_to(output, TASK)), "{}", output.len());
    }
    let change = |change: fn(&mut ExportRun)| {
        let mut run = run();
        change(&mut run);
        is_ours(&run)
    };
    assert!(change(|_| {}));
    for changed in [
        // A file of the user in the place of the partial one.
        change(|run| run.temp_path = on_a_drive("song.wav")),
        change(|run| run.temp_path.make_ascii_uppercase()),
        change(|run| run.temp_path = partial_path(&run.output_path, "87654321")),
        change(|run| run.task_id = "12345678".into()),
        change(|run| run.task_id = r"..\..\..\..\..\..\..\..\..\..\..\..\".into()),
        change(|run| run.range_frames.start_frame = -1),
        change(|run| run.range_frames.end_frame = 0),
        change(|run| run.started_at = "a".repeat(41)),
    ] {
        assert!(!changed);
    }
}
