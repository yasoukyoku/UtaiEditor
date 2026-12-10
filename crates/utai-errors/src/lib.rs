//! The single error-code table and its build-time checks.
include!(concat!(env!("OUT_DIR"), "/codes.rs"));

#[cfg(test)]
#[path = "../table_check.rs"]
mod table_check;

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn catalogue_round_trip() {
        assert!(!ErrorCode::ALL.is_empty());
        for &code in ErrorCode::ALL {
            assert_eq!(ErrorCode::from_code(code.as_str()), Some(code));
        }
        assert_eq!(ErrorCode::from_code("UNKNOWN"), None);
    }

    #[test]
    fn protocol_and_application_codes() {
        let code = ErrorCode::ProtocolVersionMismatch;
        assert!(code.is_protocol_layer());
        assert!(code.is_candidate());
        assert_eq!(
            code.params(),
            &["component", "expected_version", "actual_version"]
        );
        assert_eq!(code.fluent_id(), "error-protocol-version-mismatch");
        assert!(!ErrorCode::StorageCannotRead.is_protocol_layer());
        assert_eq!(ErrorCode::UiAudioEmitted.params(), &[] as &[&str]);
    }

    #[test]
    fn missing_translation_fixture_fails() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tools/ci/tests/fixtures/missing-error-text");
        let errors = table_check::validate(&root).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|error| error.contains("ERROR_TEXT") && error.contains("locales/zh"))
        );
    }

    #[test]
    fn parser_accepts_real_tables() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let codes = table_check::validate(&root).unwrap();
        assert_eq!(codes.len(), ErrorCode::ALL.len());
        assert!(codes[0].protocol && codes[0].candidate);
        assert_eq!(codes[0].params.len(), 3);
    }
}
