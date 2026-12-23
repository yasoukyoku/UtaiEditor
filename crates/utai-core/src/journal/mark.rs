// SPDX-License-Identifier: GPL-3.0-or-later
//! The mark says how far an opening of the journal got: `<run id> <starts> <place>` and a line end, always of the same
//! width, so that it can be written over itself. A core that finds the marks of two openings of its run that did not
//! finish does not open the journal a third time.

/// How many openings in a row may end unfinished.
const UNFINISHED: u32 = 2;

/// What an opening does.
#[derive(Debug, PartialEq)]
pub(crate) enum Next {
    /// Replays, as the opening with this number.
    Replay(u32),
    /// Leaves the journal alone. The last opening stood at the record with the number `place`.
    Refuse { starts: u32, place: u64 },
}

/// `place` is the number of the record that is being applied, 0 before the first one.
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
        let last = 9_999_999_999_999_999;
        for place in [0, 17, last] {
            let refused = Next::Refuse { starts: 2, place };
            assert_eq!(next(Some(&mark(&run, 2, place)), &run), refused);
        }
        assert_eq!(mark(&run, 1, 0).len(), mark(&run, 2, last).len());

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
