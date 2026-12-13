//! `storage_move` jobs: moving managed media to another root, one asset at
//! a time, without ever losing the only verified copy (STATE.md F3.9; SPEC
//! §13.1 `storage_move`, DATA-08; AC-43; ADR-0021).
//!
//! Each asset goes `pending → copied → verified → switched → cleaned`, and
//! the step is written to `storage_move_step` only after the file work it
//! names is done:
//!
//! 1. copy to `<target>/.videovault-moving/<asset-id>.<generation>`
//!    (`copied`);
//! 2. size and SHA-256 equal the source's (`verified`; a source without a
//!    hash is hashed first);
//! 3. rename into its final place, never over a file that is already there,
//!    then in one transaction point the asset at the new root (`switched`).
//!    Before this commit the database names the old copy, after it the new
//!    one;
//! 4. delete the old copy (`cleaned`; `cleanup_pending` when that fails,
//!    retried at the next start).
//!
//! A restart picks up where the rows say: `copied` is verified again,
//! `verified` finishes the switch (the renamed file is found and checked),
//! `switched` is cleaned. A cancel stops between steps: switched ones stay
//! in the new root, the rest in the old one, and both roots stay
//! registered. New downloads keep going to the old root until the move
//! succeeds; then the target becomes the active root.
//!
//! What keeps the last good copy (REVIEW_ASTRA B1–B5):
//! - an old copy is deleted only after the copy the database names now has
//!   the recorded size and SHA-256, also after a restart and in the
//!   start-up retry; if it doesn't, the asset goes back to the old copy;
//! - a file at the target that this job did not write is never replaced or
//!   deleted: the job stops with an error and both files stay;
//! - the step rows are written in one transaction, and missing ones are
//!   added on the next attempt; the job succeeds only when every asset in
//!   the payload is done;
//! - a source whose bytes no longer match the record stops the job, and a
//!   copy that fails to verify is tried at most [`MAX_COPIES`] times;
//! - every step is written only while this attempt still holds the job,
//!   and long copies and hashes renew the lease.

use crate::context::{Context, Store};
use crate::download::place_new;
use crate::storage;
use crate::worker::{Stop, Work};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use vv_domain::error::ErrorCode;
use vv_persistence::jobs::{self, JobError, JobKind, Lease, NewJob, Progress};
use vv_persistence::library::repo;
use vv_persistence::rusqlite::{self, params, Connection, OptionalExtension};
use vv_persistence::settings;

pub const MOVING_DIR: &str = ".videovault-moving";
/// Copies of one asset that may fail to verify before the job gives up.
pub const MAX_COPIES: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MovePayload {
    pub v: u32,
    pub source_root_id: String,
    pub target_root_id: String,
    /// Taken when the job was created (§13.1).
    pub asset_ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Pending,
    Copied,
    Verified,
    Switched,
    Cleaned,
    CleanupPending,
    Skipped,
}

impl Step {
    pub fn as_str(self) -> &'static str {
        match self {
            Step::Pending => "pending",
            Step::Copied => "copied",
            Step::Verified => "verified",
            Step::Switched => "switched",
            Step::Cleaned => "cleaned",
            Step::CleanupPending => "cleanup_pending",
            Step::Skipped => "skipped",
        }
    }
    pub fn parse(s: &str) -> Option<Step> {
        [
            Step::Pending,
            Step::Copied,
            Step::Verified,
            Step::Switched,
            Step::Cleaned,
            Step::CleanupPending,
            Step::Skipped,
        ]
        .into_iter()
        .find(|x| x.as_str() == s)
    }
    fn done(self) -> bool {
        matches!(self, Step::Cleaned | Step::CleanupPending | Step::Skipped)
    }
}

/// Queues a move of every managed original in `source` to `target`.
pub fn enqueue(
    c: &mut Connection,
    source_root_id: &str,
    target_root_id: &str,
    now: i64,
) -> jobs::Result<jobs::Enqueued> {
    if source_root_id == target_root_id {
        return Err(jobs::JobError::Invalid("move to the same root"));
    }
    let asset_ids: Vec<String> = {
        let mut st = c.prepare(
            "SELECT id FROM media_asset WHERE storage_root_id = ?1 AND storage_kind = 'managed' AND role = 'original' ORDER BY created_at, id",
        )?;
        let rows = st.query_map([source_root_id], |r| r.get(0))?;
        rows.collect::<vv_persistence::rusqlite::Result<_>>()?
    };
    let mut job = NewJob::new(
        JobKind::StorageMove,
        format!("storage_move:{source_root_id}:{target_root_id}"),
    );
    job.payload = serde_json::to_value(MovePayload {
        v: 1,
        source_root_id: source_root_id.into(),
        target_root_id: target_root_id.into(),
        asset_ids,
    })
    .unwrap_or_default();
    jobs::enqueue(c, &job, now)
}

#[derive(Debug, Clone)]
struct Row {
    asset_id: String,
    step: Step,
    source_ref: String,
    target_ref: String,
    hash: Option<String>,
    size: Option<i64>,
}

/// The job's step rows. A failed read is an error, never "nothing to do".
fn load_rows(c: &Connection, job_id: &str) -> rusqlite::Result<Vec<Row>> {
    let mut st = c.prepare(
        "SELECT asset_id, step, source_ref, target_ref, content_hash, size_bytes FROM storage_move_step WHERE job_id = ?1 ORDER BY rowid",
    )?;
    let rows = st.query_map([job_id], |r| {
        let step: String = r.get(1)?;
        Ok(Row {
            asset_id: r.get(0)?,
            step: Step::parse(&step).ok_or(rusqlite::Error::InvalidQuery)?,
            source_ref: r.get(2)?,
            target_ref: r.get(3)?,
            hash: r.get(4)?,
            size: r.get(5)?,
        })
    })?;
    rows.collect()
}

fn set_step(c: &Connection, job_id: &str, row: &Row, now: i64) -> rusqlite::Result<usize> {
    c.execute(
        "UPDATE storage_move_step SET step = ?3, content_hash = ?4, size_bytes = ?5, updated_at = ?6 WHERE job_id = ?1 AND asset_id = ?2",
        params![job_id, row.asset_id, row.step.as_str(), row.hash, row.size, now],
    )
}

/// Writes a step row for every asset of the payload that has none yet, in
/// the caller's transaction. Rows already there are left as they are, so an
/// attempt cut short while writing them is completed, not taken as done.
fn init_rows(c: &Connection, job_id: &str, p: &MovePayload, now: i64) -> rusqlite::Result<()> {
    for id in &p.asset_ids {
        let have = c
            .query_row(
                "SELECT 1 FROM storage_move_step WHERE job_id = ?1 AND asset_id = ?2",
                params![job_id, id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if have {
            continue;
        }
        let a: Option<(String, Option<String>, Option<i64>)> = c
            .query_row(
                "SELECT storage_ref, content_hash, size_bytes FROM media_asset WHERE id = ?1 AND storage_root_id = ?2",
                params![id, p.source_root_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let (step, sref, hash, size) = match a {
            Some((r, h, s)) => (Step::Pending, r, h, s),
            None => (Step::Skipped, String::new(), None, None),
        };
        c.execute(
            "INSERT INTO storage_move_step (job_id, asset_id, step, source_root_id, source_ref, target_ref, size_bytes, content_hash, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6, ?7, ?8)",
            params![job_id, id, step.as_str(), p.source_root_id, sref, size, hash, now],
        )?;
    }
    Ok(())
}

/// Every asset of the payload has a finished step row.
fn all_done(c: &Connection, job_id: &str, p: &MovePayload) -> rusqlite::Result<bool> {
    let rows = load_rows(c, job_id)?;
    Ok(p.asset_ids
        .iter()
        .all(|id| rows.iter().any(|r| &r.asset_id == id && r.step.done())))
}

fn sha(p: &Path) -> Option<String> {
    vv_import::import::sha256(p, &AtomicBool::new(false))
        .ok()
        .flatten()
}

/// `p` is a file with `size` bytes and SHA-256 `hash`. Without a recorded
/// hash nothing can be shown to match.
fn file_matches(p: &Path, size: Option<i64>, hash: Option<&str>) -> bool {
    let Ok(md) = std::fs::metadata(p) else {
        return false;
    };
    if !md.is_file() || size.is_some_and(|s| s != md.len() as i64) {
        return false;
    }
    match hash {
        Some(h) => sha(p).as_deref() == Some(h),
        None => false,
    }
}

/// Something is at `p` (a file, a folder or a dangling link).
fn occupied(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

/// Why one asset's move stopped.
enum Halt {
    /// Cancel, pause, Offline or a lost lease: [`Work::end_stopped`].
    Stop,
    Error(ErrorCode, Option<String>),
}

impl From<ErrorCode> for Halt {
    fn from(c: ErrorCode) -> Self {
        Halt::Error(c, None)
    }
}

fn redacted(s: String) -> Option<String> {
    Some(vv_ytdlp::redact::redact(&s))
}

pub fn run<S: Store>(cx: &Context<S>, lease: Lease) {
    let w = Work::new(cx, lease);
    let Ok(p) = serde_json::from_value::<MovePayload>(w.lease.job.payload.clone()) else {
        w.end_error(ErrorCode::InputRejected, None);
        return;
    };
    let roots = cx.store.read(|c| {
        (
            repo::get_storage_root(c, &p.source_root_id).ok().flatten(),
            repo::get_storage_root(c, &p.target_root_id).ok().flatten(),
        )
    });
    let (Some(src), Some(dst)) = roots else {
        w.end_error(ErrorCode::StorageRootUnavailable, None);
        return;
    };
    let (src_dir, dst_dir) = (PathBuf::from(&src.path), PathBuf::from(&dst.path));
    if !src_dir.is_dir() || !dst_dir.is_dir() {
        w.end_error(ErrorCode::StorageRootUnavailable, None);
        return;
    }
    if let Err(code) = storage::writable(&dst_dir) {
        w.end_error(code, None);
        return;
    }
    let (id, g, now) = (w.id().to_owned(), w.generation(), cx.now());
    let rows = cx.store.write(|c| {
        jobs::while_held(c, &id, g, |tx| {
            init_rows(tx, &id, &p, now)?;
            Ok(load_rows(tx, &id)?)
        })
    });
    let rows = match rows {
        Ok(r) => r,
        Err(JobError::Stale) => return, // the new holder goes on
        Err(_) => {
            w.end_error(ErrorCode::InternalError, None);
            return;
        }
    };
    let total = rows.len() as i64;
    let moving = dst_dir.join(MOVING_DIR);
    let mut done = rows.iter().filter(|r| r.step.done()).count() as i64;
    let report = |done: i64, force: bool| {
        w.progress(
            &Progress {
                phase: Some("move".into()),
                bytes_done: None,
                bytes_total: None,
                bytes_estimate: None,
                units_done: Some(done),
                units_total: Some(total),
                ..Default::default()
            },
            force,
        );
    };
    report(done, true);
    let dirs = Dirs {
        src: &src_dir,
        dst: &dst_dir,
        moving: &moving,
        src_root_id: &src.id,
        dst_root_id: &dst.id,
    };
    for mut row in rows {
        if row.step.done() {
            continue;
        }
        match move_one(cx, &w, &mut row, &dirs) {
            Ok(()) => {}
            Err(Halt::Stop) => {
                w.end_stopped(w.stopped().unwrap_or(Stop::Lost));
                return;
            }
            Err(Halt::Error(code, msg)) => {
                w.end_error(code, msg.as_deref());
                return;
            }
        }
        done += 1;
        report(done, false);
    }
    let _ = std::fs::remove_dir(&moving);
    let now = cx.now();
    let target = p.target_root_id.clone();
    let r = cx.store.write(|c| {
        jobs::succeed_with(c, &id, g, now, |tx| {
            // Only when every asset of the payload is done (B3).
            if !all_done(tx, &id, &p)? {
                return Err(JobError::Invalid("move incomplete"));
            }
            settings::set_download_root(tx, &target, now)
                .map_err(|_| JobError::Invalid("settings"))?;
            Ok(())
        })
    });
    if matches!(r, Err(JobError::Invalid("move incomplete"))) {
        w.end_error(ErrorCode::InternalError, Some("not every file was moved"));
        return;
    }
    cx.events.job_changed(&id, None);
}

struct Dirs<'a> {
    src: &'a Path,
    dst: &'a Path,
    moving: &'a Path,
    src_root_id: &'a str,
    dst_root_id: &'a str,
}

/// Staged copies of `asset` other than `keep`: left by earlier attempts.
fn remove_stale_staged(moving: &Path, asset: &str, keep: &Path) {
    let Ok(entries) = std::fs::read_dir(moving) else {
        return;
    };
    let dotted = format!("{asset}.");
    for e in entries.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if (name == asset || name.starts_with(&dotted)) && e.path() != keep {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn move_one<S: Store>(
    cx: &Context<S>,
    w: &Work<'_, S>,
    row: &mut Row,
    d: &Dirs<'_>,
) -> Result<(), Halt> {
    let src = vv_import::fsutil::resolve_ref(d.src, &row.source_ref);
    // One name per attempt: a worker that lost the job can't touch this
    // attempt's copy (B5).
    let staged = d
        .moving
        .join(format!("{}.{}", row.asset_id, w.generation()));
    let fin = vv_import::fsutil::resolve_ref(d.dst, &row.target_ref);
    let (id, g) = (w.id().to_owned(), w.generation());
    // Every step is written only while this attempt holds the job.
    let save = |row: &Row| -> Result<(), Halt> {
        let now = cx.now();
        match cx
            .store
            .write(|c| jobs::while_held(c, &id, g, |tx| Ok(set_step(tx, &id, row, now)?)))
        {
            Ok(_) => Ok(()),
            Err(JobError::Stale) => Err(Halt::Stop),
            Err(_) => Err(ErrorCode::InternalError.into()),
        }
    };
    // The asset may have been deleted while the job waited.
    let exists = cx
        .store
        .read(|c| repo::get_media_asset(c, &row.asset_id).ok().flatten())
        .is_some();
    if !exists {
        row.step = Step::Skipped;
        return save(row);
    }
    let mut copies = 0u32;
    // `fin` was checked by this run just before the switch; after a restart
    // it is checked again before the old copy goes (B1).
    let mut fin_checked = false;
    loop {
        if matches!(row.step, Step::Pending | Step::Copied | Step::Verified) && w.should_stop() {
            return Err(Halt::Stop);
        }
        match row.step {
            Step::Pending => {
                remove_stale_staged(d.moving, &row.asset_id, &staged);
                if row.hash.is_none() {
                    row.hash = Some(w.keep_alive(|| sha(&src)).ok_or(ErrorCode::FileMissing)?);
                }
                let len = std::fs::metadata(&src)
                    .map_err(|_| ErrorCode::FileMissing)?
                    .len() as i64;
                match row.size {
                    None => row.size = Some(len),
                    // The file changed since it was recorded (B4).
                    Some(s) if s != len => {
                        return Err(Halt::Error(
                            ErrorCode::MediaCorrupt,
                            redacted(format!(
                                "{} changed since it was added; it was not moved",
                                src.display()
                            )),
                        ))
                    }
                    Some(_) => {}
                }
                std::fs::create_dir_all(d.moving).map_err(|e| storage::io_code(&e))?;
                w.keep_alive(|| std::fs::copy(&src, &staged)).map_err(|e| {
                    let _ = std::fs::remove_file(&staged);
                    if src.exists() {
                        storage::io_code(&e)
                    } else {
                        ErrorCode::FileMissing
                    }
                })?;
                copies += 1;
                row.step = Step::Copied;
                save(row)?;
            }
            Step::Copied => {
                if w.keep_alive(|| file_matches(&staged, row.size, row.hash.as_deref())) {
                    row.step = Step::Verified;
                } else {
                    let _ = std::fs::remove_file(&staged);
                    // A source that no longer matches its record is never
                    // copied again and again (B4).
                    if !w.keep_alive(|| file_matches(&src, row.size, row.hash.as_deref())) {
                        return Err(Halt::Error(
                            ErrorCode::MediaCorrupt,
                            redacted(format!(
                                "{} doesn't match its recorded size and checksum; it was not moved",
                                src.display()
                            )),
                        ));
                    }
                    if copies >= MAX_COPIES {
                        return Err(Halt::Error(
                            ErrorCode::MediaCorrupt,
                            redacted(format!(
                                "The copy of {} didn't verify after {MAX_COPIES} tries",
                                src.display()
                            )),
                        ));
                    }
                    row.step = Step::Pending;
                }
                save(row)?;
            }
            Step::Verified => {
                if occupied(&fin) {
                    // Ours, from an attempt that renamed it but stopped
                    // before the switch, only if it is the same file (B2).
                    if !w.keep_alive(|| file_matches(&fin, row.size, row.hash.as_deref())) {
                        return Err(Halt::Error(
                            ErrorCode::PathNotWritable,
                            redacted(format!(
                                "A different file is already at {}; nothing was replaced",
                                fin.display()
                            )),
                        ));
                    }
                    let _ = std::fs::remove_file(&staged);
                } else {
                    if !staged.is_file() {
                        row.step = Step::Pending;
                        save(row)?;
                        continue;
                    }
                    w.keep_alive(|| place_new(&staged, &fin, row.hash.as_deref()))?;
                }
                fin_checked = true;
                let now = cx.now();
                let switched = Row {
                    step: Step::Switched,
                    ..row.clone()
                };
                let r = cx.store.write(|c| {
                    jobs::while_held(c, &id, g, |tx| {
                        repo::relocate_asset(
                            tx,
                            &row.asset_id,
                            d.dst_root_id,
                            &row.target_ref,
                            row.size,
                        )
                        .map_err(|_| JobError::Invalid("relocate"))?;
                        set_step(tx, &id, &switched, now)?;
                        Ok(())
                    })
                });
                match r {
                    Ok(()) => row.step = Step::Switched,
                    Err(JobError::Stale) => return Err(Halt::Stop),
                    Err(_) => return Err(ErrorCode::InternalError.into()),
                }
            }
            Step::Switched => {
                let (size, hash) = (row.size, row.hash.clone());
                if !fin_checked && !w.keep_alive(|| file_matches(&fin, size, hash.as_deref())) {
                    // The copy the database names is gone or damaged: keep
                    // the old one and point the asset back at it (B1).
                    if !w.keep_alive(|| file_matches(&src, size, hash.as_deref())) {
                        return Err(Halt::Error(
                            ErrorCode::MediaCorrupt,
                            redacted(format!(
                                "Neither {} nor {} matches the recorded checksum; nothing was deleted",
                                src.display(),
                                fin.display()
                            )),
                        ));
                    }
                    let now = cx.now();
                    let back = Row {
                        step: Step::Pending,
                        ..row.clone()
                    };
                    let r = cx.store.write(|c| {
                        jobs::while_held(c, &id, g, |tx| {
                            repo::relocate_asset(
                                tx,
                                &row.asset_id,
                                d.src_root_id,
                                &row.source_ref,
                                row.size,
                            )
                            .map_err(|_| JobError::Invalid("relocate"))?;
                            set_step(tx, &id, &back, now)?;
                            Ok(())
                        })
                    });
                    match r {
                        Ok(()) => {}
                        Err(JobError::Stale) => return Err(Halt::Stop),
                        Err(_) => return Err(ErrorCode::InternalError.into()),
                    }
                    // The damaged copy was this job's own (the database
                    // named it); the source is whole, so it goes.
                    if fin.is_file() {
                        let _ = std::fs::remove_file(&fin);
                    }
                    row.step = Step::Pending;
                    continue;
                }
                // After a restart the old file must still be the one that
                // was copied; anything else there is not this job's (B1).
                let ours = fin_checked
                    || !src.exists()
                    || w.keep_alive(|| file_matches(&src, size, hash.as_deref()));
                row.step = if !ours {
                    Step::Cleaned
                } else {
                    match std::fs::remove_file(&src) {
                        Ok(()) => Step::Cleaned,
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Step::Cleaned,
                        Err(_) => Step::CleanupPending,
                    }
                };
                if let Some(dir) = src.parent() {
                    let _ = std::fs::remove_dir(dir); // only when empty
                }
                save(row)?;
                return Ok(());
            }
            Step::Cleaned | Step::CleanupPending | Step::Skipped => return Ok(()),
        }
    }
}

/// An old copy whose delete failed, with what its asset points at now.
#[derive(Debug, Clone)]
pub struct Cleanup {
    job_id: String,
    asset_id: String,
    old: PathBuf,
    /// The asset's current file; `None` when the asset is gone.
    current: Option<PathBuf>,
    size: Option<i64>,
    hash: Option<String>,
}

/// Start-up, step 1 (database): the old copies still to delete (§13.1).
pub fn pending_cleanups(c: &Connection) -> Vec<Cleanup> {
    let Ok(mut st) = c.prepare(
        "SELECT s.job_id, s.asset_id, r.path, s.source_ref, s.size_bytes, s.content_hash, cr.path, a.storage_ref \
         FROM storage_move_step s JOIN storage_root r ON r.id = s.source_root_id \
         LEFT JOIN media_asset a ON a.id = s.asset_id \
         LEFT JOIN storage_root cr ON cr.id = a.storage_root_id \
         WHERE s.step = 'cleanup_pending'",
    ) else {
        return Vec::new();
    };
    st.query_map([], |r| {
        let old_root: String = r.get(2)?;
        let old_ref: String = r.get(3)?;
        let cur_root: Option<String> = r.get(6)?;
        let cur_ref: Option<String> = r.get(7)?;
        Ok(Cleanup {
            job_id: r.get(0)?,
            asset_id: r.get(1)?,
            old: vv_import::fsutil::resolve_ref(Path::new(&old_root), &old_ref),
            current: cur_root
                .zip(cur_ref)
                .map(|(root, sref)| vv_import::fsutil::resolve_ref(Path::new(&root), &sref)),
            size: r.get(4)?,
            hash: r.get(5)?,
        })
    })
    .map(|rows| rows.flatten().collect())
    .unwrap_or_default()
}

/// Start-up, step 2 (files, no database): deletes the old copy only while
/// the asset's current file has the recorded size and SHA-256 (B1). An old
/// file that is no longer the copied one is left alone. `true` when
/// nothing is left to do.
pub fn finish_cleanup(x: &Cleanup) -> bool {
    if !occupied(&x.old) {
        return true;
    }
    if let Some(cur) = &x.current {
        if cur == &x.old || !file_matches(cur, x.size, x.hash.as_deref()) {
            return false;
        }
        if !file_matches(&x.old, x.size, x.hash.as_deref()) {
            return true; // not the copy this move made: kept
        }
    }
    match std::fs::remove_file(&x.old) {
        Ok(()) => true,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

/// Start-up, step 3 (database): records the finished clean-ups.
pub fn mark_cleaned(c: &Connection, done: &[Cleanup], now: i64) -> usize {
    done.iter()
        .filter(|x| {
            c.execute(
                "UPDATE storage_move_step SET step = 'cleaned', updated_at = ?3 WHERE job_id = ?1 AND asset_id = ?2",
                params![x.job_id, x.asset_id, now],
            )
            .is_ok()
        })
        .count()
}

/// The three steps in one go, holding `c` throughout (tests).
pub fn retry_cleanups(c: &Connection, now: i64) -> usize {
    let done: Vec<Cleanup> = pending_cleanups(c)
        .into_iter()
        .filter(finish_cleanup)
        .collect();
    mark_cleaned(c, &done, now)
}
