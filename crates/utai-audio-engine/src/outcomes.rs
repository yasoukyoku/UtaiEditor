// SPDX-License-Identifier: GPL-3.0-or-later
//! How the last exports ended. A core that was not there for an end learns it from `engine.describe`.
use serde::Serialize;
use std::collections::VecDeque;
use utai_protocol::{
    constants::MAX_MESSAGE_BYTES,
    types::{EngineDescription, ExportState},
};

/// Audio keeps so many ends as long as it lives.
pub(crate) const OUTCOME_LIMIT: usize = 16;
/// The room for all that a message has around the answer to `engine.describe`.
const ENVELOPE_BYTES: usize = 1024;

#[derive(Default)]
pub(crate) struct Outcomes(VecDeque<ExportState>);
impl Outcomes {
    pub fn add(&mut self, ended: ExportState) {
        self.0.push_back(ended);
        if self.0.len() > OUTCOME_LIMIT {
            self.0.pop_front();
        }
    }
    /// Adds the last ends to an answer to `engine.describe`, behind the exports that run, the oldest first. A path can be
    /// so long that not all of them fit into one message, and without an answer no core could take over. Then the oldest
    /// are left out.
    pub fn add_to(&self, answer: &mut EngineDescription) {
        let mut room = (MAX_MESSAGE_BYTES as usize).saturating_sub(ENVELOPE_BYTES + bytes(answer));
        let fits = |ended: &&ExportState| {
            let left = room.checked_sub(bytes(ended).saturating_add(1));
            left.map(|left| room = left).is_some()
        };
        let last: Vec<_> = self.0.iter().rev().take_while(fits).cloned().collect();
        answer.exports.extend(last.into_iter().rev());
    }
}
fn bytes(value: &impl Serialize) -> usize {
    serde_json::to_vec(value).map_or(usize::MAX, |json| json.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn export(task: usize, path: usize, finished: Option<Value>) -> ExportState {
        let path = "a".repeat(path);
        let run = json!({"taskId":task.to_string(),"revision":1,"outputPath":path,"tempPath":path,"format":"wav",
            "bitDepth":16,"sampleFormat":"int","rangeFrames":{"startFrame":0,"endFrame":1},"includeMetronome":false,
            "startedAt":"2026-01-01T00:00:00.000+00:00"});
        let mut state = json!({"run":run,"renderedFrames":1});
        if let Some(finished) = finished {
            state["finished"] = finished;
        }
        serde_json::from_value(state).unwrap()
    }
    fn ended(task: usize, path: usize) -> ExportState {
        let finished = json!({"taskId":task.to_string(),"outcome":"completed"});
        export(task, path, Some(finished))
    }
    /// The tasks in the answer when these exports run.
    fn told(outcomes: &Outcomes, running: Vec<ExportState>) -> Vec<String> {
        let transport = json!({"seq":0,"state":"stopped","frame":0,"epoch":1,"stops":0});
        let counters = json!({"underruns":0,"starvation":0,"clockDiscontinuities":0,"rebuildsByReason":{},
            "poolBytes":0,"readAheadFillFrames":0,"callbackUs":{"p50":0.0,"p99":0.0,"max":0.0}});
        let answer = json!({"epoch":1,"loadedRevision":1,"transport":transport,"exports":running,"counters":counters});
        let mut answer: EngineDescription = serde_json::from_value(answer).unwrap();
        outcomes.add_to(&mut answer);
        assert!(bytes(&answer) + ENVELOPE_BYTES <= MAX_MESSAGE_BYTES as usize);
        let exports = answer.exports.into_iter();
        exports.map(|export| export.run.task_id).collect()
    }

    #[test]
    fn the_last_sixteen_ends_are_kept_and_only_as_many_as_a_message_holds() {
        let mut outcomes = Outcomes::default();
        for task in 0..20 {
            outcomes.add(ended(task, 100));
        }
        let last: Vec<_> = (4..20).map(|task| task.to_string()).collect();
        assert_eq!(told(&outcomes, vec![]), last);
        // Two of these are more than there is room for.
        outcomes.add(ended(20, 270_000));
        outcomes.add(ended(21, 100));
        outcomes.add(ended(22, 270_000));
        assert_eq!(told(&outcomes, vec![]), ["21", "22"]);
        // The longest paths of Windows take not more than these. Four exports run and leave room for one end.
        outcomes.add(ended(23, 100_000));
        outcomes.add(ended(24, 100_000));
        let running = (30..34).map(|task| export(task, 100_000, None)).collect();
        assert_eq!(told(&outcomes, running), ["30", "31", "32", "33", "24"]);
    }
}
