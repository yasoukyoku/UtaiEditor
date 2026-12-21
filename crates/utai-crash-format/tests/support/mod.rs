// SPDX-License-Identifier: GPL-3.0-or-later

/// The bytes of a table in hexadecimal. What follows a `;` in a line is a comment.
pub fn bytes(table: &str) -> Vec<u8> {
    let digits: String = table
        .lines()
        .flat_map(|line| line.split(';').next())
        .flat_map(str::split_whitespace)
        .collect();
    assert!(digits.is_ascii() && digits.len().is_multiple_of(2));
    (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).unwrap())
        .collect()
}
