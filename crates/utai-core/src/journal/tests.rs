// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use serde_json::{Value, json};
use std::sync::Arc;
use utai_doc::Document;
use utai_protocol::types::DocCommand;

mod format;
mod thread;

const TRACK: &str = "00000000-0000-4000-8000-000000000001";

fn command(op: &str, target: Option<&str>, fields: Value) -> DocCommand {
    DocCommand {
        op: op.into(),
        target_id: target.map(str::to_owned),
        fields: serde_json::from_value(fields).unwrap(),
    }
}
fn set_format() -> DocCommand {
    let fields = json!({"sampleRateHz":48000,"bpm":120});
    command("project.setFormat", None, fields)
}
fn add_track() -> DocCommand {
    let fields = json!({"name":"Audio 1","kind":"audio"});
    command("track.add", Some(TRACK), fields)
}
fn gain(db: f64) -> DocCommand {
    command("track.set", Some(TRACK), json!({"gainDb":db}))
}
/// A clip whose path makes the command as long as this and a little more.
fn add_clip(id: &str, bytes: usize) -> DocCommand {
    let path = format!(r"\\server\share\{}.wav", "x".repeat(bytes));
    let fields = json!({"trackId":TRACK,"sourcePath":path,"sourceStartFrame":0,"timelineStartTick":0,
        "lengthFrames":1000});
    command("clip.add", Some(id), fields)
}

/// What core does with a command before the journal gets it.
#[derive(Default)]
struct Editor(Document);
impl Editor {
    fn group(&mut self, commands: &[DocCommand]) -> Group {
        let mut group = Group::default();
        for command in commands {
            let resolved = self.0.apply(command, &mut || panic!("no id")).unwrap();
            assert!(group.add(&entry(&resolved)));
        }
        group
    }
    fn append(&mut self, commands: &[DocCommand]) -> Job {
        let group = self.group(commands);
        Job::Append(group, Arc::new(self.0.clone()))
    }
}
