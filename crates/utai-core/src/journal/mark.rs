// SPDX-License-Identifier: GPL-3.0-or-later
//! The mark says how far an opening of the journal got: `<run id> <starts> <place>` and a line end, of the same width
//! during one opening, so that it can be written over itself. It has to outlive the process and not the machine, so
//! nothing flushes it. A core that finds the mark of two openings of its run in a row that ended core opens the journal
//! only if the user asks for it.
use std::time::Duration;

/// How many openings in a row may end core.
const UNFINISHED: u32 = 2;
/// What a journal holds can end core right after the replay too, so an opening counts until core has had the document for
/// this long. It is longer than the first load of audio may take, and shorter than the time in which the guardian counts
/// the restarts. The tests in this crate do not wait as long.
pub(crate) const SETTLED_AFTER: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });
/// The place behind the last record.
pub(crate) const LAST: u64 = 9_999_999_999_999_999;

/// What an opening does.
#[derive(Debug, PartialEq)]
pub(crate) enum Next {
    /// Replays, as the opening with this number.
    Replay(u32),
    /// Leaves the journal alone. The last opening stood at this place.
    Refuse { starts: u32, place: u64 },
}

/// `place` is the number of the record that is read and applied, counted from the end of the base. It is 0 as long as
/// there is nothing that could be left out: before the first one, and after the replay if there is none.
pub(crate) fn line(run: &str, starts: u32, place: u64) -> String {
    format!("{run} {starts} {place:016}\n")
}

/// Decides by the mark of the last opening, if there is one. A mark of another run does not count, because a user or a
/// power loss can have ended that one; neither does one that cannot be read.
pub(crate) fn next(previous: Option<&[u8]>, run: &str) -> Next {
    match previous.and_then(|mark| parse(mark, run)) {
        Some((starts, place)) if starts >= UNFINISHED => Next::Refuse { starts, place },
        Some((starts, _)) => Next::Replay(starts + 1),
        None => Next::Replay(1),
    }
}

fn parse(mark: &[u8], run: &str) -> Option<(u32, u64)> {
    let mut parts = std::str::from_utf8(mark)
        .ok()?
        .trim_end()
        .split(' ')
        .skip(1);
    let (starts, place) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    // Written again it has to be the same, or it is no mark of this run.
    (starts > 0 && line(run, starts, place).as_bytes() == mark).then_some((starts, place))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn after_two_unfinished_openings_in_a_run_there_is_no_third_one() {
        let (run, other) = ("a".repeat(32), "b".repeat(32));
        let mark = |run: &str, starts, place| line(run, starts, place).into_bytes();
        assert_eq!(next(None, &run), Next::Replay(1));
        assert_eq!(next(Some(&mark(&run, 1, 17)), &run), Next::Replay(2));
        for place in [0, 17, LAST] {
            let refused = Next::Refuse { starts: 2, place };
            assert_eq!(next(Some(&mark(&run, 2, place)), &run), refused);
        }
        assert_eq!(mark(&run, 1, 0).len(), mark(&run, 2, LAST).len());

        // What does not count.
        assert_eq!(next(Some(&mark(&other, 2, 17)), &run), Next::Replay(1));
        let good = mark(&run, 2, 17);
        let mut unreadable = vec![vec![], b"\n".to_vec(), vec![0; good.len()], vec![0xff; 9]];
        unreadable.push(good[..good.len() - 1].to_vec());
        unreadable.push([&good[..], b"\n"].concat());
        unreadable.push(format!("{run} 2 17\n").into());
        unreadable.push(format!("{run} 0 0000000000000017\n").into());
        unreadable.push(format!("{run} -2 0000000000000017\n").into());
        for bad in unreadable {
            let text = String::from_utf8_lossy(&bad).into_owned();
            assert_eq!(next(Some(&bad), &run), Next::Replay(1), "{text:?}");
        }
    }
}
