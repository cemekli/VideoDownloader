//! `render_short` jobs: one short clip made from its source video on this
//! PC (SPEC §7.8 SHO-05…SHO-07, SHO-10, §13.1, §14.1; STATE.md F9.1;
//! ADR-0040).
//!
//! 1. The clip's source file (its original, else a preview) is read with
//!    the fixed input allowlists; the range is cut and the picture placed
//!    as the clip says ([`vv_ffmpeg::short`]), and encoded with this
//!    platform's encoder into the job's staging folder. FFmpeg's
//!    `-progress` gives the time encoded, shown as progress.
//! 2. The file is moved into the active media root as
//!    `shorts/<clip-id>-<key>.mp4`: a new name for each setting, so a file
//!    is never written over; the one it replaces is removed afterwards.
//! 3. The clip row says `ready` with the file's place, size and key.
//!
//! The source is never written to (SHO-07, INV-06). Cancel stops FFmpeg
//! and removes the staging folder; the clip keeps the file it had. Clips
//! that say a job is open when none is (a cancel before the job started, a
//! crash) are put right by [`settle_orphans`] on every scheduler pass.
//! Nothing here uses the network.

use crate::context::{Context, Store};
use crate::download::place;
use crate::proc::{run_streaming, spawn_error_code, StdoutMode};
use crate::storage;
use crate::transcribe::asset_path;
use crate::worker::{Stop, Work};
use std::path::{Path, PathBuf};
use vv_domain::error::ErrorCode;
use vv_ffmpeg::ass;
use vv_ffmpeg::short::{self as ff, Encoder, ShortRender};
use vv_persistence::jobs::{self, JobKind, JobStatus, Lease, NewJob, Progress};
use vv_persistence::library::repo;
use vv_persistence::rusqlite::{Connection, OptionalExtension};
use vv_persistence::shorts::{self, CaptionStyle, Framing, ShortClip, ShortStatus};
use vv_persistence::transcripts;
use vv_process::ManagedCommand;
use vv_ytdlp::outcome::{Exit, Stream};

/// Folder of the clips in a media root.
pub const SHORTS_DIR: &str = "shorts";

fn key_prefix(id: &str) -> String {
    format!("render_short:{id}:")
}

/// Queues a render of the clip as it is now. Refused when its source file
/// is gone (the clip keeps any file it has).
pub fn request(c: &mut Connection, short_id: &str, now: i64) -> Result<jobs::Enqueued, ErrorCode> {
    let s = shorts::get(c, short_id)
        .map_err(|_| ErrorCode::InternalError)?
        .ok_or(ErrorCode::FileMissing)?;
    if s.source_asset_id.is_none() {
        return Err(ErrorCode::FileMissing);
    }
    let mut job = NewJob::new(
        JobKind::RenderShort,
        format!("{}{}", key_prefix(short_id), s.key()),
    );
    job.item_id = s.source_item_id.clone();
    job.payload = serde_json::json!({ "shortId": short_id });
    // An encode that failed fails the same way again; the user asks again.
    job.max_attempts = 1;
    let q = jobs::enqueue(c, &job, now).map_err(|_| ErrorCode::InternalError)?;
    shorts::set_busy(c, short_id, ShortStatus::Queued, now)
        .map_err(|_| ErrorCode::InternalError)?;
    Ok(q)
}

/// The clip's newest render job.
fn last_job(c: &Connection, short_id: &str) -> Option<(String, JobStatus, Option<String>)> {
    c.query_row(
        "SELECT id, status, error_code FROM job WHERE type = 'render_short' \
           AND substr(idempotency_key, 1, length(?1)) = ?1 \
         ORDER BY created_at DESC, rowid DESC LIMIT 1",
        [key_prefix(short_id)],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get(2)?)),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|(id, st, code)| Some((id, JobStatus::parse(&st)?, code)))
}

/// Clips that say a job is open when their newest job ended (cancelled
/// before it started, failed, lost in a crash) get their settled status.
/// Returns the clips changed.
pub fn settle_orphans(c: &Connection, now: i64) -> Vec<String> {
    let mut changed = Vec::new();
    for s in shorts::busy(c).unwrap_or_default() {
        let failed = match last_job(c, &s.id) {
            Some((_, st, _)) if !st.is_terminal() => {
                let want = if matches!(
                    st,
                    JobStatus::Running | JobStatus::Pausing | JobStatus::Canceling
                ) {
                    ShortStatus::Rendering
                } else {
                    ShortStatus::Queued
                };
                if want != s.status {
                    let _ = shorts::set_busy(c, &s.id, want, now);
                    changed.push(s.id.clone());
                }
                continue;
            }
            Some((_, JobStatus::Failed, code)) => {
                Some(code.unwrap_or_else(|| ErrorCode::InternalError.as_str().to_owned()))
            }
            _ => None,
        };
        if shorts::settle(c, &s.id, failed.as_deref(), now).is_ok() {
            changed.push(s.id.clone());
        }
    }
    changed
}

/// The job's staging folder.
pub fn staging_dir(staging: &Path, job_id: &str) -> PathBuf {
    staging.join(format!("short-{job_id}"))
}

/// The ffmpeg setting of a clip.
pub fn render_of(s: &ShortClip, width: u32, height: u32, encoder: Encoder) -> ShortRender {
    ShortRender {
        start_ms: s.start_ms,
        end_ms: s.end_ms,
        src_width: width,
        src_height: height,
        framing: match s.config.framing {
            Framing::Original => ff::Framing::Original,
            Framing::Center => ff::Framing::Center,
            Framing::Blur => ff::Framing::Blur,
            Framing::Manual => ff::Framing::Manual {
                pos_milli: s.config.position.unwrap_or(500),
            },
        },
        encoder,
        captions: false,
    }
}

/// Why a clip's captions can't be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptionError {
    /// The transcript was deleted or belongs to another item.
    TranscriptMissing,
    Db,
}

/// The caption lines of a clip with captions on, in clip time, with the
/// user's corrections (SHO-08; "" hides a line). `None` when captions are
/// off. `w`×`h` is the output size.
pub fn clip_captions(
    c: &Connection,
    s: &ShortClip,
    w: u32,
    h: u32,
) -> Result<Option<(ass::CaptionStyle, Vec<ass::CaptionLine>)>, CaptionError> {
    let Some(cfg) = &s.config.captions else {
        return Ok(None);
    };
    let t = transcripts::get(c, &cfg.transcript_id)
        .map_err(|_| CaptionError::Db)?
        .ok_or(CaptionError::TranscriptMissing)?;
    if s.source_item_id.as_deref() != Some(t.origin.item_id.as_str()) {
        return Err(CaptionError::TranscriptMissing);
    }
    let segs: Vec<ass::Segment> = transcripts::segments(c, &t.id)
        .map_err(|_| CaptionError::Db)?
        .into_iter()
        .filter(|g| g.end_ms > s.start_ms && g.start_ms < s.end_ms)
        .filter_map(|g| {
            let text = s.caption_overrides.get(&g.id).cloned().unwrap_or(g.text);
            (!text.trim().is_empty()).then_some(ass::Segment {
                start_ms: g.start_ms,
                end_ms: g.end_ms,
                text,
            })
        })
        .collect();
    let style = match cfg.style {
        CaptionStyle::Bold => ass::CaptionStyle::Bold,
        CaptionStyle::Box => ass::CaptionStyle::Box,
        CaptionStyle::Yellow => ass::CaptionStyle::Yellow,
    };
    Ok(Some((
        style,
        ass::caption_lines(&segs, s.start_ms, s.end_ms, w, h),
    )))
}

/// Writes the ASS file and the bundled font where ffmpeg runs.
fn write_captions(
    dir: &Path,
    style: ass::CaptionStyle,
    lines: &[ass::CaptionLine],
    w: u32,
    h: u32,
) -> std::io::Result<()> {
    std::fs::write(dir.join(ass::CAPTIONS_FILE), ass::ass(lines, style, w, h))?;
    let fonts = dir.join(ass::FONTS_DIR);
    std::fs::create_dir_all(&fonts)?;
    std::fs::write(fonts.join(ass::FONT_FILE), ass::FONT)
}

pub fn run<S: Store>(cx: &Context<S>, lease: Lease) {
    let short_id = lease
        .job
        .payload
        .get("shortId")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let w = Work::new(cx, lease);
    let job_id = w.id().to_owned();
    let dir = staging_dir(&cx.dirs.staging, &job_id);
    match &short_id {
        Some(id) => render(&w, id, &dir),
        None => {
            w.end_error(ErrorCode::InternalError, Some("the job names no clip"));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    // The clip's status follows how the job ended.
    if let Some(id) = &short_id {
        let now = cx.now();
        cx.store.write(|c| {
            let failed = match jobs::get(c, &job_id) {
                Ok(j) if j.status == JobStatus::Succeeded => return,
                Ok(j) if !j.status.is_terminal() => return,
                Ok(j) if j.status == JobStatus::Failed => Some(
                    j.error_code
                        .unwrap_or_else(|| ErrorCode::InternalError.as_str().to_owned()),
                ),
                _ => None,
            };
            let _ = shorts::settle(c, id, failed.as_deref(), now);
        });
    }
    cx.events.job_changed(&job_id, w.item_id());
}

fn stopped<S: Store>(w: &Work<'_, S>) {
    let s = w.stopped().unwrap_or(Stop::Cancel);
    w.end_stopped(s);
}

fn render<S: Store>(w: &Work<'_, S>, short_id: &str, dir: &Path) {
    let cx = w.cx;
    let Some(ffmpeg) = cx.tools().media.map(|m| m.ffmpeg) else {
        w.end_error(ErrorCode::ToolMissing, None);
        return;
    };
    let found = cx.store.read(|c| {
        let s = shorts::get(c, short_id).ok().flatten()?;
        let asset = s
            .source_asset_id
            .as_deref()
            .and_then(|a| repo::get_media_asset(c, a).ok().flatten());
        let path = asset.as_ref().map(|a| asset_path(c, &a.id));
        Some((s, asset, path))
    });
    let Some((clip, asset, path)) = found else {
        w.end_error(ErrorCode::FileMissing, Some("the clip was deleted"));
        return;
    };
    let (Some(asset), Some(path)) = (asset, path) else {
        w.end_error(ErrorCode::FileMissing, Some("the source video is gone"));
        return;
    };
    let path = match path {
        Ok(p) => p,
        Err(ErrorCode::StorageRootUnavailable) => {
            w.end_error(
                ErrorCode::StorageRootUnavailable,
                Some("the drive is not connected"),
            );
            return;
        }
        Err(code) => {
            w.end_error(code, Some("the source video file is not there"));
            return;
        }
    };
    let (Some(width), Some(height)) = (asset.width, asset.height) else {
        w.end_error(
            ErrorCode::MediaCorrupt,
            Some("the source video has no known picture size"),
        );
        return;
    };
    if shorts::check_range(clip.start_ms, clip.end_ms, asset.duration_ms).is_err() {
        w.end_error(
            ErrorCode::InputRejected,
            Some("the clip is not inside the video"),
        );
        return;
    }
    let key = clip.key();
    let now = cx.now();
    cx.store.write(|c| {
        let _ = shorts::set_busy(c, short_id, ShortStatus::Rendering, now);
    });
    cx.events.job_changed(w.id(), w.item_id());

    let _ = std::fs::remove_dir_all(dir);
    if std::fs::create_dir_all(dir).is_err() {
        w.end_error(ErrorCode::PathNotWritable, None);
        return;
    }
    let out = dir.join("short.mp4");
    let mut spec = render_of(
        &clip,
        width.clamp(0, i64::from(u32::MAX)) as u32,
        height.clamp(0, i64::from(u32::MAX)) as u32,
        Encoder::platform(),
    );
    // Captions (F9.3): an ASS file and the font beside the output; the
    // graph names them by fixed relative names (ffmpeg runs in `dir`).
    let (ow, oh) = ff::output_size(&spec);
    match cx.store.read(|c| clip_captions(c, &clip, ow, oh)) {
        Ok(None) => {}
        Ok(Some((style, lines))) => {
            if write_captions(dir, style, &lines, ow, oh).is_err() {
                w.end_error(ErrorCode::PathNotWritable, None);
                return;
            }
            spec.captions = true;
        }
        Err(CaptionError::TranscriptMissing) => {
            w.end_error(
                ErrorCode::FileMissing,
                Some("the transcript for the captions was deleted"),
            );
            return;
        }
        Err(CaptionError::Db) => {
            w.end_error(
                ErrorCode::InternalError,
                Some("the captions could not be read"),
            );
            return;
        }
    }
    let Ok(args) = ff::short_args(&path, &out, &spec) else {
        w.end_error(
            ErrorCode::InternalError,
            Some("the clip could not be set up"),
        );
        return;
    };
    let total = clip.end_ms - clip.start_ms;
    let progress = |done: i64| Progress {
        phase: Some("encode".into()),
        units_done: Some(done.clamp(0, total)),
        units_total: Some(total),
        ..Progress::default()
    };
    w.progress(&progress(0), true);
    let mut cmd = ManagedCommand::new(&ffmpeg);
    cmd.args(&args).current_dir(dir).low_priority();
    let mut err_tail = String::new();
    let r = run_streaming(
        cmd,
        StdoutMode::Lines,
        None,
        |s: Stream, line: &str| match s {
            Stream::Stdout => {
                if let Some(ms) = ff::parse_progress(line) {
                    w.progress(&progress(ms), false);
                }
            }
            Stream::Stderr => {
                if err_tail.len() < 4096 {
                    err_tail.push_str(line);
                    err_tail.push('\n');
                }
            }
        },
        || w.should_stop(),
    );
    let ok = match r {
        Err(e) => {
            w.end_error(spawn_error_code(&e), None);
            return;
        }
        Ok(s) if s.stopped => {
            stopped(w);
            return;
        }
        Ok(s) => s.exit == Exit::Code(0),
    };
    let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    if !ok || size == 0 {
        let (code, msg) = classify_failure(&err_tail);
        w.end_error(code, Some(msg));
        return;
    }
    if w.should_stop() {
        stopped(w);
        return;
    }

    // 2. Into the media root.
    let root = cx
        .store
        .write(|c| storage::active_media_root(c, cx.clock.as_ref(), &cx.dirs));
    let root = match root {
        Ok(r) => r,
        Err(code) => {
            w.end_error(code, Some("the media folder can't be reached"));
            return;
        }
    };
    let tag: String = key.chars().take(12).collect();
    let name = format!("{short_id}-{tag}.mp4");
    let rel = format!("{SHORTS_DIR}/{name}");
    let dest = Path::new(&root.path).join(SHORTS_DIR).join(&name);
    if let Err(e) = std::fs::create_dir_all(dest.parent().unwrap_or(Path::new(&root.path))) {
        w.end_error(
            storage::io_code(&e),
            Some("the shorts folder can't be made"),
        );
        return;
    }
    if let Err(code) = place(&out, &dest, None) {
        w.end_error(code, Some("the clip can't be moved into the media folder"));
        return;
    }

    // 3. The clip is ready; the file it replaces goes.
    let now = cx.now();
    let (id, g) = (w.id().to_owned(), w.generation());
    let done = cx.store.write(|c| -> Result<Option<(String, String)>, ()> {
        let _ = jobs::report_progress(c, &id, g, &progress(total), now);
        jobs::succeed(c, &id, g, now).map_err(|_| ())?;
        shorts::finish(c, short_id, &root.id, &rel, size as i64, &key, now).map_err(|_| ())
    });
    match done {
        Ok(old) => {
            if let Some((root_id, old_ref)) = old {
                cx.store.read(|c| remove_output(c, &root_id, &old_ref));
            }
        }
        Err(()) => {
            // Lost the lease or cancelled at the last moment: the new file
            // belongs to no clip.
            let _ = std::fs::remove_file(&dest);
            if w.stopped().is_none() {
                w.end_stopped(Stop::Cancel);
            }
        }
    }
}

/// What went wrong in an FFmpeg run that did not write a clip.
pub fn classify_failure(stderr: &str) -> (ErrorCode, &'static str) {
    let s = stderr.to_ascii_lowercase();
    if s.contains("unknown encoder")
        || s.contains("encoder not found")
        || s.contains("h264_mf")
        || s.contains("aac_mf")
        || s.contains("mft")
    {
        (
            ErrorCode::CodecUnsupported,
            "this PC has no H.264 encoder FFmpeg can use (Windows N needs the Media Feature Pack)",
        )
    } else if s.contains("no space left") || s.contains("disk full") {
        (ErrorCode::DiskFull, "the disk is full")
    } else {
        (
            ErrorCode::MediaCorrupt,
            "FFmpeg could not make the clip from this video",
        )
    }
}

/// Removes a clip file the clip no longer points at. Only inside its root's
/// `shorts` folder.
pub fn remove_output(c: &Connection, root_id: &str, output_ref: &str) {
    let Some(root) = repo::get_storage_root(c, root_id).ok().flatten() else {
        return;
    };
    let base = Path::new(&root.path).join(SHORTS_DIR);
    let Some(name) = output_ref.strip_prefix(&format!("{SHORTS_DIR}/")) else {
        return;
    };
    if name.contains(['/', '\\']) || name.starts_with('.') {
        return;
    }
    let _ = std::fs::remove_file(base.join(name));
}

/// Where a clip's file is now, if it has one and its root is reachable.
pub fn output_path(c: &Connection, s: &ShortClip) -> Option<PathBuf> {
    let root = repo::get_storage_root(c, s.output_storage_root_id.as_deref()?)
        .ok()
        .flatten()?;
    let name = s
        .output_ref
        .as_deref()?
        .strip_prefix(&format!("{SHORTS_DIR}/"))?;
    // Only a plain file name inside `shorts/`: never a path out of it.
    if name.is_empty() || name.contains(['/', '\\', ':']) || name.starts_with('.') {
        return None;
    }
    let p = Path::new(&root.path).join(SHORTS_DIR).join(name);
    p.is_file().then_some(p)
}
