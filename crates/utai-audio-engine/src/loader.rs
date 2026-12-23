// SPDX-License-Identifier: GPL-3.0-or-later
//! Ordered loader queue and project-local decoded-file cache.
use crate::{
    export,
    project::{self, Clip, Project, Track},
    runtime::{Input, app_error, log_held, write_log},
    unwind,
};
use serde_json::json;
use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant, SystemTime},
};
use utai_audio_decode::{DecodeError, Decoded};
use utai_errors::ErrorCode;
use utai_ipc::Id;
use utai_log::{Level, Logger};
use utai_protocol::types::{ErrorObject, LoadProject};
/// How long loads do not wait for held sources after one that waited in vain. Core sends the whole project after each
/// recorded group of edits, so a source that stays held, or that may not be read, would cost each group a second, and
/// the loads would queue.
const NO_WAIT: Duration = Duration::from_secs(5);
#[derive(Hash, PartialEq, Eq)]
struct Key {
    path: PathBuf,
    size: u64,
    modified: SystemTime,
}
type Cache = HashMap<Key, Arc<Decoded>>;
pub enum Work {
    Load {
        session: u64,
        id: Id,
        load: LoadProject,
    },
    Export {
        task: String,
        serial: u64,
        revision: u64,
    },
    Stop,
}
pub enum LoadFailure {
    InvalidRate(Box<ErrorObject>),
    Application(Box<ErrorObject>),
}
pub struct Loaded {
    pub project: Arc<Project>,
    pub decoded_files: usize,
}
pub fn spawn(
    receive: mpsc::Receiver<Work>,
    send: mpsc::SyncSender<Input>,
    log: Arc<Logger>,
) -> std::io::Result<thread::JoinHandle<()>> {
    thread::Builder::new()
        .name("audio loader".into())
        .spawn(move || {
            unwind::outer(|| {
                let mut cache = Cache::new();
                let mut waited_in_vain = None;
                // What the last load gave; none before the first.
                let mut last: Option<Result<Arc<Project>, Box<ErrorObject>>> = None;
                while let Ok(work) = receive.recv() {
                    match work {
                        Work::Load { session, id, load } => {
                            let result = if !(8000..=384000).contains(&load.sample_rate_hz) {
                                Err(LoadFailure::InvalidRate(Box::new(utai_ipc::malformed(
                                    "audio",
                                    "sampleRateHz must be 8000 through 384000",
                                ))))
                            } else {
                                load_caught(|| {
                                    prepare(&load, &mut cache, &mut waited_in_vain, &log)
                                })
                                .map_err(LoadFailure::Application)
                            };
                            last = Some(match &result {
                                Ok(loaded) => Ok(loaded.project.clone()),
                                Err(
                                    LoadFailure::InvalidRate(error)
                                    | LoadFailure::Application(error),
                                ) => Err(error.clone()),
                            });
                            if send
                                .send(Input::Loaded {
                                    session,
                                    id,
                                    result,
                                })
                                .is_err()
                            {
                                break;
                            }
                        }
                        Work::Export {
                            task,
                            serial,
                            revision,
                        } => {
                            // Never another project: its file would lack the last edits without a word.
                            let project = match &last {
                                Some(Err(error)) => Err(error.clone()),
                                Some(Ok(project)) if project.revision == revision => {
                                    Ok(project.clone())
                                }
                                _ => Err(Box::new(export::no_project(revision))),
                            };
                            if send
                                .send(Input::Snapshot {
                                    task,
                                    serial,
                                    project,
                                })
                                .is_err()
                            {
                                break;
                            }
                        }
                        Work::Stop => break,
                    }
                }
            })
        })
}
pub fn decode_caught<T>(
    path: &str,
    clip: &str,
    work: impl FnOnce() -> Result<T, Box<ErrorObject>>,
) -> Result<T, Box<ErrorObject>> {
    unwind::caught(work).unwrap_or_else(|_| {
        Err(Box::new(app_error(
            ErrorCode::DecodeCorrupt,
            json!({"path":path}),
            &format!("Clip {clip} at {path}: source preparation panicked."),
        )))
    })
}
/// Covers the track and project assembly around the per-clip catches, which name no clip.
pub fn load_caught<T>(
    work: impl FnOnce() -> Result<T, Box<ErrorObject>>,
) -> Result<T, Box<ErrorObject>> {
    unwind::caught(work).unwrap_or_else(|_| {
        Err(Box::new(app_error(
            ErrorCode::DecodeCorrupt,
            json!({"path":""}),
            "Load preparation panicked outside a clip.",
        )))
    })
}
fn prepare(
    load: &LoadProject,
    cache: &mut Cache,
    waited_in_vain: &mut Option<Instant>,
    log: &Logger,
) -> Result<Loaded, Box<ErrorObject>> {
    // For all held sources of the project together: a scanner that holds many must not add up to a long load.
    let mut patience = if waited_in_vain.is_some_and(|at| at.elapsed() < NO_WAIT) {
        Duration::ZERO
    } else {
        utai_storage::PATIENCE
    };
    let mut retained = Cache::new();
    let mut decoded_files = 0;
    let mut tracks = Vec::new();
    for track in &load.graph.tracks {
        let mut clips = Vec::new();
        for clip in &track.clips {
            decode_caught(&clip.source_path, &clip.clip_id, || {
                let path = &clip.source_path;
                let detail = |why: &str| format!("Clip {} at {}: {why}", clip.clip_id, path);
                let read_error = |e: std::io::Error| {
                    Box::new(app_error(
                        ErrorCode::StorageCannotRead,
                        json!({"path":path,"os_error":e.raw_os_error().unwrap_or(0)}),
                        &detail("source cannot be read"),
                    ))
                };
                let (opened, waited) =
                    utai_storage::retry(Instant::now() + patience, || fs::File::open(path));
                patience = patience.saturating_sub(waited.map_or_default(|w| w.time));
                log_held(log, path, waited, opened.is_ok());
                if waited.is_some() && opened.is_err() {
                    *waited_in_vain = Some(Instant::now());
                }
                if let Err(error) = &opened
                    && error.raw_os_error() == Some(2)
                {
                    // Security software that removes a file, or hides it for a while, looks like this.
                    write_log(
                        log,
                        Level::Warn,
                        "storage.missing",
                        json!({"path":path,"os_error":2}),
                        None,
                    );
                }
                let file = opened.map_err(read_error)?;
                let canonical = fs::canonicalize(path)
                    .or_else(|_| std::path::absolute(path))
                    .map_err(read_error)?;
                let metadata = file.metadata().map_err(read_error)?;
                let key = Key {
                    path: canonical,
                    size: metadata.len(),
                    modified: metadata.modified().map_err(read_error)?,
                };
                let decoded = if let Some(decoded) = retained.get(&key).or_else(|| cache.get(&key))
                {
                    decoded.clone()
                } else {
                    let decoded = match utai_audio_decode::decode(file) {
                        Err(error) => {
                            let (code, params) = match error {
                                DecodeError::CannotRead { os_error } => (
                                    ErrorCode::StorageCannotRead,
                                    json!({"path":path,"os_error":os_error}),
                                ),
                                DecodeError::Damaged => {
                                    (ErrorCode::DecodeCorrupt, json!({"path":path}))
                                }
                                DecodeError::NotSupported => {
                                    (ErrorCode::DecodeUnsupportedFormat, json!({"path":path}))
                                }
                            };
                            return Err(Box::new(app_error(
                                code,
                                params,
                                &detail("source decoding failed"),
                            )));
                        }
                        Ok(decoded) => Arc::new(decoded),
                    };
                    decoded_files += 1;
                    decoded
                };
                if decoded.sample_rate != load.sample_rate_hz {
                    return Err(Box::new(app_error(
                        ErrorCode::DecodeRateMismatch,
                        json!({"path":path,"file_rate_hz":decoded.sample_rate,"project_rate_hz":load.sample_rate_hz}),
                        &detail("source rate differs from project rate"),
                    )));
                }
                let end = clip.source_start_frame.checked_add(clip.length_frames);
                if clip.source_start_frame < 0
                    || clip.length_frames < 0
                    || end.is_none_or(|v| v as u64 > decoded.frames)
                    || clip
                        .timeline_start_frame
                        .checked_add(clip.length_frames)
                        .is_none()
                {
                    return Err(Box::new(app_error(
                        ErrorCode::AudioClipBeyondSource,
                        json!({"path":path,"source_frames":decoded.frames}),
                        &detail("clip lies beyond its source"),
                    )));
                }
                retained.insert(key, decoded.clone());
                clips.push(Clip {
                    id: clip.clip_id.clone(),
                    source: decoded,
                    source_start: clip.source_start_frame,
                    start: clip.timeline_start_frame,
                    length: clip.length_frames,
                    gain: project::gain(clip.gain_db),
                    fade_in: clip.fade_in_frames,
                    fade_out: clip.fade_out_frames,
                });
                Ok(())
            })?;
        }
        tracks.push(Track {
            id: track.track_id.clone(),
            gain: project::gain(track.gain_db),
            pan: project::pan(track.pan),
            mute: track.mute,
            clips,
        });
    }
    let project = Arc::new(Project {
        revision: load.revision,
        sample_rate: load.sample_rate_hz,
        tracks,
    });
    // Last, so that a refused load, including a caught panic, leaves the cache as it was.
    *cache = retained;
    Ok(Loaded {
        project,
        decoded_files,
    })
}
