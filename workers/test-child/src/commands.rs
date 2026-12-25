// SPDX-License-Identifier: GPL-3.0-or-later
//! What a test tells a connected process while it runs. The guardian gives its children no input, so the commands stand in
//! a file, one in each line, and the test adds lines to it.
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::PathBuf,
    time::Duration,
};
use utai_protocol::types::{ReportPressed, ShellWindows, Stopped};

#[derive(Debug, PartialEq)]
pub enum Command {
    /// Sends no more heartbeats.
    Silent,
    /// Sends a heartbeat now and goes on with one each second.
    Beat,
    /// Sends a heartbeat that announces a long step of this length, and no more after it.
    Busy(Duration),
    /// Says as a shell that its window is on the screen.
    Ready,
    /// Says as a shell that these windows are open.
    Windows(ShellWindows),
    /// Asks as a shell which windows were open before, and prints the answer.
    AskWindows,
    /// Starts `test-third-party` with this mode and at most one argument for it. It goes on when this process ends.
    Start(Vec<String>),
    /// Says as the report process that the user pressed a button.
    Press(ReportPressed),
    /// Answers as the audio process the last request that it heard.
    Answer(Stopped),
    /// Asks as core for one more start of this instance.
    StartAgain(String),
    /// Says goodbye and goes on, as if its end hung.
    Goodbye,
    /// Ends in order.
    Done,
}

fn parse(line: &str) -> Result<Command, String> {
    let unreadable = |error: serde_json::Error| error.to_string();
    Ok(match line.split_once(' ') {
        None if line == "silent" => Command::Silent,
        None if line == "beat" => Command::Beat,
        None if line == "ready" => Command::Ready,
        None if line == "ask-windows" => Command::AskWindows,
        None if line == "goodbye" => Command::Goodbye,
        None if line == "done" => Command::Done,
        Some(("busy", time)) => Command::Busy(crate::connect::timer(time)?),
        Some(("start", mode)) => Command::Start(mode.splitn(2, ' ').map(Into::into).collect()),
        Some(("press", pressed)) => {
            Command::Press(serde_json::from_str(pressed).map_err(unreadable)?)
        }
        Some(("windows", windows)) => {
            Command::Windows(serde_json::from_str(windows).map_err(unreadable)?)
        }
        Some(("answer", result)) => {
            Command::Answer(serde_json::from_str(result).map_err(|error| error.to_string())?)
        }
        Some(("startAgain", instance)) => Command::StartAgain(instance.into()),
        _ => return Err(format!("unknown command {line}")),
    })
}

pub struct Commands {
    path: PathBuf,
    /// The bytes that were read already.
    read: u64,
}

impl Commands {
    pub fn new(path: PathBuf) -> Self {
        Self { path, read: 0 }
    }

    /// The next whole line that nobody has read yet, which is repeated on stdout. The file may come later than the process.
    /// Only what was added to it since is read. A test adds lines, so a file that got shorter is an error.
    pub fn next(&mut self) -> Result<Option<Command>, String> {
        let cannot = |error: io::Error| format!("the commands cannot be read: {error}");
        let mut file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(cannot(error)),
        };
        if file.metadata().map_err(cannot)?.len() < self.read {
            return Err("the commands file got shorter".into());
        }
        let mut new = Vec::new();
        file.seek(SeekFrom::Start(self.read))
            .and_then(|_| file.read_to_end(&mut new))
            .map_err(cannot)?;
        let Some(end) = new.iter().position(|byte| *byte == b'\n') else {
            return Ok(None);
        };
        self.read += end as u64 + 1;
        let line = String::from_utf8_lossy(&new[..end]);
        let command = parse(&line)?;
        println!("command {line}");
        Ok(Some(command))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use utai_protocol::types::ReportButton;

    #[test]
    fn only_whole_lines_are_commands_and_each_is_taken_once() {
        let path = std::env::temp_dir().join(format!("test-child-{}.commands", std::process::id()));
        let mut commands = Commands::new(path.clone());
        assert_eq!(commands.next(), Ok(None));
        fs::write(&path, "silent\nbusy 50").unwrap();
        assert_eq!(commands.next(), Ok(Some(Command::Silent)));
        assert_eq!(commands.next(), Ok(None));
        fs::write(
            &path,
            "silent\nbusy 5000\nbeat\nready\nstart hold a file\n\
             press {\"number\": 2, \"button\": \"exit\"}\nanswer {\"stopped\": true}\n\
             startAgain audio\nwindows {\"windows\": [], \"next\": 4}\nask-windows\ngoodbye\ndone\nbusy\n",
        )
        .unwrap();
        for command in [
            Command::Busy(Duration::from_secs(5)),
            Command::Beat,
            Command::Ready,
            Command::Start(vec!["hold".into(), "a file".into()]),
            Command::Press(ReportPressed {
                number: 2,
                button: ReportButton::Exit,
            }),
            Command::Answer(Stopped { stopped: true }),
            Command::StartAgain("audio".into()),
            Command::Windows(ShellWindows {
                windows: vec![],
                next: 4,
            }),
            Command::AskWindows,
            Command::Goodbye,
            Command::Done,
        ] {
            assert_eq!(commands.next(), Ok(Some(command)));
        }
        assert_eq!(commands.next(), Err("unknown command busy".into()));
        // As if the child looked in the moment in which a test writes the file anew.
        fs::write(&path, "beat\n").unwrap();
        let shorter = commands.next();
        fs::remove_file(path).unwrap();
        assert_eq!(shorter, Err("the commands file got shorter".into()));
    }
}
