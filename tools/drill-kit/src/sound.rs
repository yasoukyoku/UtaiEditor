// SPDX-License-Identifier: GPL-3.0-or-later
//! Pure loopback judgement. Packet times describe the device, never a driver return.
use crate::{Check, Error, Status};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub const QUIET: f32 = 0.001;
pub const FOREIGN: f32 = 0.0625;
pub const DISCONTINUITY: u32 = 1;
pub const SILENT: u32 = 2;
pub const TIMESTAMP_ERROR: u32 = 4;
const SECOND: i128 = 1_000_000_000;
const WINDOW: i128 = SECOND / 100;

/// Integer arithmetic preserves low-order ticks even after long machine uptimes.
pub fn counter_ns(counter: u64, frequency: u64) -> Result<i128, Error> {
    if frequency == 0 {
        return Err(Error::data(
            "clock",
            "nonzero performance-counter frequency",
        ));
    }
    Ok(i128::from(counter) * SECOND / i128::from(frequency))
}

#[derive(Clone, Debug)]
pub struct Packet {
    pub arrival_qpc: u64,
    pub device_hns: u64,
    pub flags: u32,
    /// Interleaved frames, with all endpoint channels retained.
    pub samples: Vec<f32>,
}

#[derive(Clone, Debug)]
pub struct Recording {
    pub frequency: u64,
    pub rate: u32,
    pub channels: u16,
    pub endpoint_id: String,
    pub remote: bool,
    pub finished: bool,
    pub errors: Vec<Error>,
    pub packets: Vec<Packet>,
}

#[derive(Clone, Copy, Debug)]
pub struct Moments {
    pub press: u64,
    pub playing: u64,
    pub stopped: u64,
}

/// Plain diagnostic summaries for the manual recorder. Endpoint identity stays
/// in local packet evidence and is never included in this printable summary.
pub fn summary(recording: &Recording) -> Result<Value, Error> {
    let origin = recording
        .packets
        .first()
        .map_or(0, |packet| packet.device_hns);
    let data = analyze(recording, counter_ns(origin, 10_000_000)?, None, None)?;
    let mut seconds = BTreeMap::<i128, f32>::new();
    for (bin, window) in &data.windows {
        let level = seconds
            .entry((bin * WINDOW).div_euclid(SECOND))
            .or_default();
        *level = level.max(window.peak);
    }
    let mut last = None;
    let mut holes = 0;
    for &(start, end, _) in &data.intervals {
        if last.is_some_and(|previous| start - previous > WINDOW) {
            holes += 1;
        }
        last = Some(last.map_or(end, |previous: i128| previous.max(end)));
    }
    let levels: Vec<_> = seconds
        .into_iter()
        .map(|(second, level)| json!({"second": second.to_string(), "level": level}))
        .collect();
    Ok(json!({"packets": recording.packets.len(), "holes": holes,
        "flaggedPackets": recording.packets.iter().filter(|packet| packet.flags != 0).count(), "seconds":levels}))
}

struct Window {
    peak: f32,
    channels: Vec<f32>,
}
struct Analysis {
    windows: BTreeMap<i128, Window>,
    before_stop: BTreeMap<i128, Window>,
    foreign_tail: bool,
    intervals: Vec<(i128, i128, u32)>,
    last_loud_end: Option<i128>,
    peak: f32,
    peak_at: i128,
}

fn analyze(
    recording: &Recording,
    origin: i128,
    stop: Option<i128>,
    span: Option<(i128, i128)>,
) -> Result<Analysis, Error> {
    if recording.rate == 0 || recording.channels == 0 {
        return Err(Error::data("recording", "nonzero sample rate and channels"));
    }
    let channels = usize::from(recording.channels);
    let frame_rate = recording.rate;
    let mut data = Analysis {
        windows: BTreeMap::new(),
        before_stop: BTreeMap::new(),
        foreign_tail: false,
        intervals: Vec::new(),
        last_loud_end: None,
        peak: 0.0,
        peak_at: 0,
    };
    for packet in &recording.packets {
        let at = counter_ns(packet.device_hns, 10_000_000)? - origin;
        let frames = packet.samples.len() / channels;
        let end = at + frames as i128 * SECOND / i128::from(recording.rate);
        // All packet endpoints establish recording length and boundary coverage.
        // Samples and flags outside the span remain unjudged.
        if frames != 0 {
            data.intervals.push((at, end, packet.flags));
        }
        if span.is_some_and(|(start, until)| end <= start || at >= until) {
            continue;
        }
        if !packet.samples.len().is_multiple_of(channels) {
            return Err(Error::data("recording", "complete interleaved frames"));
        }
        for (offset, frame) in packet.samples.chunks_exact(channels).enumerate() {
            let time = at + offset as i128 * SECOND / i128::from(frame_rate);
            if span.is_some_and(|(start, until)| time < start || time >= until) {
                continue;
            }
            if packet.flags & SILENT == 0 && frame.iter().any(|value| !value.is_finite()) {
                return Err(Error::data("recording", "finite interleaved frames"));
            }
            let end = at + (offset + 1) as i128 * SECOND / i128::from(frame_rate);
            let window = data
                .windows
                .entry(time.div_euclid(WINDOW))
                .or_insert_with(|| Window {
                    peak: 0.0,
                    channels: vec![0.0; channels],
                });
            let mut level = 0.0_f32;
            for (channel, sample) in frame.iter().enumerate() {
                let sample = if packet.flags & SILENT != 0 {
                    0.0
                } else {
                    sample.abs()
                };
                window.channels[channel] = window.channels[channel].max(sample);
                level = level.max(sample);
            }
            window.peak = window.peak.max(level);
            if stop.is_some_and(|stop| time < stop) {
                let window = data
                    .before_stop
                    .entry(time.div_euclid(WINDOW))
                    .or_insert_with(|| Window {
                        peak: 0.0,
                        channels: vec![0.0; channels],
                    });
                window.peak = window.peak.max(level);
                for (channel, sample) in frame.iter().enumerate() {
                    let sample = if packet.flags & SILENT != 0 {
                        0.0
                    } else {
                        sample.abs()
                    };
                    window.channels[channel] = window.channels[channel].max(sample);
                }
            }
            if stop.is_some_and(|stop| time >= stop) && level > FOREIGN {
                data.foreign_tail = true;
            }
            if level >= QUIET {
                data.last_loud_end =
                    Some(data.last_loud_end.map_or(end, |previous| previous.max(end)));
            }
            if level > data.peak {
                data.peak = level;
                data.peak_at = time;
            }
        }
    }
    data.intervals.sort_by_key(|value| value.0);
    Ok(data)
}

fn covered(data: &Analysis, start: i128, end: i128, flags: bool) -> bool {
    let mut cursor = start;
    let mut seen = false;
    for &(at, until, packet_flags) in &data.intervals {
        if until <= start {
            continue;
        }
        if at >= end {
            // The next packet closes a small gap across the span boundary.
            // Its samples and flags are outside this judgement.
            if seen && at - cursor <= WINDOW {
                cursor = end;
            }
            break;
        }
        if flags && packet_flags & (DISCONTINUITY | TIMESTAMP_ERROR) != 0 {
            return false;
        }
        if at - cursor > WINDOW {
            return false;
        }
        seen = true;
        cursor = cursor.max(until);
    }
    seen && cursor >= end
}

fn unavailable(code: &'static str, detail: impl Into<String>) -> Vec<Check> {
    vec![Check::new(code, Status::CouldNotJudge, detail)]
}

/// Judge only whether the first Play produced one loud window. Its lazy Open
/// can leave no packets beforehand; flags do not invalidate a heard window.
pub fn first_play(
    recording: &Recording,
    streams_before_stop: &[Value],
    moments: Moments,
) -> Result<Vec<Check>, Error> {
    let mut missing = Vec::new();
    if recording.remote {
        missing.push("recording is from a remote session".to_string());
    }
    if !recording.finished {
        missing.push(format!("recorder did not finish: {:?}", recording.errors));
    }
    let first = streams_before_stop
        .iter()
        .find(|line| line["evt"] == "stream.open");
    if first.and_then(|line| line["f"]["endpointId"].as_str())
        != Some(recording.endpoint_id.as_str())
    {
        missing.push("recorded endpoint does not equal the first stream.open endpointId".into());
    }
    for (index, line) in streams_before_stop.iter().enumerate() {
        if matches!(
            line["evt"].as_str(),
            Some("stream.lost" | "stream.failed" | "stream.openFailed")
        ) {
            missing.push(format!(
                "{} at stream line {} before stopped",
                line["evt"],
                index + 1
            ));
        }
    }
    if !missing.is_empty() {
        return Ok(unavailable("SOUND_FIRST_EVIDENCE", missing.join("; ")));
    }
    let start = counter_ns(moments.playing, recording.frequency)?;
    let end = counter_ns(moments.stopped, recording.frequency)? - start;
    if end <= 0 {
        return Err(Error::data(
            "first Play",
            "ordered playing and stopped notices",
        ));
    }
    let data = analyze(recording, start, Some(end), Some((0, end)))?;
    let heard = data
        .before_stop
        .iter()
        .any(|(&bin, window)| bin * WINDOW >= 0 && bin * WINDOW < end && window.peak >= QUIET);
    let status = if heard {
        Status::Pass
    } else if covered(&data, end - SECOND / 2, end, false) {
        Status::Finding
    } else {
        Status::CouldNotJudge
    };
    Ok(vec![Check::new(
        if status == Status::CouldNotJudge {
            "SOUND_FIRST_EVIDENCE"
        } else {
            "SOUND_FIRST_HEARD"
        },
        status,
        if heard {
            "first Play was heard"
        } else {
            "no loud window; need packets covering the last 500 ms before stopped"
        },
    )])
}

/// Audio stream lines must include its entire lifetime through recording end.
/// Failing prerequisites return missing evidence before acoustic comparisons.
pub fn judge(
    recording: &Recording,
    streams: &[Value],
    moments: Moments,
) -> Result<Vec<Check>, Error> {
    if recording.remote {
        return Ok(unavailable(
            "SOUND_REMOTE",
            "local console recording is missing",
        ));
    }
    if !recording.finished {
        return Ok(unavailable(
            "SOUND_RECORDER_EARLY",
            format!(
                "recorder did not complete its requested interval: {:?}",
                recording.errors
            ),
        ));
    }
    let opens: Vec<_> = streams
        .iter()
        .filter(|line| line["evt"] == "stream.open")
        .collect();
    if opens.len() != 1 {
        return Ok(unavailable(
            "SOUND_STREAM_OPEN",
            format!("expected exactly one stream.open; observed {}", opens.len()),
        ));
    }
    let invalid: Vec<_> = streams
        .iter()
        .filter_map(|line| line["evt"].as_str())
        .filter(|event| {
            matches!(
                *event,
                "stream.lost" | "stream.failed" | "stream.openFailed" | "stream.closed"
            )
        })
        .collect();
    if !invalid.is_empty() {
        return Ok(unavailable(
            "SOUND_STREAM_LIFETIME",
            format!("stream lifetime evidence invalid: {}", invalid.join(", ")),
        ));
    }
    let open = &opens[0]["f"];
    let mut numeric = Vec::new();
    for field in ["bufferFrames", "sampleRateHz", "periodFrames", "channels"] {
        let Some(value) = open[field].as_u64().filter(|value| *value > 0) else {
            return Ok(unavailable(
                "SOUND_STREAM_NUMBER",
                format!("stream.open lacks numeric {field}"),
            ));
        };
        numeric.push(value);
    }
    let (buffer, rate, period) = (numeric[0], numeric[1], numeric[2]);
    let Some(endpoint) = open["endpointId"].as_str() else {
        return Ok(unavailable(
            "SOUND_ENDPOINT",
            "stream.open has no endpointId; device comparison is missing",
        ));
    };
    if endpoint != recording.endpoint_id {
        return Ok(unavailable(
            "SOUND_ENDPOINT",
            "recorded endpoint differs from stream.open endpointId",
        ));
    }
    // Audio's stream_fields and endpoint probes emit these as numbers. A failed
    // probe emits text, which is missing evidence even when the tail uses B/rate.
    for field in [
        "fillTargetFrames",
        "serial",
        "openMs",
        "defaultPeriodHns",
        "minimumPeriodHns",
        "streamLatencyHns",
        "spatialMaxDynamicObjects",
    ] {
        if open[field].as_u64().is_none() {
            return Ok(unavailable(
                "SOUND_STREAM_NUMBER",
                format!("stream.open lacks numeric {field}"),
            ));
        }
    }
    if recording.packets.is_empty() {
        return Ok(unavailable(
            "SOUND_NO_PACKETS",
            "no packets were recorded; silence cannot be established",
        ));
    }
    let press = counter_ns(moments.press, recording.frequency)?;
    let playing = counter_ns(moments.playing, recording.frequency)? - press;
    let stopped = counter_ns(moments.stopped, recording.frequency)? - press;
    if playing < 0 || stopped <= playing {
        return Err(Error::data(
            "sound",
            "ordered press, playing and stopped moments",
        ));
    }
    let limit = (i128::from(buffer) + 512) * SECOND / i128::from(rate) + SECOND / 20;
    let judged_end = stopped + SECOND.max(limit + SECOND / 2);
    let data = analyze(recording, press, Some(stopped), Some((-SECOND, judged_end)))?;
    let end = data
        .intervals
        .iter()
        .map(|value| value.1)
        .max()
        .unwrap_or(0);
    if end < judged_end {
        let mut check = Check::new(
            "SOUND_RECORDING_SHORT",
            Status::CouldNotJudge,
            "recording ends before the judged span",
        );
        check.numbers = json!({"recordingEndNsFromPress":end.to_string(),"spanEndNsFromPress":judged_end.to_string(),"stoppedNsFromPress":stopped.to_string()});
        return Ok(vec![check]);
    }
    if !covered(&data, -SECOND, judged_end, true) {
        let mut check = Check::new(
            "SOUND_COVERAGE",
            Status::CouldNotJudge,
            "judged interval lacks packets, has a hole over 10 ms or carries timestamp/discontinuity flags",
        );
        check.numbers = json!({"spanStartNsFromPress":(-SECOND).to_string(),"spanEndNsFromPress":judged_end.to_string()});
        return Ok(vec![check]);
    }
    if data
        .windows
        .iter()
        .any(|(&bin, value)| (-SECOND..0).contains(&(bin * WINDOW)) && value.peak >= QUIET)
    {
        return Ok(unavailable(
            "SOUND_BEFORE_PLAY",
            "the last second before the press was not quiet",
        ));
    }
    let search = playing - SECOND / 10;
    if data
        .windows
        .iter()
        .any(|(&bin, value)| bin * WINDOW >= 0 && bin * WINDOW < search && value.peak >= QUIET)
    {
        return Ok(unavailable(
            "SOUND_BEFORE_NOTICE",
            "sound between the press and 100 ms before playing is not attributable",
        ));
    }
    let play: Vec<_> = data
        .before_stop
        .iter()
        .filter(|(bin, _)| **bin * WINDOW >= search && **bin * WINDOW < stopped)
        .collect();
    let first = play
        .iter()
        .find(|(_, value)| value.peak >= QUIET)
        .map(|(bin, _)| **bin * WINDOW);
    let last = play
        .iter()
        .rev()
        .find(|(_, value)| value.peak >= QUIET)
        .map(|(bin, _)| (**bin + 1) * WINDOW);
    let mut coverage = Check::new(
        "SOUND_COVERAGE",
        Status::Pass,
        "packets cover the complete judged span",
    );
    coverage.numbers = json!({"spanStartNsFromPress":(-SECOND).to_string(),"spanEndNsFromPress":judged_end.to_string()});
    let mut checks = vec![
        coverage,
        Check::new(
            "SOUND_START",
            if first.is_some_and(|time| time <= playing + SECOND) {
                Status::Pass
            } else {
                Status::Finding
            },
            "first loud window begins at most one second after playing",
        ),
    ];
    if let (Some(first), Some(last)) = (first, last) {
        let gap = (first / WINDOW..last / WINDOW).any(|bin| {
            data.before_stop
                .get(&bin)
                .is_some_and(|value| value.peak < QUIET)
        });
        checks.push(Check::new(
            "SOUND_GAP",
            if gap { Status::Finding } else { Status::Pass },
            "no quiet window between the first and last loud windows",
        ));
        let channel_missing = play.iter().any(|(bin, value)| {
            **bin * WINDOW >= first
                && **bin * WINDOW < last
                && value.peak >= QUIET
                && value.channels.iter().take(2).any(|level| *level < QUIET)
        });
        checks.push(Check::new(
            "SOUND_CHANNELS",
            if channel_missing {
                Status::Finding
            } else {
                Status::Pass
            },
            "each of the first two channels is loud in every loud Play window",
        ));
    }
    checks.push(Check::new(
        "SOUND_END",
        if last.is_some_and(|time| time >= stopped - SECOND / 10) {
            Status::Pass
        } else {
            Status::Finding
        },
        "last loud Play window ends within 100 ms before stopped",
    ));
    let foreign_windows = play
        .iter()
        .filter(|(bin, value)| **bin * WINDOW >= playing && value.peak > FOREIGN)
        .count();
    let play_windows = play
        .iter()
        .filter(|(bin, _)| **bin * WINDOW >= playing)
        .count();
    let search_foreign = play
        .iter()
        .any(|(bin, value)| **bin * WINDOW < playing && value.peak > FOREIGN);
    let tail_foreign = data.foreign_tail;
    let level_status = if foreign_windows * 2 > play_windows && foreign_windows != 0 {
        Status::Finding
    } else if foreign_windows != 0 || tail_foreign || search_foreign {
        Status::CouldNotJudge
    } else {
        Status::Pass
    };
    let mut level = Check::new(
        if level_status == Status::CouldNotJudge {
            "SOUND_FOREIGN"
        } else {
            "SOUND_LEVEL"
        },
        level_status,
        "peak above 2^-4: a majority of Play windows changes level; isolated or tail windows lack attribution",
    );
    level.numbers = json!({"peak": data.peak, "peakNsFromPress": data.peak_at.to_string(), "effects": open["effects"]});
    let tail = data.last_loud_end.map_or(0, |end| (end - stopped).max(0));
    if tail_foreign {
        level.numbers["tailNs"] = json!(tail.to_string());
        level.numbers["limitNs"] = json!(limit.to_string());
    }
    checks.push(level);
    if tail_foreign {
        return Ok(checks);
    }
    let mut check = Check::new(
        "SOUND_TAIL",
        if tail > limit {
            Status::Finding
        } else {
            Status::Pass
        },
        "last loud frame decides the tail, including sound returning after silence",
    );
    check.numbers = json!({"tailNs": tail.to_string(), "limitNs": limit.to_string(), "bufferFrames": buffer, "sampleRateHz": rate, "periodFrames": period});
    checks.push(check);
    Ok(checks)
}
