//! Short clips (SPEC §7.8, §11.8; STATE.md F9.1; ADR-0040): one row per
//! clip, its range, its render setting and the file made from it.
//!
//! The file is made by a `render_short` job (`vv_engine::shorts`). This
//! module keeps the row's status in step with it:
//!
//! - `draft`: never made, or a run was cancelled before any file existed;
//! - `queued` / `rendering`: a job is open;
//! - `ready`: the file matches the clip's range and setting now;
//! - `stale`: there is a file, but the range or setting changed (SHO-10);
//! - `failed`: the last run failed and there is no file.
//!
//! A clip whose source went away keeps its file (SHO-07): the source links
//! are set to NULL by the foreign keys.

use crate::migrations::checksum;
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Bumped when the same setting would make a different file (filters,
/// encoder flags); a `ready` clip of an older version shows as `stale`.
pub const RENDER_VERSION: i64 = 1;
pub const MIN_MS: i64 = 5_000;
pub const MAX_MS: i64 = 180_000;
pub const MAX_TITLE: usize = 300;
pub const MAX_DESCRIPTION: usize = 5_000;
/// A corrected caption line (SHO-08); "" hides the line.
pub const MAX_CAPTION_TEXT: usize = 500;
pub const MAX_CAPTION_OVERRIDES: usize = 2_000;

/// Corrected caption text by transcript segment id (`short_clip.caption_overrides`).
/// The transcript itself never changes (SHO-08).
pub type CaptionOverrides = BTreeMap<String, String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortStatus {
    Draft,
    Queued,
    Rendering,
    Ready,
    Failed,
    Stale,
}

impl ShortStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ShortStatus::Draft => "draft",
            ShortStatus::Queued => "queued",
            ShortStatus::Rendering => "rendering",
            ShortStatus::Ready => "ready",
            ShortStatus::Failed => "failed",
            ShortStatus::Stale => "stale",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "draft" => ShortStatus::Draft,
            "queued" => ShortStatus::Queued,
            "rendering" => ShortStatus::Rendering,
            "ready" => ShortStatus::Ready,
            "failed" => ShortStatus::Failed,
            "stale" => ShortStatus::Stale,
            _ => return None,
        })
    }

    /// A job is open for the clip.
    pub fn busy(self) -> bool {
        matches!(self, ShortStatus::Queued | ShortStatus::Rendering)
    }
}

/// How the picture is placed (SHO-05).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Framing {
    Original,
    Center,
    Blur,
    Manual,
}

/// A caption look (SHO-08): one bundled font, a few fixed presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptionStyle {
    /// White, thick black outline.
    Bold,
    /// White on a dark box.
    Box,
    /// Yellow, black outline.
    Yellow,
}

/// Burned-in captions from one transcript of the source (SHO-08).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionConfig {
    pub transcript_id: String,
    pub style: CaptionStyle,
}

/// The typed, versioned render setting (`short_clip.render_config`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderConfig {
    pub version: i64,
    pub framing: Framing,
    /// Crop window position for [`Framing::Manual`], 0–1000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<u16>,
    /// None: no captions. Absent in older rows, so their keys stay the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captions: Option<CaptionConfig>,
}

impl Default for RenderConfig {
    fn default() -> Self {
        RenderConfig {
            version: 1,
            framing: Framing::Blur,
            position: None,
            captions: None,
        }
    }
}

impl RenderConfig {
    /// The same setting written one way (a position only for manual).
    pub fn normalized(&self) -> RenderConfig {
        RenderConfig {
            version: 1,
            framing: self.framing,
            position: match self.framing {
                Framing::Manual => Some(self.position.unwrap_or(500).min(1000)),
                _ => None,
            },
            captions: self.captions.clone(),
        }
    }

    fn json(&self) -> String {
        serde_json::to_string(&self.normalized()).unwrap_or_else(|_| "{}".into())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Manual,
    AiAccepted,
}

impl Origin {
    fn as_str(self) -> &'static str {
        match self {
            Origin::Manual => "manual",
            Origin::AiAccepted => "ai_accepted",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortClip {
    pub id: String,
    pub source_item_id: Option<String>,
    pub source_asset_id: Option<String>,
    pub source_fingerprint: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub title: String,
    pub description: Option<String>,
    pub origin: Origin,
    pub proposal_id: Option<String>,
    pub config: RenderConfig,
    /// Only used while captions are on.
    pub caption_overrides: CaptionOverrides,
    pub status: ShortStatus,
    pub error_code: Option<String>,
    pub output_storage_root_id: Option<String>,
    pub output_ref: Option<String>,
    pub output_size_bytes: Option<i64>,
    pub rendered_key: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub rendered_at: Option<i64>,
}

impl ShortClip {
    /// What a file made now would be made from; equal keys, equal files.
    pub fn key(&self) -> String {
        render_key(
            &self.source_fingerprint,
            self.start_ms,
            self.end_ms,
            &self.config,
            &self.caption_overrides,
        )
    }

    /// The status the clip has when no job is open for it.
    pub fn settled(&self) -> ShortStatus {
        match &self.rendered_key {
            Some(k) if *k == self.key() => ShortStatus::Ready,
            Some(_) => ShortStatus::Stale,
            None if self.status == ShortStatus::Failed => ShortStatus::Failed,
            None => ShortStatus::Draft,
        }
    }
}

pub fn render_key(
    fingerprint: &str,
    start_ms: i64,
    end_ms: i64,
    config: &RenderConfig,
    overrides: &CaptionOverrides,
) -> String {
    let mut text = format!(
        "{fingerprint}\n{start_ms}\n{end_ms}\n{}\nv{RENDER_VERSION}",
        config.json()
    );
    // Corrections count only when captions are on; without them the key
    // is what it was before captions existed.
    if config.captions.is_some() && !overrides.is_empty() {
        text.push('\n');
        text.push_str(&serde_json::to_string(overrides).unwrap_or_default());
    }
    checksum(&text).chars().take(32).collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShortError {
    NotFound,
    /// SHO-03: 5 s to 3 min, inside the video.
    BadRange,
    /// Title empty or too long, description too long, a caption line too long.
    BadText,
    /// A job is open for the clip; change it after it ends or is cancelled.
    Busy,
    Db(String),
}

impl From<rusqlite::Error> for ShortError {
    fn from(e: rusqlite::Error) -> Self {
        ShortError::Db(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, ShortError>;

/// What a new clip is made of.
#[derive(Debug, Clone)]
pub struct NewShort<'a> {
    pub source_item_id: &'a str,
    pub source_asset_id: &'a str,
    pub source_fingerprint: &'a str,
    /// The source's length, when known: the range must be inside it.
    pub duration_ms: Option<i64>,
    pub start_ms: i64,
    pub end_ms: i64,
    pub title: &'a str,
    pub description: Option<&'a str>,
    pub origin: Origin,
    pub proposal_id: Option<&'a str>,
    pub config: RenderConfig,
}

pub fn check_range(start_ms: i64, end_ms: i64, duration_ms: Option<i64>) -> Result<()> {
    let len = end_ms - start_ms;
    if start_ms < 0 || !(MIN_MS..=MAX_MS).contains(&len) {
        return Err(ShortError::BadRange);
    }
    // A few ms past the end is the source's own rounding.
    if duration_ms.is_some_and(|d| end_ms > d + 50) {
        return Err(ShortError::BadRange);
    }
    Ok(())
}

fn check_text(title: &str, description: Option<&str>) -> Result<String> {
    let t = title.trim();
    if t.is_empty()
        || t.chars().count() > MAX_TITLE
        || description.is_some_and(|d| d.chars().count() > MAX_DESCRIPTION)
    {
        return Err(ShortError::BadText);
    }
    Ok(t.to_owned())
}

/// Corrections as stored: trimmed, at most [`MAX_CAPTION_TEXT`] characters each.
pub fn check_overrides(o: &CaptionOverrides) -> Result<CaptionOverrides> {
    if o.len() > MAX_CAPTION_OVERRIDES {
        return Err(ShortError::BadText);
    }
    o.iter()
        .map(|(k, v)| {
            let v = v.split_whitespace().collect::<Vec<_>>().join(" ");
            if k.is_empty() || k.len() > 64 || v.chars().count() > MAX_CAPTION_TEXT {
                Err(ShortError::BadText)
            } else {
                Ok((k.clone(), v))
            }
        })
        .collect()
}

const COLUMNS: &str = "id, source_item_id, source_asset_id, source_fingerprint, start_ms, end_ms, title, description, origin, proposal_id, render_config, status, error_code, output_storage_root_id, output_ref, output_size_bytes, rendered_key, created_at, updated_at, rendered_at, caption_overrides";

fn from_row(r: &Row<'_>) -> rusqlite::Result<ShortClip> {
    let bad = |i: usize| {
        rusqlite::Error::FromSqlConversionFailure(
            i,
            rusqlite::types::Type::Text,
            "bad short_clip value".into(),
        )
    };
    let origin: String = r.get(8)?;
    let config: String = r.get(10)?;
    let status: String = r.get(11)?;
    Ok(ShortClip {
        id: r.get(0)?,
        source_item_id: r.get(1)?,
        source_asset_id: r.get(2)?,
        source_fingerprint: r.get(3)?,
        start_ms: r.get(4)?,
        end_ms: r.get(5)?,
        title: r.get(6)?,
        description: r.get(7)?,
        origin: match origin.as_str() {
            "manual" => Origin::Manual,
            "ai_accepted" => Origin::AiAccepted,
            _ => return Err(bad(8)),
        },
        proposal_id: r.get(9)?,
        config: serde_json::from_str(&config).map_err(|_| bad(10))?,
        caption_overrides: match r.get::<_, Option<String>>(20)? {
            Some(j) => serde_json::from_str(&j).map_err(|_| bad(20))?,
            None => CaptionOverrides::new(),
        },
        status: ShortStatus::parse(&status).ok_or_else(|| bad(11))?,
        error_code: r.get(12)?,
        output_storage_root_id: r.get(13)?,
        output_ref: r.get(14)?,
        output_size_bytes: r.get(15)?,
        rendered_key: r.get(16)?,
        created_at: r.get(17)?,
        updated_at: r.get(18)?,
        rendered_at: r.get(19)?,
    })
}

pub fn create(c: &Connection, n: &NewShort<'_>, now: i64) -> Result<ShortClip> {
    check_range(n.start_ms, n.end_ms, n.duration_ms)?;
    let title = check_text(n.title, n.description)?;
    let id = crate::library::new_id();
    c.execute(
        &format!("INSERT INTO short_clip ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'draft', NULL, NULL, NULL, NULL, NULL, ?12, ?12, NULL, NULL)"),
        params![
            id,
            n.source_item_id,
            n.source_asset_id,
            n.source_fingerprint,
            n.start_ms,
            n.end_ms,
            title,
            n.description,
            n.origin.as_str(),
            n.proposal_id,
            n.config.json(),
            now
        ],
    )?;
    get(c, &id)?.ok_or(ShortError::NotFound)
}

pub fn get(c: &Connection, id: &str) -> Result<Option<ShortClip>> {
    Ok(c.query_row(
        &format!("SELECT {COLUMNS} FROM short_clip WHERE id = ?1"),
        [id],
        from_row,
    )
    .optional()?)
}

/// All clips, newest first.
pub fn list(c: &Connection) -> Result<Vec<ShortClip>> {
    let mut st = c.prepare(&format!(
        "SELECT {COLUMNS} FROM short_clip ORDER BY created_at DESC, id"
    ))?;
    let rows = st.query_map([], from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Clips that say a job is open.
pub fn busy(c: &Connection) -> Result<Vec<ShortClip>> {
    let mut st = c.prepare(&format!(
        "SELECT {COLUMNS} FROM short_clip WHERE status IN ('queued', 'rendering')"
    ))?;
    let rows = st.query_map([], from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// What the user may change about a clip.
#[derive(Debug, Clone, Default)]
pub struct Edit<'a> {
    pub range: Option<(i64, i64)>,
    pub title: Option<&'a str>,
    /// `Some(None)` clears it.
    pub description: Option<Option<&'a str>>,
    pub config: Option<RenderConfig>,
    /// Replaces all corrections; an empty map clears them.
    pub overrides: Option<CaptionOverrides>,
}

/// Changes a clip. A change to the range or the setting makes its file
/// `stale` (SHO-10); title and description do not. `duration_ms` is the
/// source's length when known.
pub fn edit(
    c: &Connection,
    id: &str,
    e: &Edit<'_>,
    duration_ms: Option<i64>,
    now: i64,
) -> Result<ShortClip> {
    let mut s = get(c, id)?.ok_or(ShortError::NotFound)?;
    if s.status.busy() {
        return Err(ShortError::Busy);
    }
    if let Some((a, b)) = e.range {
        check_range(a, b, duration_ms)?;
        s.start_ms = a;
        s.end_ms = b;
    }
    let description = match e.description {
        Some(d) => d.map(str::to_owned),
        None => s.description.clone(),
    };
    s.title = check_text(e.title.unwrap_or(&s.title), description.as_deref())?;
    s.description = description;
    if let Some(cfg) = &e.config {
        s.config = cfg.normalized();
    }
    if let Some(o) = &e.overrides {
        s.caption_overrides = check_overrides(o)?;
    }
    let overrides = (!s.caption_overrides.is_empty())
        .then(|| serde_json::to_string(&s.caption_overrides).unwrap_or_default());
    let status = s.settled();
    let error = (status == ShortStatus::Failed)
        .then(|| s.error_code.clone())
        .flatten();
    c.execute(
        "UPDATE short_clip SET start_ms = ?2, end_ms = ?3, title = ?4, description = ?5, render_config = ?6, status = ?7, error_code = ?8, updated_at = ?9, caption_overrides = ?10 WHERE id = ?1",
        params![
            id,
            s.start_ms,
            s.end_ms,
            s.title,
            s.description,
            s.config.json(),
            status.as_str(),
            error,
            now,
            overrides
        ],
    )?;
    get(c, id)?.ok_or(ShortError::NotFound)
}

/// A job was queued for the clip, or started.
pub fn set_busy(c: &Connection, id: &str, status: ShortStatus, now: i64) -> Result<()> {
    debug_assert!(status.busy());
    let n = c.execute(
        "UPDATE short_clip SET status = ?2, error_code = NULL, updated_at = ?3 WHERE id = ?1",
        params![id, status.as_str(), now],
    )?;
    if n == 0 {
        return Err(ShortError::NotFound);
    }
    Ok(())
}

/// The file made with `key` is in place. Returns the location of the file
/// it replaces, if any, for the caller to remove.
pub fn finish(
    c: &mut Connection,
    id: &str,
    root_id: &str,
    output_ref: &str,
    size: i64,
    key: &str,
    now: i64,
) -> Result<Option<(String, String)>> {
    let tx = c.transaction()?;
    let old = get(&tx, id)?.ok_or(ShortError::NotFound)?;
    tx.execute(
        "UPDATE short_clip SET output_storage_root_id = ?2, output_ref = ?3, output_size_bytes = ?4, rendered_key = ?5, rendered_at = ?6, updated_at = ?6, error_code = NULL, status = 'ready' WHERE id = ?1",
        params![id, root_id, output_ref, size, key, now],
    )?;
    // The range may have been changed while the job ran: then the new
    // file is already stale. (Edits are refused while busy, so this is a
    // guard, not a path.)
    let new = get(&tx, id)?.ok_or(ShortError::NotFound)?;
    let status = new.settled();
    if status != ShortStatus::Ready {
        tx.execute(
            "UPDATE short_clip SET status = ?2 WHERE id = ?1",
            params![id, status.as_str()],
        )?;
    }
    tx.commit()?;
    Ok(match (old.output_storage_root_id, old.output_ref) {
        (Some(r), Some(f)) if !(r == root_id && f == output_ref) => Some((r, f)),
        _ => None,
    })
}

/// The job ended without a file: `code` when it failed, `None` when it was
/// cancelled or is gone. A clip that has a file keeps it.
pub fn settle(c: &Connection, id: &str, failed: Option<&str>, now: i64) -> Result<ShortStatus> {
    let s = get(c, id)?.ok_or(ShortError::NotFound)?;
    let (status, code) = match (failed, s.rendered_key.is_some()) {
        (Some(code), false) => (ShortStatus::Failed, Some(code.to_owned())),
        _ => {
            let mut t = s.clone();
            t.status = ShortStatus::Draft;
            (t.settled(), None)
        }
    };
    c.execute(
        "UPDATE short_clip SET status = ?2, error_code = ?3, updated_at = ?4 WHERE id = ?1",
        params![id, status.as_str(), code, now],
    )?;
    Ok(status)
}

/// Deletes the clip's row; returns where its file is, if it has one, for
/// the caller to remove (the file is the user's, not cache: removing it is
/// the caller's explicit step, INV-11).
pub fn delete(c: &Connection, id: &str) -> Result<Option<(String, String)>> {
    let s = get(c, id)?.ok_or(ShortError::NotFound)?;
    if s.status.busy() {
        return Err(ShortError::Busy);
    }
    c.execute("DELETE FROM short_clip WHERE id = ?1", [id])?;
    Ok(match (s.output_storage_root_id, s.output_ref) {
        (Some(r), Some(f)) => Some((r, f)),
        _ => None,
    })
}
