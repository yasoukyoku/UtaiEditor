// SPDX-License-Identifier: GPL-3.0-or-later
//! What core does while a request for its logs is open. The test is the log thread, so a request stays open until the test
//! answers it.
use super::{alone::Alone, *};
use crate::logs::{Answer, Job, Work};

fn begin() -> (Alone, mpsc::Receiver<Job>) {
    let mut core = Alone::new(&[]);
    let (send, jobs) = mpsc::sync_channel(links::SESSION_LIMIT);
    core.core.logs = send;
    (core, jobs)
}
fn read() -> LogRead {
    LogRead {
        source: "core.00000000.0.jsonl".into(),
        from_offset: None,
        before_offset: None,
        max_bytes: 65536,
    }
}
fn lines() -> Value {
    json!({"startOffset":0,"lines":["a line"],"nextOffset":7,"eof":true,"unfinishedBytes":0})
}
/// The only message to the window since the last call is the answer to this request: a result, or an error with this code
/// and these parameters.
fn answer(core: &mut Alone, to: &Id) -> Result<Value, (String, Value)> {
    let mut heard: Vec<_> = core.window_hears().map(|(_, message)| message).collect();
    assert_eq!(heard.len(), 1, "{heard:?}");
    match heard.remove(0) {
        Envelope::Response { id, result } if id == *to => Ok(result),
        Envelope::Error {
            id: Some(id),
            error,
        } if id == *to => Err((error.data.code, json!(error.data.params))),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_second_request_of_a_session_is_refused_at_once_while_the_first_is_open() {
    let (mut core, jobs) = begin();
    let first = core.asks_for::<LogReadMethod>(&read());
    let again = core.asks_for::<LogSourcesMethod>(&Empty {});
    let refusal = json!({"component":"core","timeout_ms":0});
    let refused = Err((IPC_TIMEOUT.into(), refusal));
    assert_eq!(answer(&mut core, &again), refused);
    // Another session may have one open at the same time.
    core.core.log_request(2, Id::Number(0), Work::Sources);

    let job = jobs.try_recv().unwrap();
    assert_eq!(job.id, first);
    assert!(matches!(job.work, Work::Read(asked) if asked == read()));
    assert_eq!(jobs.try_recv().unwrap().session, 2);
    assert!(jobs.try_recv().is_err());
    let said = Answer::Read(Ok(decode(lines())));
    core.core.log_answer(job.session, job.id, said);
    assert_eq!(answer(&mut core, &first), Ok(lines()));
    // The session may ask again.
    core.asks_for::<LogSourcesMethod>(&Empty {});
    assert!(matches!(jobs.try_recv().unwrap().work, Work::Sources));
}

#[test]
fn an_open_read_holds_up_nothing_and_outlives_its_session() {
    let (mut core, jobs) = begin();
    core.asks_for::<LogReadMethod>(&read());
    let list = core.asks_for::<TaskListMethod>(&Empty {});
    let nothing = Ok(json!({"tasks":[]}));
    assert_eq!(answer(&mut core, &list), nothing);

    core.window_ends();
    let job = jobs.try_recv().unwrap();
    let said = Answer::Read(Ok(decode(lines())));
    core.core.log_answer(job.session, job.id, said);
    core.opens_a_window();
    let list = core.asks_for::<TaskListMethod>(&Empty {});
    assert_eq!(answer(&mut core, &list), nothing);
    core.asks_for::<LogReadMethod>(&read());
    assert!(jobs.try_recv().is_ok());
}
