// SPDX-License-Identifier: GPL-3.0-or-later
//! Pure task table. Identity, timestamps and monotonic milliseconds come from the caller.
use std::collections::{BTreeMap, VecDeque};
use utai_protocol::{constants::TASK_UPDATE_HZ, types::*};

/// Candidate retention limit for terminal tasks.
pub const TERMINAL_TASK_LIMIT: usize = 256;
pub const TASK_UPDATE_INTERVAL_MS: u64 = 1000 / TASK_UPDATE_HZ;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableError {
    DuplicateId,
    UnknownTask,
    AlreadyTerminal,
    ExpectedTerminalState,
}

struct Entry {
    task: Task,
    last_update_ms: u64,
    dirty: bool,
}

#[derive(Default)]
pub struct TaskTable {
    entries: BTreeMap<String, Entry>,
    terminal_order: VecDeque<String>,
}

impl TaskTable {
    /// Creation is an immediate update, and starts the non-terminal throttle interval.
    pub fn create(
        &mut self,
        task_id: String,
        kind: TaskKind,
        started_at: String,
        total: Option<u64>,
        unit: ProgressUnit,
        now_ms: u64,
    ) -> Result<TaskUpdated, TableError> {
        let task = Task {
            task_id,
            kind,
            state: TaskState::Running,
            progress: Progress {
                done: 0,
                total,
                unit,
            },
            started_at,
            ended_at: None,
            error: None,
            diagnostic: None,
        };
        self.adopt(task, now_ms)
    }

    /// Takes a task as it is, also one that has ended: another table created it. An update of it is due as after a
    /// creation.
    pub fn adopt(&mut self, task: Task, now_ms: u64) -> Result<TaskUpdated, TableError> {
        if self.entries.contains_key(&task.task_id) {
            return Err(TableError::DuplicateId);
        }
        self.entries.insert(
            task.task_id.clone(),
            Entry {
                task: task.clone(),
                last_update_ms: now_ms,
                dirty: false,
            },
        );
        if task.state != TaskState::Running {
            self.retain_ended(&task.task_id);
        }
        Ok(TaskUpdated { task })
    }

    pub fn get(&self, task_id: &str) -> Option<&Task> {
        self.entries.get(task_id).map(|e| &e.task)
    }

    /// Changes progress in memory immediately. None means the update is retained for a later timer tick.
    pub fn progress(
        &mut self,
        task_id: &str,
        done: u64,
        total: Option<u64>,
        now_ms: u64,
    ) -> Result<Option<TaskUpdated>, TableError> {
        let entry = self
            .entries
            .get_mut(task_id)
            .ok_or(TableError::UnknownTask)?;
        if entry.task.state != TaskState::Running {
            return Err(TableError::AlreadyTerminal);
        }
        entry.task.progress.done = done;
        entry.task.progress.total = total;
        entry.dirty = true;
        Ok(take_due(entry, now_ms))
    }

    /// Runs even if no new progress arrives, so the last withheld state cannot be lost.
    pub fn due_updates(&mut self, now_ms: u64) -> Vec<TaskUpdated> {
        self.entries
            .values_mut()
            .filter_map(|e| take_due(e, now_ms))
            .collect()
    }

    /// Terminal updates bypass the throttle and replace any withheld progress.
    pub fn finish(
        &mut self,
        task_id: &str,
        state: TaskState,
        ended_at: String,
        error: Option<ErrorObject>,
    ) -> Result<TaskUpdated, TableError> {
        let entry = self
            .entries
            .get_mut(task_id)
            .ok_or(TableError::UnknownTask)?;
        if entry.task.state != TaskState::Running {
            return Err(TableError::AlreadyTerminal);
        }
        if state == TaskState::Running {
            return Err(TableError::ExpectedTerminalState);
        }
        entry.task.state = state;
        entry.task.ended_at = Some(ended_at);
        entry.task.error = error;
        entry.dirty = false;
        let update = TaskUpdated {
            task: entry.task.clone(),
        };
        self.retain_ended(task_id);
        Ok(update)
    }
    /// The last task that has ended. The oldest ones go when there are too many.
    fn retain_ended(&mut self, task_id: &str) {
        self.terminal_order.push_back(task_id.into());
        while self.terminal_order.len() > TERMINAL_TASK_LIMIT {
            if let Some(id) = self.terminal_order.pop_front() {
                self.entries.remove(&id);
            }
        }
    }

    /// Running tasks in id order, then retained terminal tasks in completion order.
    pub fn list(&self) -> TaskListResult {
        let running = self
            .entries
            .values()
            .filter(|e| e.task.state == TaskState::Running)
            .map(|e| e.task.clone());
        let ended = self
            .terminal_order
            .iter()
            .filter_map(|id| self.get(id))
            .cloned();
        TaskListResult {
            tasks: running.chain(ended).collect(),
        }
    }
}

fn take_due(entry: &mut Entry, now_ms: u64) -> Option<TaskUpdated> {
    if entry.dirty && now_ms.saturating_sub(entry.last_update_ms) >= TASK_UPDATE_INTERVAL_MS {
        entry.dirty = false;
        entry.last_update_ms = now_ms;
        Some(TaskUpdated {
            task: entry.task.clone(),
        })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create(table: &mut TaskTable, id: &str, now: u64) -> TaskUpdated {
        table
            .create(
                id.into(),
                TaskKind::Export,
                "start".into(),
                Some(1000),
                ProgressUnit::Frames,
                now,
            )
            .unwrap()
    }

    #[test]
    fn terminal_retention_is_bounded() {
        assert_eq!(super::TERMINAL_TASK_LIMIT, 256);
    }

    #[test]
    fn life_cycle_and_contract_serialization() {
        let mut table = TaskTable::default();
        let created = create(&mut table, "a", 0);
        assert_eq!(created.task.state, TaskState::Running);
        assert_eq!(created.task.progress.done, 0);
        assert_eq!(created.task.progress.total, Some(1000));
        assert_eq!(created.task.progress.unit, ProgressUnit::Frames);
        assert!(created.task.ended_at.is_none());
        assert_eq!(
            table.create(
                "a".into(),
                TaskKind::Export,
                "later".into(),
                None,
                ProgressUnit::Steps,
                1
            ),
            Err(TableError::DuplicateId)
        );
        let update = table.progress("a", 12, None, 100).unwrap().unwrap();
        assert_eq!(update.task.progress.done, 12);
        assert_eq!(update.task.progress.total, None);
        let ended = table
            .finish("a", TaskState::Completed, "end".into(), None)
            .unwrap();
        assert_eq!(ended.task.ended_at.as_deref(), Some("end"));
        assert_eq!(table.list().tasks, vec![ended.task.clone()]);
        let value = serde_json::to_value(&ended).unwrap();
        assert_eq!(value["task"]["state"], "completed");
        assert_eq!(serde_json::from_value::<TaskUpdated>(value).unwrap(), ended);
    }

    #[test]
    fn terminal_tasks_are_immutable_for_every_end_state() {
        for state in [
            TaskState::Completed,
            TaskState::Failed,
            TaskState::Cancelled,
            TaskState::Lost,
        ] {
            let mut table = TaskTable::default();
            create(&mut table, "a", 0);
            assert_eq!(
                table.finish("a", TaskState::Running, "bad".into(), None),
                Err(TableError::ExpectedTerminalState)
            );
            table.progress("a", 1, Some(10), 1).unwrap();
            let error = ErrorObject {
                code: "EXPORT_FAILED".into(),
                params: BTreeMap::new(),
                english_detail: "test failure".into(),
            };
            let ended = table.finish("a", state, "end".into(), Some(error)).unwrap();
            assert_eq!(
                table.progress("a", 9, None, 200),
                Err(TableError::AlreadyTerminal)
            );
            assert_eq!(
                table.finish("a", TaskState::Completed, "changed".into(), None),
                Err(TableError::AlreadyTerminal)
            );
            assert_eq!(table.get("a"), Some(&ended.task));
            assert!(table.due_updates(1000).is_empty());
        }
        let mut table = TaskTable::default();
        assert_eq!(
            table.progress("missing", 0, None, 0),
            Err(TableError::UnknownTask)
        );
        assert_eq!(
            table.finish("missing", TaskState::Lost, "end".into(), None),
            Err(TableError::UnknownTask)
        );
    }

    #[test]
    fn list_keeps_all_running_and_the_most_recent_terminal_tasks() {
        let mut table = TaskTable::default();
        for n in 0..300 {
            create(&mut table, &format!("running-{n:03}"), 0);
        }
        for n in 0..300 {
            let id = format!("ended-{n:03}");
            create(&mut table, &id, 0);
            table
                .finish(&id, TaskState::Completed, "end".into(), None)
                .unwrap();
        }
        let tasks = table.list().tasks;
        assert_eq!(tasks.len(), 300 + 256);
        assert_eq!(
            tasks
                .iter()
                .filter(|t| t.state == TaskState::Running)
                .count(),
            300
        );
        assert!(table.get("ended-043").is_none());
        assert_eq!(tasks[300].task_id, "ended-044");
        assert_eq!(tasks.last().unwrap().task_id, "ended-299");
    }

    #[test]
    fn a_task_of_another_table_goes_on_here_or_stays_ended() {
        let mut other = TaskTable::default();
        create(&mut other, "a", 0);
        create(&mut other, "b", 0);
        other.progress("a", 300, Some(1000), 0).unwrap();
        other
            .finish("b", TaskState::Lost, "end".into(), None)
            .unwrap();
        let mut table = TaskTable::default();
        for task in other.list().tasks {
            let adopted = table.adopt(task.clone(), 5000).unwrap();
            assert_eq!(adopted.task, task);
            assert_eq!(table.adopt(task, 5000), Err(TableError::DuplicateId));
        }
        assert_eq!(table.list(), other.list());
        assert!(
            table
                .progress("a", 400, Some(1000), 5099)
                .unwrap()
                .is_none()
        );
        assert_eq!(table.due_updates(5100)[0].task.progress.done, 400);
        assert_eq!(
            table.finish("b", TaskState::Completed, "later".into(), None),
            Err(TableError::AlreadyTerminal)
        );
        // It counts among the ended ones that are retained.
        for n in 0..TERMINAL_TASK_LIMIT {
            let id = format!("ended-{n:03}");
            create(&mut table, &id, 0);
            table
                .finish(&id, TaskState::Completed, "end".into(), None)
                .unwrap();
        }
        assert!(table.get("b").is_none());
        assert!(table.get("a").is_some());
    }

    #[test]
    fn fake_clock_limits_updates_preserves_last_progress_and_finishes_immediately() {
        let mut table = TaskTable::default();
        let mut updates = vec![create(&mut table, "a", 0)];
        for n in 1..=1000 {
            let now = n * 2 - 1;
            if let Some(update) = table.progress("a", n, Some(1000), now).unwrap() {
                updates.push(update);
            }
            updates.extend(table.due_updates(now));
        }
        updates.extend(table.due_updates(2100));
        assert!(updates.len() <= 21, "{}", updates.len());
        assert_eq!(updates.last().unwrap().task.progress.done, 1000);
        assert!(table.due_updates(2200).is_empty());
        table.progress("a", 1001, Some(1001), 2101).unwrap();
        let ended = table
            .finish("a", TaskState::Completed, "end".into(), None)
            .unwrap();
        assert_eq!(ended.task.progress.done, 1001);
        assert_eq!(ended.task.state, TaskState::Completed);
        assert!(table.due_updates(3000).is_empty());
    }

    #[test]
    fn backwards_clock_never_releases_progress_early() {
        let mut table = TaskTable::default();
        create(&mut table, "a", 1000);
        assert!(table.progress("a", 1, None, 1).unwrap().is_none());
        assert!(table.due_updates(1099).is_empty());
        assert_eq!(table.due_updates(1100)[0].task.progress.done, 1);
    }
}
