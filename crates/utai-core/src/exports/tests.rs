// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

const LATE: Duration = Duration::from_millis(AUDIO_REQUEST_TIMEOUT_MS);
const STATES: [State; 7] = [
    State::Asked,
    State::Running,
    State::Cancelling(By::Page),
    State::Cancelling(By::Core),
    State::Cancelled(By::Page),
    State::Cancelled(By::Core),
    State::Deciding,
];

fn run() -> ExportRun {
    let run = json!({"taskId":"t","revision":1,"outputPath":"a.wav","tempPath":"a.tmp","format":"wav","bitDepth":16,
        "sampleFormat":"int","rangeFrames":{"startFrame":0,"endFrame":9},"includeMetronome":false,"startedAt":""});
    serde_json::from_value(run).unwrap()
}
fn refused() -> ErrorObject {
    app_error(ErrorCode::ExportRangeEmpty, json!({}), "refused")
}
fn finished(outcome: Outcome) -> Event {
    Event::Finished(ExportFinished {
        task_id: "t".into(),
        outcome,
        error: None,
    })
}
/// The next state and what core does, in short words.
fn follows(state: State, event: Event) -> (Option<State>, String) {
    let answer = |answer: Result<String, ErrorObject>| answer.unwrap_or_else(|error| error.code);
    let (next, acts) = step(state, event, &run());
    let words = acts.into_iter().map(|act| match act {
        Act::Answer(given) => format!("start:{}", answer(given.map(|()| "id".into()))),
        Act::Begin => "task".into(),
        Act::Cancel => "cancel".into(),
        Act::AnswerCancel(given) => format!("stop:{}", answer(given.map(|yes| yes.to_string()))),
        Act::End((state, error)) => {
            let code = error.map(|error| error.code).unwrap_or_default();
            format!("{state:?} {code}").trim_end().into()
        }
    });
    (next, words.collect::<Vec<_>>().join(", "))
}

#[test]
fn each_answer_and_each_silence_of_audio_has_its_consequence() {
    use By::*;
    use State::*;
    let yes = || Event::Answered(Ok(true));
    let no = || Event::Answered(Ok(false));
    for (state, event, next, acts) in [
        (Asked, Event::Taken(Ok(())), Some(Running), "start:id, task"),
        (
            Asked,
            Event::Taken(Err(refused())),
            None,
            "start:EXPORT_RANGE_EMPTY",
        ),
        (
            Asked,
            Event::Waited(LATE),
            Some(Cancelling(Core)),
            "start:IPC_TIMEOUT, task, cancel",
        ),
        (
            Asked,
            Event::LinkLost,
            Some(Running),
            "start:IPC_PEER_GONE, task",
        ),
        (
            Asked,
            finished(Outcome::Completed),
            None,
            "start:id, task, Completed",
        ),
        (Running, Event::Cancel, Some(Cancelling(Page)), "cancel"),
        (Running, Event::LinkLost, Some(Running), ""),
        (Running, Event::Waited(100 * LATE), Some(Running), ""),
        (Running, Event::Forgotten, None, "Lost EXPORT_LOST"),
        (Cancelling(Page), Event::Cancel, Some(Cancelling(Page)), ""),
        (Cancelling(Page), yes(), Some(Cancelled(Page)), "stop:true"),
        (Cancelling(Page), no(), Some(Running), "stop:false"),
        (
            Cancelling(Page),
            Event::Answered(Err(refused())),
            Some(Running),
            "stop:EXPORT_RANGE_EMPTY",
        ),
        (
            Cancelling(Page),
            Event::LinkLost,
            Some(Running),
            "stop:IPC_PEER_GONE",
        ),
        (
            Cancelling(Page),
            Event::Waited(LATE),
            None,
            "stop:IPC_TIMEOUT, Lost EXPORT_LOST",
        ),
        (
            Cancelling(Page),
            finished(Outcome::Completed),
            None,
            "stop:false, Completed",
        ),
        (
            Cancelling(Page),
            finished(Outcome::Cancelled),
            None,
            "stop:true, Cancelled",
        ),
        (
            Cancelling(Core),
            Event::Taken(Ok(())),
            Some(Cancelling(Core)),
            "",
        ),
        (
            Cancelling(Core),
            Event::Taken(Err(refused())),
            None,
            "stop:false, Failed EXPORT_RANGE_EMPTY",
        ),
        (Cancelling(Core), yes(), Some(Cancelled(Core)), "stop:true"),
        (Cancelling(Core), no(), Some(Deciding), "stop:false"),
        (
            Cancelling(Core),
            Event::Waited(LATE),
            None,
            "stop:IPC_TIMEOUT, Lost EXPORT_LOST",
        ),
        (
            Cancelled(Page),
            Event::Cancel,
            Some(Cancelled(Page)),
            "stop:true",
        ),
        (Cancelled(Page), Event::LinkLost, Some(Cancelled(Page)), ""),
        (Cancelled(Page), Event::Waited(LATE), None, "Cancelled"),
        (Cancelled(Page), Event::Forgotten, None, "Cancelled"),
        (
            Cancelled(Page),
            finished(Outcome::Cancelled),
            None,
            "Cancelled",
        ),
        // The user did not cancel this one.
        (
            Cancelled(Core),
            Event::Waited(LATE),
            None,
            "Failed IPC_TIMEOUT",
        ),
        (
            Cancelled(Core),
            finished(Outcome::Cancelled),
            None,
            "Failed IPC_TIMEOUT",
        ),
        (Deciding, Event::Cancel, Some(Deciding), "stop:false"),
        (Deciding, Event::LinkLost, Some(Running), ""),
        (Deciding, Event::Waited(LATE), None, "Lost EXPORT_LOST"),
        (Deciding, finished(Outcome::Completed), None, "Completed"),
        (
            Deciding,
            Event::Taken(Err(refused())),
            None,
            "Failed EXPORT_RANGE_EMPTY",
        ),
    ] {
        assert_eq!(follows(state, event), (next, acts.to_owned()), "{state:?}");
    }
    for state in STATES {
        let still = Event::Waited(LATE - Duration::from_millis(1));
        assert_eq!(follows(state, still), (Some(state), String::new()));
        // What audio says of an end is the end, except that it cannot say who cancelled.
        let (next, acts) = follows(state, finished(Outcome::Failed));
        assert_eq!(next, None);
        assert!(acts.ends_with("Failed EXPORT_FAILED"), "{state:?}: {acts}");
    }
}

/// Every order of events up to this length, whether audio can send them so or not.
const LENGTH: usize = 6;
/// What the pages and the table have heard of one export.
#[derive(Clone, Default)]
struct Heard {
    started: usize,
    /// Whether the page that wanted the export has its id.
    has_id: bool,
    is_task: bool,
    ended: Option<TaskState>,
    cancels: usize,
    accepted: bool,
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
            _ => Event::Forgotten,
        }
    }
    fn go(state: State, heard: &Heard, length: usize, run: &ExportRun, ends: &mut usize) {
        for number in 0..10 {
            // A page can only cancel what is a task.
            if number == 2 && !heard.is_task {
                continue;
            }
            let mut heard = heard.clone();
            heard.cancels += usize::from(number == 2);
            let (next, acts) = step(state, event(number), run);
            for act in acts {
                assert_eq!(heard.ended, None, "nothing follows an end");
                match act {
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
                    Act::End((end, error)) => {
                        assert!(heard.is_task);
                        let says_why = end == TaskState::Failed || end == TaskState::Lost;
                        assert_eq!(error.is_some(), says_why);
                        // An accepted cancel is no loss, whatever else happens.
                        assert!(!heard.accepted || end != TaskState::Lost);
                        heard.ended = Some(end);
                    }
                }
            }
            // The page that asked for the export has one answer as soon as the state is another one.
            assert_eq!(heard.started, usize::from(next != Some(State::Asked)));
            // Who has no id has an error, and then there is no export, or it is a task that others see.
            assert!(!heard.has_id || heard.is_task);
            let Some(next) = next else {
                assert_eq!(heard.cancels, 0, "a page waits for a cancel for ever");
                assert_eq!(heard.ended.is_some(), heard.is_task);
                *ends += 1;
                continue;
            };
            assert!(next == State::Asked || heard.is_task);
            let waits = matches!(next, State::Cancelling(_));
            assert!(waits || heard.cancels == 0);
            if length > 1 {
                go(next, &heard, length - 1, run, ends);
            }
        }
    }
    let mut ends = 0;
    go(State::Asked, &Heard::default(), LENGTH, &run(), &mut ends);
    assert!(ends > 1000);
}
