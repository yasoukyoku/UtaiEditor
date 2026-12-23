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
    /// Reads `value` as a `T` and writes it again; every field of `value` must be known and come back.
    fn round_trip<T: serde::Serialize + serde::de::DeserializeOwned>(
        name: &str,
        value: &serde_json::Value,
    ) {
        let (decoded, ignored): (T, _) =
            runtime::decode(name, &serde_json::to_vec(value).unwrap()).unwrap();
        assert_eq!(ignored, 0, "{value}");
        let wire = runtime::encode(name, &decoded).unwrap();
        assert_eq!(
            &serde_json::from_slice::<serde_json::Value>(&wire).unwrap(),
            value
        );
    }
    #[test]
    fn a_crash_record_names_its_dump_or_the_reason_for_none() {
        // A record of the contract before the reasons, which had to have every field but the message of a panic.
        let old = json!({
            "role":"audio","pid":41,"processStartTime":"134098765432109876","exitCode":"0xC0000005",
            "exitCodeName":"STATUS_ACCESS_VIOLATION","endClass":"nativeCrash","trigger":"crashHandler",
            "logTail":["last line"],"dumpBytes":1024
        });
        round_trip::<DumpMetadata>("DumpMetadata", &old);
        let mut with_dump = old.clone();
        for (field, value) in [
            ("instance", json!("audio-1")),
            ("exceptionCode", json!("0xC0000005")),
            ("dumpFile", json!("audio.41.dmp")),
        ] {
            with_dump[field] = value;
        }
        round_trip::<DumpMetadata>("DumpMetadata", &with_dump);
        // A panic that was caught: the process has no end yet.
        round_trip::<DumpMetadata>(
            "DumpMetadata",
            &json!({"role":"core","pid":42,"trigger":"panicHook","panicMessage":"index out of range","logTail":[],
                "dumpFile":"core.42.dmp","dumpBytes":2048}),
        );
        round_trip::<DumpMetadata>(
            "DumpMetadata",
            &json!({"role":"worker","instance":"worker-1","pid":43,"exitCode":"0xC0000135","logTail":[],
                "noDumpReason":"notStarted","noDumpDetail":"The loader ended the process."}),
        );
        for required in ["role", "pid", "logTail"] {
            let mut short = old.clone();
            short.as_object_mut().unwrap().remove(required);
            assert!(
                runtime::project("DumpMetadata", short).is_err(),
                "{required}"
            );
        }
    }
    #[test]
    fn an_end_carries_each_reason_for_a_missing_dump() {
        let end = json!({
            "role":"audio","instance":"audio-1","pid":41,"exitCode":"0xC0000409","exitCodeName":"STATUS_STACK_BUFFER_OVERRUN",
            "endClass":"nativeCrash","stdioLogPath":"logs/audio-1.log","lastLogLines":[]
        });
        round_trip::<ProcEnded>("ProcEnded", &end);
        for reason in [
            "noChannel",
            "notRequested",
            "refused",
            "interrupted",
            "writeFailed",
            "notStarted",
        ] {
            let mut end = end.clone();
            end["noDumpReason"] = json!(reason);
            round_trip::<ProcEnded>("ProcEnded", &end);
        }
        let mut unknown = end;
        unknown["noDumpReason"] = json!("anotherReason");
        assert!(runtime::project("ProcEnded", unknown).is_err());
    }
    #[test]
    fn an_end_with_a_code_of_the_program_is_an_error_exit() {
        let end = json!({"role":"worker","instance":"worker-1","pid":43,"exitCode":"0x00000007","exitCodeName":"unknown",
            "endClass":"errorExit","stdioLogPath":"logs/worker-1.log","lastLogLines":[]});
        round_trip::<ProcEnded>("ProcEnded", &end);
        let (decoded, _): (ProcEnded, _) =
            runtime::decode("ProcEnded", &serde_json::to_vec(&end).unwrap()).unwrap();
        assert_eq!(decoded.end_class, Some(EndClass::ErrorExit));
        let mut unknown = end;
        unknown["endClass"] = json!("otherExit");
        assert!(runtime::project("ProcEnded", unknown).is_err());
    }
    #[test]
    fn an_end_says_why_a_process_stays_off_also_without_a_code() {
        let spent = json!({
            "role":"audio","instance":"audio-1","pid":41,"exitCode":"0xC0000005","exitCodeName":"STATUS_ACCESS_VIOLATION",
            "endClass":"nativeCrash","stdioLogPath":"logs/audio-1.log","lastLogLines":["last line"],
            "error":{"code":"PROC_RESTART_BUDGET_SPENT","params":{"component":"audio","restarts":3,"minutes":5},
                "englishDetail":"The restart budget of audio-1 is spent."}
        });
        round_trip::<ProcEnded>("ProcEnded", &spent);
        // A process that could not be ended: the guardian gives up on its waiter, so there is no code, and the output file
        // only if the guardian knows it. This one leaves it out.
        let not_ending = json!({
            "role":"core","instance":"core-1","pid":42,"lastLogLines":[],
            "error":{"code":"PROC_NOT_ENDING","params":{"component":"core"},
                "englishDetail":"core-1 did not end within 10 s of its termination."}
        });
        round_trip::<ProcEnded>("ProcEnded", &not_ending);
        // No start of it succeeded, so there is no process to name.
        let not_started = json!({
            "role":"audio","instance":"audio-1","lastLogLines":[],
            "error":{"code":"PROC_START_FAILED","params":{"role":"audio","call":"CreateProcessW","os_error":2},
                "englishDetail":"audio-1 could not be started."}
        });
        round_trip::<ProcEnded>("ProcEnded", &not_started);
        let mut broken = spent;
        broken["error"] = json!({"code":"PROC_RESTART_BUDGET_SPENT"});
        assert!(runtime::project("ProcEnded", broken).is_err());
    }
}
