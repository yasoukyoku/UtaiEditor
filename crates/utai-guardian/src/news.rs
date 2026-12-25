// SPDX-License-Identifier: GPL-3.0-or-later
//! What core hears about the other processes of the plan (docs/dev/guardian.md, "What core hears"): each start, end and
//! restart as it happens, and, when it becomes ready, the last word about every other instance. A shell hears of all that
//! only why core stays off. This part keeps the last word; the supervision loop sends what it gives.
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

    /// Whether a child in this role hears it. A shell sees by itself that core has gone, and looks for the next one; only
    /// that none comes any more, and why, it cannot know.
    pub fn is_for(&self, role: &str) -> bool {
        match self {
            Self::Ended(ended) if role == Role::SHELL => {
                ended.role.0 == Role::CORE && ended.error.is_some()
            }
            _ => role == Role::CORE,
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
    /// It stays off until UtaiEditor starts again, until the user asks for one more start of a shell or of audio, or, if
    /// nobody saw its end, until its process has gone. The error tells the user why; after a clean exit there is none.
    Stay(Option<ErrorObject>),
}

/// The last word about every instance of the plan, by its place in it.
pub struct News {
    last: Vec<Option<Message>>,
    /// The last end of each instance, without an error. Before the first one it names no process.
    ended: Vec<ProcEnded>,
}

impl News {
    /// `instances`: the role and the name of each one, in the order of the plan.
    pub fn new(instances: impl IntoIterator<Item = (Role, String)>) -> Self {
        let no_process = |(role, instance)| ProcEnded {
            role,
            instance,
            pid: None,
            exit_code: None,
            exit_code_name: None,
            end_class: None,
            dump_path: None,
            no_dump_reason: None,
            stdio_log_path: None,
            last_log_lines: Vec::new(),
            task_id: None,
            error: None,
        };
        let ended: Vec<_> = instances.into_iter().map(no_process).collect();
        Self {
            last: vec![None; ended.len()],
            ended,
        }
    }

    /// A process of the instance has started. Core hears nothing of one that is not in the plan: here and in
    /// [`Self::ended`] there is no message about it.
    pub fn started(&mut self, place: usize, started: ProcStarted) -> Vec<Message> {
        let Some(last) = self.last.get_mut(place) else {
            return Vec::new();
        };
        let message = Message::Started(started);
        *last = Some(message.clone());
        vec![message]
    }

    /// A process of the instance has ended (`ended`), or a start of it failed or a process has gone whose end was said before
    /// (`None`); `next` is what comes of it. The end carries the error of `next` and no other. Without an end of its own, if
    /// the instance stays off, the last end of the instance is said again with the error, or, if none of its starts succeeded,
    /// an end that names no process.
    pub fn ended(&mut self, place: usize, ended: Option<ProcEnded>, next: Next) -> Vec<Message> {
        if place >= self.last.len() {
            return Vec::new();
        }
        let fresh = ended.is_some();
        if let Some(mut ended) = ended {
            ended.error = None;
            self.ended[place] = ended;
        }
        let mut last = self.ended[place].clone();
        let mut messages = Vec::new();
        match next {
            Next::Again(restarting) => {
                if fresh {
                    messages.push(Message::Ended(Box::new(last)));
                }
                messages.push(Message::Restarting(restarting));
            }
            Next::Stay(error) => {
                last.error = error;
                messages.push(Message::Ended(Box::new(last)));
            }
        }
        self.last[place] = messages.last().cloned();
        messages
    }

    /// The last word about every other instance, in the order of the plan, for a child that can hear from now on. An
    /// instance whose first start has not come yet has none.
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

    /// Audio, core and a shell, none of which has started yet.
    fn news() -> News {
        News::new(["audio", "core", "shell"].map(|name| (Role(name.into()), name.into())))
    }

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
        let mut news = news();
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
        let mut news = news();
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
        let mut news = news();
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
        let stays_off = error("PROC_STAYS_OFF");
        let next = Next::Stay(Some(stays_off.clone()));
        let said = news.ended(AUDIO, Some(failed), next);
        assert_eq!(said, [with_error(ended(11), &stays_off)]);
        assert_eq!(news.state(CORE), said);
        // A clean exit has none.
        let said = news.ended(AUDIO, Some(given_up.clone()), Next::Stay(None));
        assert_eq!(said, [Message::Ended(Box::new(ended(10)))]);
        // Before a restart the end has none either.
        let said = news.ended(AUDIO, Some(given_up), Next::Again(restarting(1)));
        assert_eq!(said[0], Message::Ended(Box::new(ended(10))));
    }

    #[test]
    fn a_shell_hears_only_why_core_stays_off() {
        let error = error("PROC_STAYS_OFF");
        let about = |role: &str, error: Option<&ErrorObject>| {
            Message::Ended(Box::new(ProcEnded {
                role: Role(role.into()),
                error: error.cloned(),
                ..ended(10)
            }))
        };
        for (message, for_shell) in [
            (about("core", Some(&error)), true),
            // It ended cleanly or is started again.
            (about("core", None), false),
            // Core says to the windows what becomes of audio.
            (about("audio", Some(&error)), false),
            (Message::Started(started(10)), false),
            (Message::Restarting(restarting(1)), false),
        ] {
            assert_eq!(message.is_for("shell"), for_shell, "{message:?}");
            assert!(message.is_for("core"));
            for role in ["audio", "report", "test"] {
                assert!(!message.is_for(role), "{role}");
            }
        }
    }

    #[test]
    fn core_hears_nothing_of_an_instance_that_is_not_in_the_plan() {
        let mut news = news();
        let report = SHELL + 1;
        assert_eq!(news.started(report, started(10)), []);
        let said = news.ended(report, Some(ended(10)), Next::Again(restarting(1)));
        assert_eq!(said, []);
        assert_eq!(news.state(CORE), []);
    }

    #[test]
    fn an_instance_of_which_no_process_ever_ran_stays_off_with_an_end_that_names_none() {
        let of = |error: &ErrorObject| {
            let ended =
                json!({"role": "audio", "instance": "audio", "lastLogLines": [], "error": error});
            Message::Ended(serde_json::from_value(ended).unwrap())
        };
        // Its only start failed.
        let mut never = news();
        let failed = error("PROC_START_FAILED");
        let said = never.ended(AUDIO, None, Next::Stay(Some(failed.clone())));
        assert_eq!(said, [of(&failed)]);
        assert_eq!(never.state(CORE), said);
        // Under onFailure the restarts of a program that never starts are said first.
        let mut again = news();
        let said = again.ended(AUDIO, None, Next::Again(restarting(1)));
        assert_eq!(said, [Message::Restarting(restarting(1))]);
        let spent = error("PROC_RESTART_BUDGET_SPENT");
        let said = again.ended(AUDIO, None, Next::Stay(Some(spent.clone())));
        assert_eq!(said, [of(&spent)]);
        assert_eq!(again.state(CORE), said);
    }
}
