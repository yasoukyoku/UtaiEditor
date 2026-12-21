// SPDX-License-Identifier: GPL-3.0-or-later
//! The facts of a minidump that a case judges: the crashed process, its crashed thread and the code. A dump holds
//! memory of its process, so nothing else of the file leaves this module.

const SIGNATURE: u32 = 0x504d_444d; // "MDMP"
const EXCEPTION_STREAM: u32 = 6;
const MISC_INFO_STREAM: u32 = 15;
const MISC1_PROCESS_ID: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dump {
    pub pid: Option<u32>,
    pub thread: u32,
    pub code: u32,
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
    // Entries of 12 bytes: type, size, place in the file.
    let stream = |wanted: u32, least: u32| -> Result<Option<usize>, &'static str> {
        for index in 0..count.min(4096) {
            let entry = directory + index * 12;
            if word(entry).ok_or("truncated stream directory")? == wanted {
                let size = word(entry + 4).ok_or("truncated stream directory")?;
                let place = word(entry + 8).ok_or("truncated stream directory")? as usize;
                if size < least || bytes.len() < place + size as usize {
                    return Err("truncated stream");
                }
                return Ok(Some(place));
            }
        }
        Ok(None)
    };
    // MINIDUMP_EXCEPTION_STREAM: thread id, alignment, then the exception record that begins with the code.
    let exception = stream(EXCEPTION_STREAM, 168)?.ok_or("no exception stream")?;
    // MINIDUMP_MISC_INFO: size, flags, process id.
    let pid = match stream(MISC_INFO_STREAM, 24)? {
        Some(misc) if word(misc + 4).unwrap_or(0) & MISC1_PROCESS_ID != 0 => word(misc + 8),
        _ => None,
    };
    Ok(Some(Dump {
        pid,
        thread: word(exception).ok_or("truncated stream")?,
        code: word(exception + 8).ok_or("truncated stream")?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A header, two directory entries, an exception stream and a misc info stream.
    fn good() -> Vec<u8> {
        let mut words = vec![SIGNATURE, 0xa793, 2, 32, 0, 0, 0, 0];
        words.extend([EXCEPTION_STREAM, 168, 56, MISC_INFO_STREAM, 24, 224]);
        words.extend([77, 0, 0xc000_0005]);
        words.resize(56, 0);
        words.extend([24, MISC1_PROCESS_ID, 4242, 0, 0, 0]);
        words.iter().flat_map(|word| word.to_le_bytes()).collect()
    }
    fn set(bytes: &mut [u8], word: usize, value: u32) {
        bytes[word * 4..word * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn a_complete_dump_gives_its_process_thread_and_code() {
        let expected = Dump {
            pid: Some(4242),
            thread: 77,
            code: 0xc000_0005,
        };
        assert_eq!(facts(&good()), Ok(Some(expected)));
    }
    #[test]
    fn an_empty_file_and_a_zero_signature_are_not_finished() {
        assert_eq!(facts(&[]), Ok(None));
        let mut bytes = good();
        set(&mut bytes, 0, 0);
        assert_eq!(facts(&bytes), Ok(None));
    }
    #[test]
    fn one_change_makes_each_other_file_unusable() {
        let mut other = good();
        set(&mut other, 0, 0x4b50_4550);
        assert_eq!(facts(&other), Err("no minidump signature"));
        let mut none = good();
        set(&mut none, 8, 5);
        assert_eq!(facts(&none), Err("no exception stream"));
        let mut far = good();
        set(&mut far, 10, 1 << 20);
        assert_eq!(facts(&far), Err("truncated stream"));
        let mut small = good();
        set(&mut small, 9, 167);
        assert_eq!(facts(&small), Err("truncated stream"));
        let bytes = good();
        assert_eq!(facts(&bytes[..8]), Err("truncated header"));
        assert_eq!(facts(&bytes[..40]), Err("truncated stream directory"));
        // The end of the exception stream is missing, its first words are there.
        assert_eq!(facts(&bytes[..200]), Err("truncated stream"));
    }
    #[test]
    fn a_dump_without_a_process_id_says_so() {
        let mut bytes = good();
        set(&mut bytes, 57, 0);
        assert_eq!(facts(&bytes).unwrap().unwrap().pid, None);
    }
}
