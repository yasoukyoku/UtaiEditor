// SPDX-License-Identifier: GPL-3.0-or-later
//! The facts of a minidump that a case judges: the crashed process, its crashed thread, the code and the threads whose
//! stack is there. A dump holds memory of its process, so nothing else of the file leaves this module.

const SIGNATURE: u32 = 0x504d_444d; // "MDMP"
const THREAD_LIST_STREAM: u32 = 3;
const MEMORY_LIST_STREAM: u32 = 5;
const EXCEPTION_STREAM: u32 = 6;
const MISC_INFO_STREAM: u32 = 15;
const MISC1_PROCESS_ID: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dump {
    pub pid: Option<u32>,
    /// The crashed thread and the code. A dump that a process asked for without an exception has neither.
    pub thread: Option<u32>,
    pub code: Option<u32>,
    /// The threads that a debugger could show: their registers are there, and the listed memory has their stack.
    pub stacks: Vec<u32>,
}

/// `Ok(None)` is a file that its writer has not finished: Crashpad writes the signature last.
pub fn facts(bytes: &[u8]) -> Result<Option<Dump>, &'static str> {
    let word = |at: usize| -> Option<u32> {
        let four = bytes.get(at..at.checked_add(4)?)?;
        Some(u32::from_le_bytes(four.try_into().ok()?))
    };
    match word(0) {
        None | Some(0) => return Ok(None),
        Some(SIGNATURE) => {}
        Some(_) => return Err("no minidump signature"),
    }
    let count = word(8).ok_or("truncated header")? as usize;
    let directory = word(12).ok_or("truncated header")? as usize;
    let is_there = |size: u32, place: u32| place as usize + size as usize <= bytes.len();
    // Entries of 12 bytes: type, size, place in the file.
    let stream = |wanted: u32, least: u32| -> Result<Option<(usize, u32)>, &'static str> {
        for index in 0..count.min(4096) {
            let entry = directory + index * 12;
            if word(entry).ok_or("truncated stream directory")? == wanted {
                let size = word(entry + 4).ok_or("truncated stream directory")?;
                let place = word(entry + 8).ok_or("truncated stream directory")?;
                if size < least || !is_there(size, place) {
                    return Err("truncated stream");
                }
                return Ok(Some((place as usize, size)));
            }
        }
        Ok(None)
    };
    // A stream that is a list begins with the number of its entries.
    let entries = |wanted: u32, each: usize| -> Result<Vec<usize>, &'static str> {
        let Some((at, size)) = stream(wanted, 4)? else {
            return Ok(Vec::new());
        };
        let number = word(at).ok_or("truncated stream")? as usize;
        if number > (size as usize - 4) / each {
            return Err("truncated list");
        }
        Ok((0..number).map(|index| at + 4 + index * each).collect())
    };
    // An address in the process, then the size and the place of what lay there: 16 bytes.
    let range = |at: usize| -> Option<(u64, u32, u32)> {
        let address = u64::from(word(at)?) | u64::from(word(at + 4)?) << 32;
        Some((address, word(at + 8)?, word(at + 12)?))
    };
    let mut memory = Vec::new();
    for at in entries(MEMORY_LIST_STREAM, 16)? {
        let (address, size, place) = range(at).ok_or("truncated list")?;
        if !is_there(size, place) {
            return Err("truncated memory");
        }
        memory.push((address, size));
    }
    // MINIDUMP_THREAD: the id, at 24 the range of the stack, at 40 the size and the place of the registers.
    let mut stacks = Vec::new();
    for at in entries(THREAD_LIST_STREAM, 48)? {
        let thread = word(at).ok_or("truncated list")?;
        let (address, size, place) = range(at + 24).ok_or("truncated list")?;
        let registers = word(at + 40).zip(word(at + 44)).ok_or("truncated list")?;
        if !is_there(size, place) || !is_there(registers.0, registers.1) {
            return Err("truncated thread");
        }
        let is_listed = memory.iter().any(|&(from, bytes)| {
            address
                .checked_sub(from)
                .is_some_and(|skipped| skipped.saturating_add(size.into()) <= bytes.into())
        });
        if size > 0 && registers.0 > 0 && is_listed {
            stacks.push(thread);
        }
    }
    // MINIDUMP_EXCEPTION_STREAM: thread id, alignment, then the exception record that begins with the code.
    let exception = match stream(EXCEPTION_STREAM, 168)? {
        Some((at, _)) => Some((
            word(at).ok_or("truncated stream")?,
            word(at + 8).ok_or("truncated stream")?,
        )),
        None => None,
    };
    // MINIDUMP_MISC_INFO: size, flags, process id.
    let pid = match stream(MISC_INFO_STREAM, 24)? {
        Some((misc, _)) if word(misc + 4).unwrap_or(0) & MISC1_PROCESS_ID != 0 => word(misc + 8),
        _ => None,
    };
    Ok(Some(Dump {
        pid,
        thread: exception.map(|(thread, _)| thread),
        code: exception.map(|(_, code)| code),
        stacks,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words at which the parts of `good` begin.
    const EXCEPTION: usize = 20;
    const MISC: usize = 62;
    const THREADS: usize = 68;
    const MEMORY: usize = 93;
    /// 16 bytes: the registers of both threads and their stacks.
    const DATA: usize = 98;

    /// A header, four directory entries, their streams and the data of two threads. The memory is one range that holds
    /// both stacks.
    fn good() -> Vec<u8> {
        let at = |word: usize| word as u32 * 4;
        let mut words = vec![SIGNATURE, 0xa793, 4, 32, 0, 0, 0, 0];
        words.extend([EXCEPTION_STREAM, 168, at(EXCEPTION)]);
        words.extend([MISC_INFO_STREAM, 24, at(MISC)]);
        words.extend([THREAD_LIST_STREAM, 100, at(THREADS)]);
        words.extend([MEMORY_LIST_STREAM, 20, at(MEMORY)]);
        words.extend([77, 0, 0xc000_0005]);
        words.resize(MISC, 0);
        words.extend([24, MISC1_PROCESS_ID, 4242, 0, 0, 0]);
        words.push(2);
        for (thread, stack) in [(76, 0), (77, 1)] {
            words.extend([thread, 0, 0, 0, 0, 0]);
            words.extend([0x1000 + stack * 4, 2, 4, at(DATA + 2) + stack * 4]);
            words.extend([4, at(DATA) + stack * 4]);
        }
        words.extend([1, 0x1000, 2, 8, at(DATA + 2)]);
        words.resize(DATA + 4, 0);
        words.iter().flat_map(|word| word.to_le_bytes()).collect()
    }
    fn set(bytes: &mut [u8], word: usize, value: u32) {
        bytes[word * 4..word * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    /// `good` with one other word.
    fn with(word: usize, value: u32) -> Vec<u8> {
        let mut bytes = good();
        set(&mut bytes, word, value);
        bytes
    }

    #[test]
    fn a_complete_dump_gives_its_process_thread_code_and_stacks() {
        let expected = Dump {
            pid: Some(4242),
            thread: Some(77),
            code: Some(0xc000_0005),
            stacks: vec![76, 77],
        };
        assert_eq!(facts(&good()), Ok(Some(expected)));
    }
    #[test]
    fn a_dump_without_an_exception_has_no_thread_and_no_code() {
        let dump = facts(&with(8, 0)).unwrap().unwrap();
        assert_eq!((dump.pid, dump.thread, dump.code), (Some(4242), None, None));
        assert_eq!(dump.stacks, [76, 77]);
    }
    #[test]
    fn a_thread_without_its_registers_or_its_stack_in_the_listed_memory_is_left_out() {
        let second = THREADS + 1 + 12;
        for (what, bytes, stacks) in [
            ("no list of threads", with(14, 0), vec![]),
            ("no list of memory", with(17, 0), vec![]),
            ("an empty list of memory", with(MEMORY, 0), vec![]),
            ("an empty stack", with(second + 8, 0), vec![76]),
            ("no registers", with(second + 10, 0), vec![76]),
            (
                "a stack below the memory",
                with(second + 6, 0xffc),
                vec![76],
            ),
            (
                "a stack beyond the memory",
                with(second + 6, 0x1008),
                vec![76],
            ),
            ("half of the memory", with(MEMORY + 3, 4), vec![76]),
        ] {
            assert_eq!(facts(&bytes).unwrap().unwrap().stacks, stacks, "{what}");
        }
    }
    #[test]
    fn an_empty_file_and_a_zero_signature_are_not_finished() {
        assert_eq!(facts(&[]), Ok(None));
        assert_eq!(facts(&with(0, 0)), Ok(None));
    }
    #[test]
    fn one_change_makes_each_other_file_unusable() {
        let whole = good();
        for (bytes, error) in [
            (with(0, 0x4b50_4550), "no minidump signature"),
            (with(10, 1 << 20), "truncated stream"),
            (with(9, 167), "truncated stream"),
            (with(THREADS, 3), "truncated list"),
            (with(MEMORY, u32::MAX), "truncated list"),
            (with(MEMORY + 4, 1 << 20), "truncated memory"),
            (with(THREADS + 1 + 9, 1 << 20), "truncated thread"),
            (with(THREADS + 1 + 11, 1 << 20), "truncated thread"),
            (whole[..8].to_vec(), "truncated header"),
            (whole[..40].to_vec(), "truncated stream directory"),
            // Every list is there, and only the last stack is not.
            (whole[..whole.len() - 4].to_vec(), "truncated memory"),
        ] {
            assert_eq!(facts(&bytes), Err(error));
        }
    }
    #[test]
    fn a_dump_without_a_process_id_says_so() {
        let dump = facts(&with(MISC + 1, 0)).unwrap().unwrap();
        assert_eq!(dump.pid, None);
    }
}
