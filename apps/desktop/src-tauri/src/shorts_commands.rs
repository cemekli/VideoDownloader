//! Shorts (STATE.md F9.2; SPEC §7.8 SHO-01…SHO-04, SHO-07, SHO-09,
//! SHO-12; ADR-0040, ADR-0041): the list of clips, making one from a
//! video's range, changing it, rendering it (`render_short` jobs, F9.1),
//! cancel, delete, and showing its file.
//!
//! A clip plays in the app through the media protocol as `short/<id>`,
//! resolved here from its row, never from a path the webview names.

use crate::download_commands::{job_dto, JobDto};
use crate::engine::EngineState;
use crate::library::{internal, LibraryState};
use crate::library_commands::blocking;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::{AppHandle, Manager, Runtime};
use vv_domain::error::{DomainError, ErrorCode};
use vv_engine::shorts as engine;
use vv_engine::Dirs;
use vv_persistence::jobs::{self, CancelReason, JobKind};
use vv_persistence::library::{repo, Clock, SystemClock};
use vv_persistence::rusqlite::Connection;
use vv_persistence::shorts::{
    self as rows, CaptionConfig, CaptionOverrides, CaptionStyle, Edit, Framing, NewShort, Origin,
    RenderConfig, ShortClip, ShortError,
};
use vv_persistence::transcripts;

fn now() -> i64 {
    SystemClock.now_ms()
}

fn dirs(st: &LibraryState) -> Result<Dirs, DomainError> {
    Ok(Dirs::under(st.get()?.data_dir()))
}

fn wake<R: Runtime>(app: &AppHandle<R>) {
    if let Some(e) = app.try_state::<EngineState>() {
        e.wake();
    }
}

fn short_error(e: ShortError) -> DomainError {
    match e {
        ShortError::NotFound => DomainError::new(ErrorCode::FileMissing, "short-not-found"),
        ShortError::BadRange => DomainError::new(ErrorCode::InputRejected, "short-bad-range"),
        ShortError::BadText => DomainError::new(ErrorCode::InputRejected, "short-bad-title"),
        ShortError::Busy => DomainError::new(ErrorCode::RevisionConflict, "short-busy"),
        ShortError::Db(_) => internal("short-db"),
    }
}

/// One clip on the Shorts screen.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortDto {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub source_item_id: Option<String>,
    /// The source's title now; null when it was deleted (SHO-07).
    pub source_title: Option<String>,
    pub start_ms: i64,
    pub end_ms: i64,
    pub framing: Framing,
    pub position: Option<u16>,
    /// Burned-in captions, when on (F9.3, SHO-08).
    pub captions: Option<CaptionConfig>,
    /// Corrected caption text by transcript segment id.
    pub caption_overrides: CaptionOverrides,
    pub origin: Origin,
    /// draft, queued, rendering, ready, failed, stale.
    pub status: &'static str,
    pub error_code: Option<String>,
    pub size_bytes: Option<i64>,
    /// Media protocol URL of the file, when it is there to play.
    pub url: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub rendered_at: Option<i64>,
    /// The open or last render.
    pub job: Option<JobDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortsDto {
    pub shorts: Vec<ShortDto>,
}

/// `http://vvmedia.localhost/short/<id>` on Windows.
pub fn short_url(id: &str) -> String {
    crate::media_protocol::media_url(&format!("short/{id}"))
}

/// The clip's file, for the media protocol and "Show in folder".
pub fn short_file(c: &Connection, id: &str) -> Option<PathBuf> {
    let s = rows::get(c, id).ok().flatten()?;
    engine::output_path(c, &s)
}

fn last_job(c: &Connection, staging: &std::path::Path, id: &str) -> Option<JobDto> {
    let prefix = format!("render_short:{id}:");
    jobs::list_shown(c, &[JobKind::RenderShort], 500)
        .ok()?
        .into_iter()
        .filter(|j| j.idempotency_key.starts_with(&prefix))
        .max_by_key(|j| (!j.status.is_terminal(), j.created_at, j.id.clone()))
        .map(|j| job_dto(c, staging, &j))
}

pub fn short_dto(c: &Connection, dirs: &Dirs, s: &ShortClip) -> ShortDto {
    let source_title = s
        .source_item_id
        .as_deref()
        .and_then(|id| repo::get_item(c, id).ok().flatten())
        .filter(|i| i.removed_at.is_none())
        .map(|i| i.display_title());
    let file = engine::output_path(c, s);
    ShortDto {
        id: s.id.clone(),
        title: s.title.clone(),
        description: s.description.clone(),
        source_item_id: s.source_item_id.clone(),
        source_title,
        start_ms: s.start_ms,
        end_ms: s.end_ms,
        framing: s.config.framing,
        position: s.config.position,
        captions: s.config.captions.clone(),
        caption_overrides: s.caption_overrides.clone(),
        origin: s.origin,
        status: s.status.as_str(),
        error_code: s.error_code.clone(),
        size_bytes: s.output_size_bytes,
        url: file.map(|_| short_url(&s.id)),
        created_at: s.created_at,
        updated_at: s.updated_at,
        rendered_at: s.rendered_at,
        job: last_job(c, &dirs.staging, &s.id),
    }
}

pub fn shorts_view(c: &Connection, dirs: &Dirs) -> Result<ShortsDto, DomainError> {
    let list = rows::list(c).map_err(short_error)?;
    Ok(ShortsDto {
        shorts: list.iter().map(|s| short_dto(c, dirs, s)).collect(),
    })
}

fn one(c: &Connection, dirs: &Dirs, id: &str) -> Result<ShortDto, DomainError> {
    let s = rows::get(c, id)
        .map_err(short_error)?
        .ok_or_else(|| short_error(ShortError::NotFound))?;
    Ok(short_dto(c, dirs, &s))
}

fn config(
    framing: Framing,
    position: Option<u16>,
    captions: Option<CaptionConfig>,
) -> RenderConfig {
    RenderConfig {
        version: 1,
        framing,
        position,
        captions,
    }
    .normalized()
}

/// Captions must come from a transcript of the clip's own source.
fn check_captions(
    c: &Connection,
    item_id: Option<&str>,
    captions: &Option<CaptionArgs>,
) -> Result<Option<CaptionConfig>, DomainError> {
    let Some(a) = captions else {
        return Ok(None);
    };
    let t = transcripts::get(c, &a.transcript_id)
        .map_err(|_| internal("short-transcript"))?
        .filter(|t| Some(t.origin.item_id.as_str()) == item_id)
        .ok_or_else(|| DomainError::new(ErrorCode::FileMissing, "short-no-transcript"))?;
    Ok(Some(CaptionConfig {
        transcript_id: t.id,
        style: a.style,
    }))
}

/// Captions as the UI sends them.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionArgs {
    pub transcript_id: String,
    pub style: CaptionStyle,
}

/// The source's length, for range checks.
fn source_duration(c: &Connection, s: &ShortClip) -> Option<i64> {
    let a = repo::get_media_asset(c, s.source_asset_id.as_deref()?)
        .ok()
        .flatten()?;
    a.duration_ms
}

#[tauri::command]
pub async fn list_shorts<R: Runtime>(app: AppHandle<R>) -> Result<ShortsDto, DomainError> {
    blocking(app, move |st| {
        let d = dirs(st)?;
        shorts_view(&st.get()?.reader()?, &d)
    })
    .await
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewShortArgs {
    pub item_id: String,
    pub asset_id: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub title: String,
    pub framing: Framing,
    pub position: Option<u16>,
    #[serde(default)]
    pub captions: Option<CaptionArgs>,
}

/// A new draft clip of a range of the item's video file (SHO-02, SHO-03).
#[tauri::command]
pub async fn create_short<R: Runtime>(
    app: AppHandle<R>,
    short: NewShortArgs,
) -> Result<ShortDto, DomainError> {
    blocking(app, move |st| {
        let d = dirs(st)?;
        st.get()?.write(|c| {
            let asset = vv_engine::screen_text::video_asset(c, &short.item_id)
                .filter(|a| a.id == short.asset_id)
                .ok_or_else(|| DomainError::new(ErrorCode::FileMissing, "short-no-video"))?;
            let duration = asset.duration_ms;
            let fp = vv_engine::screen_text::fingerprint(&asset);
            let captions = check_captions(c, Some(&short.item_id), &short.captions)?;
            let s = rows::create(
                c,
                &NewShort {
                    source_item_id: &short.item_id,
                    source_asset_id: &asset.id,
                    source_fingerprint: &fp,
                    duration_ms: duration,
                    start_ms: short.start_ms,
                    end_ms: short.end_ms,
                    title: &short.title,
                    description: None,
                    origin: Origin::Manual,
                    proposal_id: None,
                    config: config(short.framing, short.position, captions),
                },
                now(),
            )
            .map_err(short_error)?;
            Ok(short_dto(c, &d, &s))
        })
    })
    .await
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortEditArgs {
    pub id: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub title: String,
    /// Empty clears it; null keeps it.
    pub description: Option<String>,
    pub framing: Framing,
    pub position: Option<u16>,
    #[serde(default)]
    pub captions: Option<CaptionArgs>,
    /// Replaces all corrections; null keeps them.
    #[serde(default)]
    pub caption_overrides: Option<CaptionOverrides>,
}

/// Changes a clip (SHO-09, SHO-10). Refused while it is being made.
#[tauri::command]
pub async fn update_short<R: Runtime>(
    app: AppHandle<R>,
    short: ShortEditArgs,
) -> Result<ShortDto, DomainError> {
    blocking(app, move |st| {
        let d = dirs(st)?;
        st.get()?.write(|c| {
            let cur = rows::get(c, &short.id)
                .map_err(short_error)?
                .ok_or_else(|| short_error(ShortError::NotFound))?;
            let duration = source_duration(c, &cur);
            let description = short
                .description
                .as_deref()
                .map(|d| Some(d.trim()).filter(|s| !s.is_empty()));
            let captions = check_captions(c, cur.source_item_id.as_deref(), &short.captions)?;
            let s = rows::edit(
                c,
                &short.id,
                &Edit {
                    range: Some((short.start_ms, short.end_ms)),
                    title: Some(&short.title),
                    description,
                    config: Some(config(short.framing, short.position, captions)),
                    overrides: short.caption_overrides.clone(),
                },
                duration,
                now(),
            )
            .map_err(short_error)?;
            Ok(short_dto(c, &d, &s))
        })
    })
    .await
}

/// Queues making the clip's file (F9.1).
#[tauri::command]
pub async fn render_short<R: Runtime>(
    app: AppHandle<R>,
    id: String,
) -> Result<ShortDto, DomainError> {
    let a = app.clone();
    let r = blocking(app, move |st| {
        let d = dirs(st)?;
        st.get()?.write(|c| {
            engine::request(c, &id, now())
                .map_err(|code| DomainError::new(code, "short-render"))?;
            one(c, &d, &id)
        })
    })
    .await;
    wake(&a);
    r
}

/// Cancels the clip's open render; it keeps the file it had.
#[tauri::command]
pub async fn cancel_short<R: Runtime>(
    app: AppHandle<R>,
    id: String,
) -> Result<ShortDto, DomainError> {
    let a = app.clone();
    let r = blocking(app, move |st| {
        let d = dirs(st)?;
        st.get()?.write(|c| {
            let prefix = format!("render_short:{id}:");
            let open: Vec<String> = jobs::list_shown(c, &[JobKind::RenderShort], 500)
                .unwrap_or_default()
                .into_iter()
                .filter(|j| j.idempotency_key.starts_with(&prefix) && !j.status.is_terminal())
                .map(|j| j.id)
                .collect();
            for j in open {
                let _ = jobs::cancel(c, &j, CancelReason::User, now());
            }
            // A job that never started has no handler to settle the clip.
            engine::settle_orphans(c, now());
            one(c, &d, &id)
        })
    })
    .await;
    wake(&a);
    r
}

/// Deletes the clip and its file (the screen asks first). Refused while
/// it is being made.
#[tauri::command]
pub async fn delete_short<R: Runtime>(
    app: AppHandle<R>,
    id: String,
) -> Result<ShortsDto, DomainError> {
    blocking(app, move |st| {
        let d = dirs(st)?;
        st.get()?.write(|c| {
            if let Some((root, rel)) = rows::delete(c, &id).map_err(short_error)? {
                engine::remove_output(c, &root, &rel);
            }
            shorts_view(c, &d)
        })
    })
    .await
}

/// Shows the clip's file in Explorer.
#[tauri::command]
pub async fn reveal_short<R: Runtime>(app: AppHandle<R>, id: String) -> Result<(), DomainError> {
    blocking(app, move |st| {
        let path = short_file(&st.get()?.reader()?, &id)
            .ok_or_else(|| DomainError::new(ErrorCode::FileMissing, "short-file-missing"))?;
        tauri_plugin_opener::reveal_item_in_dir(&path).map_err(|_| internal("reveal-short"))
    })
    .await
}
