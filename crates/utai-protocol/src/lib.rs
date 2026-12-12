//! Generated protocol types, method descriptors and clock snapshot codec.
// SPDX-License-Identifier: MIT OR Apache-2.0
pub mod generated;
pub use generated::{clock, constants, methods, runtime, types};

#[cfg(test)]
mod tests {
    use super::{runtime, types::*};
    use serde_json::json;

    #[test]
    fn reserved_clock_bytes_are_checked_even_with_valid_crc() {
        let mut bytes = super::clock::vector_record().encode();
        bytes[super::clock::RESERVED_OFFSET] = 1;
        let crc = super::clock::crc32(&bytes);
        bytes[super::clock::CRC32_OFFSET..super::clock::CRC32_OFFSET + 4]
            .copy_from_slice(&crc.to_le_bytes());
        assert_eq!(
            super::clock::ClockRecord::decode(&bytes),
            Err(super::clock::DecodeError::Reserved)
        );
    }
    #[test]
    fn unpaired_surrogate_escapes_are_rejected() {
        // The TypeScript and Python validators refuse to send such text, because this decoder refuses it.
        for wire in [
            r#"{"key":"a\ud83c"}"#,
            r#"{"key":"\udfb5\ud83c"}"#,
            r#"{"key":"x","\ud83c":1}"#,
        ] {
            assert!(
                runtime::decode::<SettingsGet>("SettingsGet", wire.as_bytes()).is_err(),
                "{wire}"
            );
        }
        let (pair, _) =
            runtime::decode::<SettingsGet>("SettingsGet", br#"{"key":"\ud83c\udfb5"}"#).unwrap();
        assert_eq!(pair.key.as_deref(), Some("\u{1f3b5}"));
    }
    #[test]
    fn safe_integer_optional_null_and_unknown_fields() {
        let value =
            json!({"done": 9007199254740991_u64, "total": null, "unit": "frames", "future": true});
        let (progress, ignored): (Progress, _) =
            runtime::decode("Progress", &serde_json::to_vec(&value).unwrap()).unwrap();
        assert_eq!(ignored, 1);
        assert_eq!(progress.total, None);
        let wire = runtime::encode("Progress", &progress).unwrap();
        assert!(!String::from_utf8(wire).unwrap().contains("total"));
        assert!(
            serde_json::to_vec(&Progress {
                done: 9007199254740992,
                total: None,
                unit: ProgressUnit::Frames
            })
            .unwrap_err()
            .to_string()
            .contains("IPC_FRAME_MALFORMED")
        );
        assert!(
            serde_json::from_value::<Progress>(
                json!({"done":9007199254740992_u64,"unit":"frames"})
            )
            .is_err()
        );
        assert!(runtime::project("Progress", json!({"done":null,"unit":"frames"})).is_err());
        assert!(runtime::project("Role", json!("futureRole")).is_ok());
        assert!(runtime::project("TaskState", json!("futureState")).is_err());
    }
}
