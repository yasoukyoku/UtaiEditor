// SPDX-License-Identifier: GPL-3.0-or-later
//! What core hears about the other processes of the plan (docs/dev/guardian.md, "What core hears"): each start, end and
//! restart as it happens, and, when it becomes ready, the last word about every other instance. This part keeps that word;
//! the supervision loop sends what it gives.
use utai_ipc::{SendError, SendWait, Sender};
use utai_protocol::{
    methods::{
        PROC_ENDED, PROC_RESTARTING, PROC_STARTED, ProcEndedMethod, ProcRestartingMethod,
        ProcStartedMethod,
    },
    types::{ErrorObject, ProcEnded, ProcRestarting, ProcStarted, Role},
};

/// One notification about an instance.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Started(ProcStarted),
    Ended(Box<ProcEnded>),
    Restarting(ProcRestarting),
}

impl Message {
    pub fn method(&self) -> &'static str {
        match self {
            Self::Started(_) => PROC_STARTED,
            Self::Ended(_) => PROC_ENDED,
            Self::Restarting(_) => PROC_RESTARTING,
        }
    }

    /// The role and the instance that it is about.
    pub fn about(&self) -> (&Role, &str) {
        match self {
            Self::Started(started) => (&started.role, &started.instance),
            Self::Ended(ended) => (&ended.role, &ended.instance),
            Self::Restarting(restarting) => (&restarting.role, &restarting.instance),
        }
    }

    /// Sends it without waiting, as every message of the guardian.
    pub fn send(&self, sender: &Sender) -> Result<(), SendError> {
        let wait = SendWait::NoWait;
        match self {
            Self::Started(started) => sender.send_notification::<ProcStartedMethod>(started, wait),
            Self::Ended(ended) => sender.send_notification::<ProcEndedMethod>(ended, wait),
            Self::Restarting(restarting) => {
                sender.send_notification::<ProcRestartingMethod>(restarting, wait)
            }
        }
    }
}

/// What comes of an end or of a start that failed.
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    /// The instance is started again.
    Again(ProcRestarting),
    /// It stays off until UtaiEditor starts again. The error tells the user why, where the contract has one for it: its
    /// restarts are used up, none of its last starts became ready, or it did not end after the guardian tried to end it.
    Stay(Option<ErrorObject>),
}

/// The last word about every instance of the plan, by its place in it.
pub struct News {
    last: Vec<Option<Message>>,
    /// The last end of each instance, without an error.
    ended: Vec<Option<ProcEnded>>,
}

impl News {
    pub fn new(count: usize) -> Self {
        Self {
            last: vec![None; count],
            ended: vec![None; count],
        }
    }

    /// A process of the instance has started.
    pub fn started(&mut self, place: usize, started: ProcStarted) -> Vec<Message> {
        let message = Message::Started(started);
        self.last[place] = Some(message.clone());
        vec![message]
    }

    /// A process of the instance has ended (`ended`), or a start of it failed (`None`); `next` is what comes of it. The
    /// end carries the error of `next` and no other. A failed start creates no process, and `proc.ended` is about one: if
    /// the instance stays off after it, the last end of the instance is said again with the error, and without such an end
    /// nothing is said.
    pub fn ended(&mut self, place: usize, ended: Option<ProcEnded>, next: Next) -> Vec<Message> {
        let fresh = ended.is_some();
        if let Some(mut ended) = ended {
            ended.error = None;
            self.ended[place] = Some(ended);
        }
        let mut messages = Vec::new();
        let last = self.ended[place].as_ref();
        match next {
            Next::Again(restarting) => {
                if let Some(ended) = last.filter(|_| fresh) {
                    messages.push(Message::Ended(Box::new(ended.clone())));
                }
                messages.push(Message::Restarting(restarting));
            }
            Next::Stay(error) => {
                if let Some(ended) = last {
                    let mut ended = ended.clone();
                    ended.error = error;
                    messages.push(Message::Ended(Box::new(ended)));
                }
            }
        }
        self.last[place] = messages.last().cloned();
        messages
    }

    /// What a core that has just become ready hears: the last word about every other instance, in the order of the plan.
    /// An instance whose first start has not come yet has none.
    pub fn state(&self, except: usize) -> Vec<Message> {
        self.last
            .iter()
            .enumerate()
            .filter(|(place, _)| *place != except)
            .filter_map(|(_, message)| message.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const AUDIO: usize = 0;
    const CORE: usize = 1;
    const SHELL: usize = 2;

    fn started(pid: u32) -> ProcStarted {
        ProcStarted {
            role: Role("audio".into()),
            instance: "audio".into(),
            pid,
            process_start_time: "1".into(),
        }
    }

    fn ended(pid: u32) -> ProcEnded {
        serde_json::from_value(json!({"role": "audio", "instance": "audio", "pid": pid,
            "exitCode": "0x00000001", "exitCodeName": "unknown", "endClass": "errorExit", "lastLogLines": ["out last"]}))
        .unwrap()
    }

    fn restarting(attempt: u32) -> ProcRestarting {
        ProcRestarting {
            role: Role("audio".into()),
            instance: "audio".into(),
            attempt,
            budget_remaining: 3 - attempt,
            backoff_ms: [0, 1000, 5000][attempt as usize - 1],
        }
    }

    fn error(code: &str) -> ErrorObject {
        ErrorObject {
            code: code.into(),
            params: [("component".to_owned(), json!("audio"))]
                .into_iter()
                .collect(),
            english_detail: "It stays off.".into(),
        }
    }

    fn with_error(mut ended: ProcEnded, error: &ErrorObject) -> Message {
        ended.error = Some(error.clone());
        Message::Ended(Box::new(ended))
    }

    #[test]
    fn a_start_and_an_end_that_starts_again_are_said_as_they_come_and_the_last_one_stays() {
        let mut news = News::new(3);
        assert_eq!(news.state(CORE), []);
        assert_eq!(
            news.started(AUDIO, started(10)),
            [Message::Started(started(10))]
        );
        assert_eq!(news.state(CORE), [Message::Started(started(10))]);
        let said = news.ended(AUDIO, Some(ended(10)), Next::Again(restarting(1)));
        let expected = [
            Message::Ended(Box::new(ended(10))),
            Message::Restarting(restarting(1)),
        ];
        assert_eq!(said, expected);
        assert_eq!(news.state(CORE), [Message::Restarting(restarting(1))]);
        // Nobody hears about himself.
        assert_eq!(news.state(AUDIO), []);
    }

    #[test]
    fn audio_that_used_up_its_restarts_while_core_was_down_is_that_end_with_its_error_when_core_is_ready()
     {
        let mut news = News::new(3);
        news.started(
            SHELL,
            ProcStarted {
                role: Role("shell".into()),
                instance: "shell".into(),
                ..started(30)
            },
        );
        news.started(AUDIO, started(10));
        news.ended(AUDIO, Some(ended(10)), Next::Again(restarting(1)));
        // Then every start fails.
        for attempt in [2, 3] {
            let said = news.ended(AUDIO, None, Next::Again(restarting(attempt)));
            assert_eq!(said, [Message::Restarting(restarting(attempt))]);
        }
        let spent = error("PROC_RESTART_BUDGET_SPENT");
        let said = news.ended(AUDIO, None, Next::Stay(Some(spent.clone())));
        assert_eq!(said, [with_error(ended(10), &spent)]);
        let state = news.state(CORE);
        assert_eq!(state[0], with_error(ended(10), &spent));
        assert_eq!(state[1].about().1, "shell");
        assert_eq!(state.len(), 2);
    }

    #[test]
    fn an_end_carries_the_error_of_what_comes_of_it_and_no_other() {
        let mut news = News::new(2);
        let not_ending = error("PROC_NOT_ENDING");
        // A process that was given up.
        let mut given_up = ended(10);
        given_up.error = Some(not_ending.clone());
        let said = news.ended(
            AUDIO,
            Some(given_up.clone()),
            Next::Stay(Some(not_ending.clone())),
        );
        assert_eq!(said, [with_error(ended(10), &not_ending)]);
        // A waiter that failed: the log has the error of the call, which says nothing to the user about the instance.
        let mut failed = ended(11);
        failed.error = Some(error("PROC_CALL_FAILED"));
        let said = news.ended(AUDIO, Some(failed), Next::Stay(None));
        assert_eq!(said, [Message::Ended(Box::new(ended(11)))]);
        assert_eq!(news.state(CORE), said);
        // Before a restart the end has none either.
        let said = news.ended(AUDIO, Some(given_up), Next::Again(restarting(1)));
        assert_eq!(said[0], Message::Ended(Box::new(ended(10))));
    }

    #[test]
    fn a_first_start_that_failed_and_is_not_started_again_says_nothing() {
        let mut news = News::new(2);
        assert_eq!(news.ended(AUDIO, None, Next::Stay(None)), []);
        assert_eq!(news.state(CORE), []);
        // Under onFailure the restarts of a program that never starts are said, and then nothing can name a process.
        news.ended(AUDIO, None, Next::Again(restarting(1)));
        let spent = Next::Stay(Some(error("PROC_RESTART_BUDGET_SPENT")));
        assert_eq!(news.ended(AUDIO, None, spent), []);
        assert_eq!(news.state(CORE), []);
    }
}
