// println!(); Vec::new(); std::fs; use all::*;
/* panic!(); /* Mutex; */ format!("nested"); */
const TEXT: &str = "println!(); \\";
const BYTES: &[u8] = b"Vec::new(); \" panic!();";
const RAW: &str = r###"std::io; "## panic!(); use all::*;"###;
const RAW_BYTES: &[u8] = br##"Mutex; println!();"##;
const CHARACTER: char = '\'';
const BYTE: u8 = b'\x7b';
const UNICODE: char = '\u{007b}';
fn borrowed<'a, 'long>(input: &'a [f32], other: &'long [f32]) -> &'a [f32] { input }
