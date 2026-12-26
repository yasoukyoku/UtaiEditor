// SPDX-License-Identifier: GPL-3.0-or-later
//! The log thread: it lists and reads the log files for `log.sources` and `log.read`, so that no file is read on the
//! dispatcher, where a slow disk or a virus scanner would hold up Play and Stop. Its answers go back to the dispatcher,
//! which alone sends (docs/dev/core.md, "Logs").
use crate::{links, runtime::Input};
use std::{path::PathBuf, sync::mpsc, thread};
use utai_ipc::Id;
use utai_log::files::{self, ReadError};
use utai_protocol::types::{ErrorObject, LogRead, LogReadResult, LogSources};

pub(crate) enum Work {
    Sources,
    Read(LogRead),
}

pub(crate) enum Answer {
    Sources(Result<LogSources, ReadError>),
    Read(Result<LogReadResult, ReadError>),
}

pub(crate) struct Job {
    pub session: u64,
    pub id: Id,
    pub work: Work,
}

/// Starts the thread for the log folder of this run. A session has at most one request open, so the queue holds one for
/// each session that core admits.
pub(crate) fn start(
    folder: PathBuf,
    run8: String,
    answers: mpsc::SyncSender<Input>,
) -> Result<mpsc::SyncSender<Job>, ErrorObject> {
    let (jobs, receive) = mpsc::sync_channel::<Job>(links::SESSION_LIMIT);
    thread::Builder::new()
        .name("core logs".into())
        .spawn(move || {
            for Job { session, id, work } in receive {
                let answer = match work {
                    Work::Sources => Answer::Sources(files::sources(&folder, &run8)),
                    Work::Read(request) => Answer::Read(files::read(&folder, &request)),
                };
                if answers
                    .send(Input::Log(session, id, Box::new(answer)))
                    .is_err()
                {
                    break;
                }
            }
        })
        .map_err(links::thread_error)?;
    Ok(jobs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_session_can_ask_while_the_thread_is_held_up() {
        // Nobody takes the first answer, so the thread goes no further.
        let (answers, _nobody) = mpsc::sync_channel(0);
        let jobs = start(PathBuf::new(), String::new(), answers).unwrap();
        for session in 0..links::SESSION_LIMIT as u64 {
            let job = Job {
                session,
                id: Id::Number(1),
                work: Work::Sources,
            };
            assert!(jobs.try_send(job).is_ok(), "session {session}");
        }
    }
}
