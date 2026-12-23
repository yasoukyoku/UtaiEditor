// SPDX-License-Identifier: GPL-3.0-or-later
//! The processes below a shell. Each start of a shell has a job of its own inside that of the guardian, so that what it
//! leaves running can be ended without anything else, and the log says which of these processes ended and how
//! (docs/dev/guardian.md, "The processes below a shell").
use crate::{crash::Say, runtime::Record};
use serde_json::{Value, json};
use std::sync::PoisonError;
use utai_log::Level;
use utai_supervise::{Job, Process, Result, exit_code_name, exit_code_text};

pub struct Tree {
    pub job: Job,
    /// The processes below the shell that a look has seen, each until a look has seen its end.
    seen: Vec<Seen>,
}
struct Seen {
    process: Process,
    /// Asked while it ran. Missing if Windows did not say it.
    image_name: Option<String>,
}

impl Tree {
    pub fn new() -> Result<Self> {
        Ok(Self {
            job: Job::new()?,
            seen: Vec::new(),
        })
    }

    /// Finds the processes that are new and logs those that have ended: each one before the shell has said `shell.ready`,
    /// because a start that fails may have failed for it, and after that only one whose code is not 0. `may_be_cloned`: a new
    /// process can be the clone that Windows makes of the shell for its dump, and that lives on while somebody holds it, so
    /// none is taken now.
    pub fn look(&mut self, shell: &Record, may_be_cloned: bool, say: Say<'_>) {
        if !may_be_cloned {
            let is_known = |pid| {
                let mut seen = self.seen.iter().map(|seen| seen.process.pid());
                pid == shell.process.pid() || seen.any(|known| known == pid)
            };
            // A list that cannot be read is missing in this look only. The pass over the error modes says so of the whole job.
            let new = self.job.open_others(is_known).unwrap_or_default();
            self.seen.extend(new.into_iter().map(|process| Seen {
                image_name: process.image_name().ok(),
                process,
            }));
        }
        let state = shell.state.lock().unwrap_or_else(PoisonError::into_inner);
        let is_shown = state.shown;
        drop(state);
        self.seen.retain(|Seen { process, image_name }| {
            let Ok(Some(code)) = process.exit_code() else {
                return true;
            };
            if code != 0 || !is_shown {
                say(
                    Level::Info,
                    "job.memberEnded",
                    "A process below the shell ended.",
                    json!({"role": shell.entry.role, "instance": shell.entry.instance, "imageName": image_name,
                        "pid": process.pid(), "processStartTime": process.process_start_time(),
                        "exitCode": exit_code_text(code), "exitCodeName": exit_code_name(code)}),
                    None,
                );
            }
            false
        });
    }

    /// Whether every process of the job has ended, and so let go of its files. An empty job alone does not say that
    /// ([`Job::is_empty`]), so each process that the last look saw has to have ended too.
    pub fn is_gone(&mut self) -> bool {
        self.seen
            .retain(|seen| seen.process.is_running().unwrap_or(true));
        self.seen.is_empty() && self.job.is_empty().unwrap_or(false)
    }

    /// Those that still run, for the log. One that could not be opened has only its pid.
    pub fn running(&self) -> Vec<Value> {
        let seen = self.seen.iter().map(|Seen { process, image_name }| {
            json!({"imageName": image_name, "pid": process.pid(), "processStartTime": process.process_start_time()})
        });
        let is_seen = |pid| self.seen.iter().any(|seen| seen.process.pid() == pid);
        let mut others = self.job.ids().unwrap_or_default();
        others.retain(|pid| !is_seen(*pid));
        seen.chain(others.into_iter().map(|pid| json!({"pid": pid})))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crash::tests::{Folder, idle_child};
    use std::{
        thread,
        time::{Duration, Instant},
    };

    fn until_gone(tree: &mut Tree) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !tree.is_gone() {
            assert!(Instant::now() < deadline, "{:?}", tree.running());
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(tree.running(), [json!(null); 0]);
    }

    #[test]
    fn the_processes_are_gone_when_the_job_has_none_and_all_that_were_seen_have_ended() {
        let folder = Folder::new();
        let mut tree = Tree::new().unwrap();
        // No look has seen it, as if it could not be opened.
        let unseen = idle_child(&tree.job, &folder, "unseen");
        assert!(!tree.is_gone());
        let pid = json!({"pid": unseen.process.pid()});
        assert!(tree.running().contains(&pid), "{:?}", tree.running());
        unseen.process.terminate(1).unwrap();
        until_gone(&mut tree);

        // The job no longer counts a process that has not ended yet. This one was never in it.
        let other = Job::new().unwrap();
        let going = idle_child(&other, &folder, "going");
        let seen = other.open_others(|_| false).unwrap().into_iter();
        tree.seen.extend(seen.map(|process| Seen {
            process,
            image_name: None,
        }));
        assert!(tree.job.is_empty().unwrap());
        assert!(!tree.is_gone());
        going.process.terminate(1).unwrap();
        until_gone(&mut tree);
    }
}
