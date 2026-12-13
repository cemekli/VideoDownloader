//! `download` jobs: guarded yt-dlp download, merge, verification and the
//! move from staging to the media root (STATE.md F3.6; SPEC DL-03…DL-08,
//! §13.2–§13.4, §14.2, §14.3; AC-08, AC-09, AC-10, AC-12; ADR-0021).
//!
//! §14.3 in order:
//!
//! 1. Target root reachable and writable, enough free space for the known
//!    size (twice that when parts are merged), quota not exceeded
//!    (`DISK_FULL`, `QUOTA_EXCEEDED`, `PATH_NOT_WRITABLE` block the job;
//!    the bookmark is untouched and nothing is deleted).
//! 2. yt-dlp writes into `staging/<job-id>/` only. That folder is kept
//!    between attempts, so a retry or a resume continues the `.part` file.
//! 3. Merging (yt-dlp's FFmpeg merger, local files only) reports the
//!    `merge` phase; nothing is shown as done before verification.
//! 4. The file yt-dlp reported must be inside the staging folder; it is
//!    probed with the restricted ffprobe (a container with streams), sized
//!    and hashed (SHA-256).
//! 5. It is renamed to `<root>/media/<item-id>/<asset-id>.<ext>` (copy,
//!    verify, delete when the volume differs). The final reference is saved
//!    as the job's checkpoint first, so a crash between the move and the
//!    commit is finished on the next attempt instead of downloading again.
//! 6. The `MediaAsset` is published with the job's success in one
//!    transaction, only by the current generation (§13.2).

use crate::context::{Context, Store};
use crate::formats::{self, PresetId};
use crate::storage;
use crate::worker::{Stop, Work};
use crate::ytdlp::{self, Mode, RunResult};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::result::Result;
use std::sync::atomic::AtomicBool;
use vv_domain::error::ErrorCode;
use vv_persistence::auth::Operation;
use vv_persistence::jobs::{self, JobKind, Lease, NewJob, Progress};
use vv_persistence::library::repo::{self, MediaAsset};
use vv_persistence::library::*;
use vv_persistence::rusqlite::{params, Connection};
use vv_ytdlp::progress::{DownloadStatus, PostprocessStatus, ProgressEvent};

pub const DOWNLOAD_CONFIG_VERSION: u32 = 1;
/// Checkpoint prefix: the final file was placed but not yet published.
const PLACED: &str = "placed:";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadPayload {
    pub v: u32,
    pub preset: PresetId,
}

/// Queues a download of `item_id` with `preset`. One open download per item
/// and preset; a different preset is a different job.
pub fn enqueue(
    c: &mut Connection,
    item_id: &str,
    preset: PresetId,
    now: i64,
) -> jobs::Result<jobs::Enqueued> {
    let mut job = NewJob::new(
        JobKind::Download,
        format!(
            "download:{item_id}:{}:v{DOWNLOAD_CONFIG_VERSION}",
            preset.as_str()
        ),
    );
    job.item_id = Some(item_id.to_owned());
    job.payload = serde_json::to_value(DownloadPayload { v: 1, preset })
        .unwrap_or_else(|_| serde_json::json!({}));
    jobs::enqueue(c, &job, now)
}

/// The staging folder of a job. Ours alone: never shown, never imported.
pub fn staging_dir(staging: &Path, job_id: &str) -> PathBuf {
    staging.join(job_id)
}

/// Bytes left behind in a job's staging folder (shown in Downloads as
/// "partial file"; removed only by the user, §13.3).
pub fn partial_bytes(staging: &Path, job_id: &str) -> u64 {
    storage::dir_size(&staging_dir(staging, job_id))
}

/// Maps yt-dlp progress to §13.4 progress. Separate video and audio come as
/// two download runs: they are `download` part 1 and 2, never one invented
/// percentage.
struct Tracker {
    merge: bool,
    part: i64,
    finished_parts: i64,
}

impl Tracker {
    fn map(&mut self, ev: &ProgressEvent) -> (Progress, bool) {
        match ev {
            ProgressEvent::Download(d) => {
                let mut force = false;
                if d.status == DownloadStatus::Finished {
                    self.finished_parts += 1;
                    force = true;
                } else if self.part <= self.finished_parts {
                    self.part = self.finished_parts + 1;
                    force = true;
                }
                let phase = if self.merge {
                    if self.part <= 1 {
                        "download_video"
                    } else {
                        "download_audio"
                    }
                } else {
                    "download"
                };
                (
                    Progress {
                        phase: Some(phase.into()),
                        bytes_done: Some(d.bytes_done as i64),
                        bytes_total: d.bytes_total.map(|b| b as i64),
                        bytes_estimate: d
                            .bytes_total
                            .is_none()
                            .then_some(d.bytes_total_estimate)
                            .flatten()
                            .map(|b| b as i64),
                        units_done: d.units_done.map(|u| u as i64),
                        units_total: d.units_total.map(|u| u as i64),
                        // Only while bytes still flow: a finished part has
                        // no speed or time left.
                        speed_bps: (d.status != DownloadStatus::Finished)
                            .then_some(d.speed_bytes_per_second)
                            .flatten()
                            .filter(|s| s.is_finite() && *s >= 0.0)
                            .map(|s| s.round() as i64),
                        eta_seconds: (d.status != DownloadStatus::Finished)
                            .then_some(d.eta_seconds)
                            .flatten()
                            .map(|e| e.min(i64::MAX as u64) as i64),
                    },
                    force,
                )
            }
            ProgressEvent::Postprocess {
                postprocessor,
                status,
            } => {
                let phase = if postprocessor.starts_with("Merger") {
                    "merge"
                } else {
                    "postprocess"
                };
                (
                    Progress {
                        phase: Some(phase.into()),
                        ..Default::default()
                    },
                    *status != PostprocessStatus::Processing,
                )
            }
        }
    }
}

fn phase(w: &Work<'_, impl Store>, name: &str) {
    w.progress(
        &Progress {
            phase: Some(name.into()),
            ..Default::default()
        },
        true,
    );
}

pub fn run<S: Store>(cx: &Context<S>, lease: Lease) {
    let w = Work::new(cx, lease);
    let Some(item_id) = w.item_id().map(str::to_owned) else {
        w.end_error(ErrorCode::InternalError, Some("download job without item"));
        return;
    };
    let payload: Option<DownloadPayload> = serde_json::from_value(w.lease.job.payload.clone()).ok();
    let Some(payload) = payload else {
        w.end_error(ErrorCode::InputRejected, None);
        return;
    };
    let Some(item) = cx
        .store
        .read(|c| repo::get_item(c, &item_id).ok().flatten())
    else {
        return;
    };
    let tools = cx.tools();
    let (Some(yt), Some(media)) = (tools.ytdlp.clone(), tools.media.clone()) else {
        let code = tools
            .report
            .ready_for_downloads()
            .err()
            .unwrap_or(ErrorCode::ToolMissing);
        w.end_error(code, None);
        return;
    };
    // A file placed by an attempt that crashed before its commit (§13.2).
    if let Some(cp) = w.lease.job.checkpoint_ref.clone() {
        if let Some(rest) = cp.strip_prefix(PLACED) {
            if let Some((root_id, placed)) = rest.split_once('/') {
                // `<ref>#<size>:<sha256>` since REVIEW_ASTRA B6; older
                // checkpoints carry the reference alone.
                let (storage_ref, expect) = match placed.split_once('#') {
                    Some((r, e)) => (r, e.split_once(':')),
                    None => (placed, None),
                };
                let expect = expect.and_then(|(n, h)| Some((n.parse::<i64>().ok()?, h)));
                if let Some(done) = adopt_placed(&w, &media, &item.id, root_id, storage_ref, expect)
                {
                    if done {
                        return;
                    }
                }
            }
        }
    }
    let Some(url) = item.canonical_url.clone() else {
        w.end_error(ErrorCode::InvalidUrl, None);
        return;
    };
    if let Err(code) = ytdlp::precheck(&cx.policy, &url) {
        w.end_error(code, None);
        return;
    }
    if cx.store.read(|c| crate::metadata::is_live(c, &item.id)) {
        w.end_error(ErrorCode::InputRejected, None);
        return;
    }
    let stored = cx
        .store
        .read(|c| crate::metadata::stored_formats(c, &item.id));
    let (preset, plan) = formats::preset(stored.as_deref().unwrap_or(&[]), payload.preset);
    let Some(plan) = plan else {
        w.end_error(ErrorCode::InputRejected, None);
        return;
    };

    phase(&w, "prepare");
    let root = match cx
        .store
        .write(|c| storage::active_media_root(c, cx.clock.as_ref(), &cx.dirs))
    {
        Ok(r) => r,
        Err(code) => {
            // Which folder, so "can't be found" names the drive to connect
            // or unlock (e.g. a BitLocker drive that is still locked).
            let detail = cx.store.read(|c| media_root_detail(c, &cx.dirs));
            w.end_error(code, detail.as_deref());
            return;
        }
    };
    let estimate = preset.size_bytes.or(preset.size_estimate_bytes);
    let check = cx.store.read(|c| {
        storage::check_space(
            c,
            &cx.dirs,
            Path::new(&root.path),
            estimate,
            preset.needs_merge,
        )
    });
    if let Err(code) = check {
        w.end_error(code, None);
        return;
    }

    let dir = staging_dir(&cx.dirs.staging, w.id());
    if std::fs::create_dir_all(&dir).is_err() {
        w.end_error(ErrorCode::PathNotWritable, None);
        return;
    }
    let mut tracker = Tracker {
        merge: preset.needs_merge,
        part: 0,
        finished_parts: 0,
    };
    let exec = |attempt: &crate::auth::Attempt, tracker: &mut Tracker| {
        let prepared = match attempt.prepare(cx) {
            Ok(p) => p,
            Err(code) => {
                return ytdlp::Run {
                    result: RunResult::Failed {
                        code,
                        message: None,
                    },
                    stdout: Vec::new(),
                    files: Vec::new(),
                    connections: Vec::new(),
                }
            }
        };
        ytdlp::run_as(
            &yt,
            cx.run_policy(),
            &url,
            &Mode::Download {
                dir: dir.clone(),
                selector: plan.selector.clone(),
                merge_format: plan.merge_format.clone(),
            },
            &prepared.args,
            None,
            |ev| {
                let (p, force) = tracker.map(ev);
                w.progress(&p, force);
            },
            || w.should_stop(),
        )
    };
    let op = Operation::Download;
    let mut attempt = crate::auth::first(cx, &item, op);
    let mut run = exec(&attempt, &mut tracker);
    let refusal = match &run.result {
        RunResult::Failed { code, .. } if crate::auth::refused(*code) => Some(*code),
        _ => None,
    };
    if let (None, Some(code)) = (&attempt.profile, refusal) {
        if let Some(a) = crate::auth::after_refusal(cx, &item, op, code) {
            attempt = a;
            run = exec(&attempt, &mut tracker);
        }
    }
    match run.result {
        RunResult::Succeeded => {}
        RunResult::Canceled => {
            w.end_stopped(w.stopped().unwrap_or(Stop::Cancel));
            return;
        }
        RunResult::Failed { code, message } => {
            let now = cx.now();
            cx.store
                .write(|c| crate::auth::after_failure(c, &item.id, &attempt, code, now));
            w.end_error(code, message.as_deref());
            return;
        }
    }
    let Some(file) = run.files.last().cloned() else {
        w.end_error(ErrorCode::ExtractorFailed, Some("no output file reported"));
        return;
    };
    if !ytdlp::inside(&dir, &file) {
        w.end_error(ErrorCode::InternalError, Some("output outside staging"));
        return;
    }
    if w.should_stop() {
        w.end_stopped(w.stopped().unwrap_or(Stop::Cancel));
        return;
    }
    phase(&w, "verify");
    let asset = match verify(&media, &item.id, &root.id, &file) {
        Ok(a) => a,
        Err(code) => {
            w.end_error(code, None);
            return;
        }
    };
    phase(&w, "finalize");
    let target = vv_import::fsutil::resolve_ref(Path::new(&root.path), &asset.storage_ref);
    // What the placed file must be, so a copy cut short is never adopted
    // as the download (REVIEW_ASTRA B6).
    let cp = format!(
        "{PLACED}{}/{}#{}:{}",
        root.id,
        asset.storage_ref,
        asset.size_bytes.unwrap_or(-1),
        asset.content_hash.as_deref().unwrap_or("")
    );
    let now = cx.now();
    if cx
        .store
        .write(|c| jobs::set_checkpoint(c, w.id(), w.generation(), Some(&cp), now))
        .is_err()
    {
        return; // Lost the lease: the new holder decides.
    }
    if let Err((code, detail)) = place_detailed(&file, &target, asset.content_hash.as_deref()) {
        w.end_error(code, Some(&vv_ytdlp::redact::redact(&detail)));
        return;
    }
    if publish(&w, &asset, &attempt) {
        let _ = std::fs::remove_dir_all(&dir);
        thumbnail_after(cx, &media);
    } else {
        // Not published (cancelled at the last moment, or the lease is
        // gone): the placed file belongs to no asset, so it goes.
        let _ = std::fs::remove_file(&target);
    }
}

/// Probes, sizes and hashes the staged file and describes the asset that
/// will be published. The file is not moved yet.
fn verify(
    media: &vv_import::MediaTools,
    item_id: &str,
    root_id: &str,
    file: &Path,
) -> Result<MediaAsset, ErrorCode> {
    let probed = media.probe(file).map_err(|e| e.code())?;
    if probed.video.is_none() && probed.audio.is_none() {
        return Err(ErrorCode::MediaCorrupt);
    }
    let size = std::fs::metadata(file)
        .map_err(|_| ErrorCode::FileMissing)?
        .len();
    if size == 0 {
        return Err(ErrorCode::MediaCorrupt);
    }
    let hash = vv_import::import::sha256(file, &AtomicBool::new(false))
        .map_err(|_| ErrorCode::FileMissing)?;
    let ext = file
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| e.len() <= 8 && e.bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or("bin")
        .to_ascii_lowercase();
    let kind = if probed.video.is_some() {
        MediaKind::Video
    } else {
        MediaKind::Audio
    };
    let mut a = MediaAsset::new(
        item_id,
        AssetRole::Original,
        kind,
        StorageKind::Managed,
        root_id,
        "",
        0,
    );
    a.storage_ref = format!("media/{item_id}/{}.{ext}", a.id);
    vv_import::import::describe(&mut a, &probed, file);
    a.size_bytes = Some(size as i64);
    a.hash_algorithm = hash.as_ref().map(|_| "sha256".to_owned());
    a.content_hash = hash;
    a.acquisition_status = AcquisitionStatus::Ready;
    a.integrity_state = IntegrityState::Verified;
    Ok(a)
}

/// The media folder new downloads go to, for an error message.
fn media_root_detail(c: &Connection, dirs: &crate::context::Dirs) -> Option<String> {
    let s = vv_persistence::settings::get(c).ok()?;
    let path = match s.active_download_root_id {
        Some(id) => repo::get_storage_root(c, &id).ok().flatten()?.path,
        None => dirs.default_media.to_string_lossy().into_owned(),
    };
    Some(vv_ytdlp::redact::redact(&format!(
        "Media folder not reachable: {path}"
    )))
}

/// Moves the verified file into place: rename on the same volume, else copy,
/// check size and hash, then remove the staged copy. Replaces a file
/// already at `to` (a clip rendered again, F9.1).
pub fn place(from: &Path, to: &Path, hash: Option<&str>) -> Result<(), ErrorCode> {
    place_inner(from, to, hash, true).map_err(|(code, _)| code)
}

/// [`place`] that never replaces a file already at `to`: the media folder
/// may hold a file this job did not write (REVIEW_ASTRA B2).
pub fn place_new(from: &Path, to: &Path, hash: Option<&str>) -> Result<(), ErrorCode> {
    place_inner(from, to, hash, false).map_err(|(code, _)| code)
}

/// [`place_new`] with what went wrong, in words, for the job's error detail.
pub fn place_detailed(
    from: &Path,
    to: &Path,
    hash: Option<&str>,
) -> Result<(), (ErrorCode, String)> {
    place_inner(from, to, hash, false)
}

/// The name a copy to another drive is written under until it verifies, so
/// a file under the final name is always whole (REVIEW_ASTRA B6).
pub fn part_path(to: &Path) -> PathBuf {
    let name = to
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    to.with_file_name(format!(".{name}.part"))
}

fn place_inner(
    from: &Path,
    to: &Path,
    hash: Option<&str>,
    replace: bool,
) -> Result<(), (ErrorCode, String)> {
    let io = |what: &str, p: &Path, e: &std::io::Error| {
        (storage::io_code(e), format!("{what} {}: {e}", p.display()))
    };
    let taken = |p: &Path| {
        (
            ErrorCode::PathNotWritable,
            format!("A different file is already at {}", p.display()),
        )
    };
    if !replace && std::fs::symlink_metadata(to).is_ok() {
        return Err(taken(to));
    }
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| io("Can't create folder", dir, &e))?;
    }
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    // Another drive: copy under a temporary name, check it, then rename.
    let part = part_path(to);
    let _ = std::fs::remove_file(&part);
    std::fs::copy(from, &part).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        io("Can't copy the file to", to, &e)
    })?;
    let ok_size = std::fs::metadata(from).map(|m| m.len()).ok()
        == std::fs::metadata(&part).map(|m| m.len()).ok();
    let ok_hash = match hash {
        None => true,
        Some(h) => {
            vv_import::import::sha256(&part, &AtomicBool::new(false))
                .ok()
                .flatten()
                .as_deref()
                == Some(h)
        }
    };
    if !(ok_size && ok_hash) {
        let _ = std::fs::remove_file(&part);
        return Err((
            ErrorCode::MediaCorrupt,
            "The copy in the media folder didn't match the downloaded file".to_owned(),
        ));
    }
    if !replace && std::fs::symlink_metadata(to).is_ok() {
        let _ = std::fs::remove_file(&part);
        return Err(taken(to));
    }
    std::fs::rename(&part, to).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        io("Can't move the file to", to, &e)
    })?;
    let _ = std::fs::remove_file(from);
    Ok(())
}

fn publish<S: Store>(w: &Work<'_, S>, asset: &MediaAsset, attempt: &crate::auth::Attempt) -> bool {
    let cx = w.cx;
    let now = cx.now();
    let mut a = asset.clone();
    a.created_at = now;
    a.acquired_at = Some(now);
    let (id, g) = (w.id().to_owned(), w.generation());
    let item_id = a.library_item_id.clone();
    let r = cx.store.write(|c| {
        jobs::succeed_with(c, &id, g, now, |tx| {
            repo::insert_media_asset(tx, &a).map_err(|_| jobs::JobError::Invalid("media asset"))?;
            tx.execute(
                "UPDATE library_item SET duration_ms = coalesce(duration_ms, ?2), revision = revision + 1, updated_at = ?3 WHERE id = ?1",
                params![item_id, a.duration_ms, now],
            )?;
            tx.execute(
                "UPDATE job SET checkpoint_ref = NULL WHERE id = ?1",
                params![id],
            )?;
            crate::auth::on_success(tx, &item_id, attempt, now);
            Ok(())
        })
    });
    cx.events.job_changed(&id, Some(&item_id));
    cx.events.item_changed(&item_id);
    r.is_ok()
}

/// A file an earlier attempt placed but never published. If it is still
/// there and still verifies (and, when the checkpoint says, has the size
/// and SHA-256 the download had), publish it; otherwise forget it and
/// download again. `Some(true)` when the job is finished.
fn adopt_placed<S: Store>(
    w: &Work<'_, S>,
    media: &vv_import::MediaTools,
    item_id: &str,
    root_id: &str,
    storage_ref: &str,
    expect: Option<(i64, &str)>,
) -> Option<bool> {
    let cx = w.cx;
    let root = cx
        .store
        .read(|c| repo::get_storage_root(c, root_id).ok().flatten())?;
    let path = vv_import::fsutil::resolve_ref(Path::new(&root.path), storage_ref);
    // A copy to another drive that was cut short.
    let _ = std::fs::remove_file(part_path(&path));
    let already = cx
        .store
        .read(|c| repo::asset_at(c, root_id, storage_ref).ok().flatten());
    if already.is_some() || !path.is_file() {
        return Some(false);
    }
    phase(w, "verify");
    let Ok(mut asset) = verify(media, item_id, root_id, &path) else {
        return Some(false);
    };
    if let Some((size, hash)) = expect {
        if asset.size_bytes != Some(size) || asset.content_hash.as_deref() != Some(hash) {
            // Not the file that was downloaded: it belongs to no asset, and
            // the staged download stays for the next attempt.
            let _ = std::fs::remove_file(&path);
            return Some(false);
        }
    }
    // Keep the asset id the file is named after.
    if let Some(id) = Path::new(storage_ref).file_stem().and_then(|s| s.to_str()) {
        asset.id = id.to_owned();
    }
    asset.storage_ref = storage_ref.to_owned();
    if publish(w, &asset, &crate::auth::Attempt::anonymous()) {
        let _ = std::fs::remove_dir_all(staging_dir(&cx.dirs.staging, w.id()));
        Some(true)
    } else {
        Some(false)
    }
}

/// Thumbnails for up to four items that have none. FFmpeg runs without the
/// library's writer: only finding the items and recording each frame take
/// it, so notes, cancels and other jobs' heartbeats are not held up
/// (REVIEW_ASTRA B8; as the local import does it).
fn thumbnail_after<S: Store>(cx: &Context<S>, media: &vv_import::MediaTools) {
    use vv_import::thumbnail::{prepare, record, render};
    let clock = cx.clock.as_ref();
    let todo = cx.store.write(|c| {
        let cache = vv_import::thumbnail::ensure_cache_root(c, clock, &cx.dirs.cache).ok()?;
        let ids = repo::items_missing_thumbnail(c, 4).ok()?;
        let prepared: Vec<_> = ids
            .iter()
            .filter_map(|id| prepare(c, clock, &cache, id).ok())
            .collect();
        Some(prepared)
    });
    for p in todo.unwrap_or_default() {
        let Ok(size) = render(media, &p) else {
            continue;
        };
        cx.store.write(|c| {
            // Another thumbnailer may have finished this item meanwhile.
            let still_missing = c
                .query_row(
                    "SELECT thumbnail_asset_id IS NULL FROM library_item WHERE id = ?1",
                    [&p.item_id],
                    |r| r.get::<_, bool>(0),
                )
                .unwrap_or(false);
            if still_missing {
                let _ = record(c, clock, media, p, size);
            } else {
                let _ = std::fs::remove_file(p.output());
            }
        });
    }
}

/// Removes a finished or cancelled job's partial files (the user's
/// "Delete partial file" action). Never touches a running job.
pub fn remove_partial(staging: &Path, job: &jobs::Job) -> Result<u64, ErrorCode> {
    if job.status.is_active() {
        return Err(ErrorCode::InputRejected);
    }
    let dir = staging_dir(staging, &job.id);
    let n = storage::dir_size(&dir);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| storage::io_code(&e))?;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vv_ytdlp::progress::DownloadProgress;

    fn dl(status: DownloadStatus, done: u64, total: Option<u64>) -> ProgressEvent {
        ProgressEvent::Download(DownloadProgress {
            status,
            bytes_done: done,
            bytes_total: total,
            bytes_total_estimate: None,
            units_done: None,
            units_total: None,
            percentage: None,
            eta_seconds: None,
            speed_bytes_per_second: None,
        })
    }

    #[test]
    fn merged_downloads_are_two_parts_then_merge_never_one_percentage() {
        let mut t = Tracker {
            merge: true,
            part: 0,
            finished_parts: 0,
        };
        let (p, force) = t.map(&dl(DownloadStatus::Downloading, 10, Some(100)));
        assert!(force);
        assert_eq!(p.phase.as_deref(), Some("download_video"));
        assert_eq!((p.bytes_done, p.bytes_total), (Some(10), Some(100)));
        t.map(&dl(DownloadStatus::Finished, 100, Some(100)));
        let (p, force) = t.map(&dl(DownloadStatus::Downloading, 5, None));
        assert!(force);
        assert_eq!(p.phase.as_deref(), Some("download_audio"));
        assert_eq!(p.bytes_total, None, "unknown total stays unknown (AC-09)");
        assert_eq!(p.bytes_estimate, None);
        let mut e = dl(DownloadStatus::Downloading, 7, None);
        if let ProgressEvent::Download(d) = &mut e {
            d.bytes_total_estimate = Some(70);
        }
        let (p, _) = t.map(&e);
        assert_eq!(
            (p.bytes_total, p.bytes_estimate),
            (None, Some(70)),
            "an estimate is kept apart from the exact total"
        );
        let (p, _) = t.map(&ProgressEvent::Postprocess {
            postprocessor: "Merger".into(),
            status: PostprocessStatus::Started,
        });
        assert_eq!(p.phase.as_deref(), Some("merge"));
        assert_eq!(p.bytes_done, None);
    }

    #[test]
    fn speed_and_time_left_only_while_bytes_flow() {
        let mut t = Tracker {
            merge: false,
            part: 0,
            finished_parts: 0,
        };
        let mut e = dl(DownloadStatus::Downloading, 10, Some(100));
        if let ProgressEvent::Download(d) = &mut e {
            d.speed_bytes_per_second = Some(1_500_000.4);
            d.eta_seconds = Some(42);
        }
        let (p, _) = t.map(&e);
        assert_eq!((p.speed_bps, p.eta_seconds), (Some(1_500_000), Some(42)));
        let mut e = dl(DownloadStatus::Finished, 100, Some(100));
        if let ProgressEvent::Download(d) = &mut e {
            d.speed_bytes_per_second = Some(9.0);
            d.eta_seconds = Some(0);
        }
        let (p, _) = t.map(&e);
        assert_eq!((p.speed_bps, p.eta_seconds), (None, None));
        let mut e = dl(DownloadStatus::Downloading, 10, Some(100));
        if let ProgressEvent::Download(d) = &mut e {
            d.speed_bytes_per_second = Some(f64::NAN);
        }
        assert_eq!(t.map(&e).0.speed_bps, None);
    }
}
