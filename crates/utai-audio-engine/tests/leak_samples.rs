// SPDX-License-Identifier: GPL-3.0-or-later
#![cfg(all(feature = "diag", feature = "leak-samples"))]
mod support;
use support::*;
use utai_protocol::{methods::*, types::*};

#[test]
fn leaked_numbers_match_source_bits_at_the_final_reported_position() {
    let fixture = Fixture::new(true, "null", false);
    let (path, samples) = fixture.source(
        "source.wav",
        utai_audio_wav::SampleFormat::Float32,
        2,
        48000,
        16000,
    );
    let mut client = fixture.client();
    client
        .call::<EngineLoadProjectMethod>(&project(&path, 16000))
        .unwrap();
    for (seq, op, target) in [
        (1, TransportOp::Seek, Some(1000)),
        (2, TransportOp::Play, None),
        (3, TransportOp::Seek, Some(8000)),
    ] {
        assert!(
            client
                .call::<TransportCommandMethod>(&command(seq, op, target, None))
                .unwrap()
                .accepted
        );
        let notice = client.notice::<TransportStateChangedMethod>(5);
        assert_eq!(notice.seq, seq);
        if let Some(target) = target {
            assert_eq!(notice.frame, target);
        }
        let leaked = notice.hold.as_ref().unwrap().error.params["samples"]
            .as_array()
            .unwrap();
        assert_eq!(leaked.len(), 512 * 2);
        let start = notice.frame as usize * 2;
        for (index, number) in leaked.iter().enumerate() {
            // The wire parsed this float's text as f64. Recover f32 before comparing source bits.
            assert_eq!(
                (number.as_f64().unwrap() as f32).to_bits(),
                samples[start + index].to_bits(),
                "sample {index} at source frame {}",
                notice.frame
            );
        }
    }
    fixture.shutdown();
}
