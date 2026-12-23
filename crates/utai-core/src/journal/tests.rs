// SPDX-License-Identifier: GPL-3.0-or-later
use super::{
    format::{Content, Unusable},
    *,
};
use serde_json::{Value, json};
use std::sync::Arc;
use utai_doc::Document;
use utai_protocol::types::DocCommand;

mod format;
pub(crate) mod thread;

pub(crate) const TRACK: &str = "00000000-0000-4000-8000-000000000001";

pub(crate) fn command(op: &str, target: Option<&str>, fields: Value) -> DocCommand {
    DocCommand {
        op: op.into(),
        target_id: target.map(str::to_owned),
        fields: serde_json::from_value(fields).unwrap(),
    }
}
pub(crate) fn set_format() -> DocCommand {
    let fields = json!({"sampleRateHz":48000,"bpm":120});
    command("project.setFormat", None, fields)
}
pub(crate) fn add_track() -> DocCommand {
    let fields = json!({"name":"Audio 1","kind":"audio"});
    command("track.add", Some(TRACK), fields)
}
pub(crate) fn gain(db: f64) -> DocCommand {
    command("track.set", Some(TRACK), json!({"gainDb":db}))
}
/// A clip whose path makes the command as long as this and a little more.
pub(crate) fn add_clip(id: &str, bytes: usize) -> DocCommand {
    let path = format!(r"\\server\share\{}.wav", "x".repeat(bytes));
    let fields = json!({"trackId":TRACK,"sourcePath":path,"sourceStartFrame":0,"timelineStartTick":0,
        "lengthFrames":1000});
    command("clip.add", Some(id), fields)
}

/// What a journal holds, with nothing left out.
fn read_journal(input: impl std::io::Read + std::io::Seek) -> Result<Content, Unusable> {
    crate::journal::format::read(input, None, |_| {})
}

/// The bytes of a journal that begins with this document.
pub(crate) fn journal_of(id: &str, document: &Document) -> Vec<u8> {
    let mut header = crate::journal::format::Header::new(id.into());
    crate::journal::format::begin(&mut header, document)
}

/// What core does with a command before the journal gets it.
#[derive(Default)]
pub(crate) struct Editor(pub Document);
impl Editor {
    pub fn group(&mut self, commands: &[DocCommand]) -> Group {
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
