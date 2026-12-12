//! Shorts highlight suggestions (STATE.md F9.4; SPEC §7.8 SHO-11, SHO-13,
//! §17.5 AI-D01…AI-D08; ADR-0043): the chat API for Shorts in Settings,
//! "Suggest highlights" for one video (a `suggest_highlights` job), the
//! video's candidates, and accepting (a draft clip) or rejecting one.
//!
//! The API is its own setting, apart from tag suggestions. Its key goes to
//! the OS credential store and never comes back to the webview. A host
//! other than this PC needs the user's agreement (`allowRemote`) after the
//! screen showed what is sent; Offline Mode blocks it.

use crate::download_commands::{job_dto, JobDto};
use crate::engine::EngineState;
use crate::library::{internal, LibraryState};
use crate::library_commands::blocking;
use crate::search_index_commands::secrets;
use serde::Serialize;
use tauri::{AppHandle, Manager, Runtime};
use vv_domain::error::{DomainError, ErrorCode};
use vv_engine::embed::{self, EmbedError, UrlError};
use vv_engine::highlights::{self as engine, Requested};
use vv_engine::Dirs;
use vv_persistence::highlights::{self as rows, Candidate, CandidateState, HighlightError, Run};
use vv_persistence::jobs::{self, JobKind};
use vv_persistence::library::{Clock, SystemClock};
use vv_persistence::rusqlite::Connection;
use vv_persistence::settings::{self, HighlightApi};
use vv_persistence::shorts::{
    self as shorts, CaptionConfig, CaptionStyle, Framing, NewShort, Origin, RenderConfig,
};
use vv_persistence::transcripts;
use vv_secrets::{Secret, SecretRef};

fn now() -> i64 {
    SystemClock.now_ms()
}

fn wake<R: Runtime>(app: &AppHandle<R>) {
    if let Some(e) = app.try_state::<EngineState>() {
        e.wake();
    }
}

/// The chat API for Shorts (never the key itself).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HighlightApiDto {
    pub url: String,
    pub model: String,
    pub has_key: bool,
    /// The address is this PC: text does not leave it, works offline.
    pub local: bool,
    /// OpenRouter is asked to use only providers that keep no data.
    pub private_routing: bool,
    pub checked_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HighlightSettingsDto {
    /// `null` until the user sets and checks one.
    pub api: Option<HighlightApiDto>,
    /// Candidates waiting for a decision in the library.
    pub pending: i64,
}

fn settings_view(c: &Connection) -> HighlightSettingsDto {
    HighlightSettingsDto {
        api: engine::configured(c).map(|a| HighlightApiDto {
            local: embed::is_loopback(&a.url),
            has_key: a.key_ref.is_some(),
            private_routing: a.private_routing,
            url: a.url,
            model: a.model,
            checked_at: a.checked_at,
        }),
        pending: rows::pending_count(c).unwrap_or(0),
    }
}

/// One candidate as the screen shows it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateDto {
    pub id: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub title: String,
    pub reason: String,
    pub quote: String,
    /// The model's own order (AI-D06), 1 first.
    pub rank: i64,
    /// proposed or accepted.
    pub state: CandidateState,
    /// The draft clip an accepted candidate became.
    pub short_id: Option<String>,
}

fn candidate_dto(c: &Candidate) -> CandidateDto {
    CandidateDto {
        id: c.id.clone(),
        start_ms: c.start_ms,
        end_ms: c.end_ms,
        title: c.title.clone(),
        reason: c.reason.clone(),
        quote: c.quote.clone(),
        rank: c.rank,
        state: c.state,
        short_id: c.short_clip_id.clone(),
    }
}

/// The last run: what was sent where, and what came back (AI-D02).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HighlightRunDto {
    pub model: String,
    pub url: String,
    pub local: bool,
    pub error_code: Option<String>,
    pub sent_chars: i64,
    pub requests: i64,
    pub tokens_in: Option<i64>,
    pub tokens_out: Option<i64>,
    /// Answers the model gave / that passed the checks.
    pub proposed: i64,
    pub kept: i64,
    pub created_at: i64,
}

fn run_dto(r: &Run) -> HighlightRunDto {
    HighlightRunDto {
        model: r.model.clone(),
        url: r.provider_url.clone(),
        local: embed::is_loopback(&r.provider_url),
        error_code: r.error_code.clone(),
        sent_chars: r.sent_chars,
        requests: r.requests,
        tokens_in: r.tokens_in,
        tokens_out: r.tokens_out,
        proposed: r.proposed,
        kept: r.kept,
        created_at: r.created_at,
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HighlightOutcome {
    /// A run was queued (or one was already open).
    Queued,
    /// The same question was answered before; nothing was sent (AI-D05).
    Current,
}

/// One video's highlights.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemHighlightsDto {
    pub candidates: Vec<CandidateDto>,
    pub last_run: Option<HighlightRunDto>,
    /// The open or last `suggest_highlights` job of the video.
    pub job: Option<JobDto>,
    /// Only after `suggest_highlights`.
    pub outcome: Option<HighlightOutcome>,
    /// Only after accepting: the new draft clip.
    pub short_id: Option<String>,
}

fn item_view(c: &Connection, dirs: &Dirs, item_id: &str) -> Result<ItemHighlightsDto, DomainError> {
    let list = rows::list(c, item_id).map_err(|_| internal("highlights-list"))?;
    let last = rows::last_run(c, item_id).map_err(|_| internal("highlights-run"))?;
    let job = jobs::list_shown(c, &[JobKind::SuggestHighlights], 500)
        .ok()
        .and_then(|js| {
            js.into_iter()
                .filter(|j| j.item_id.as_deref() == Some(item_id))
                .max_by_key(|j| (!j.status.is_terminal(), j.created_at, j.id.clone()))
        })
        .map(|j| job_dto(c, &dirs.staging, &j));
    Ok(ItemHighlightsDto {
        candidates: list.iter().map(candidate_dto).collect(),
        last_run: last.as_ref().map(run_dto),
        job,
        outcome: None,
        short_id: None,
    })
}

fn dirs(st: &LibraryState) -> Result<Dirs, DomainError> {
    Ok(Dirs::under(st.get()?.data_dir()))
}

fn api_error(e: &EmbedError) -> DomainError {
    match e {
        EmbedError::Stopped => DomainError::new(ErrorCode::Canceled, "highlight-stopped"),
        EmbedError::Failed(code, _) => DomainError::new(*code, "highlight-api"),
    }
}

#[tauri::command]
pub async fn get_highlight_api<R: Runtime>(
    app: AppHandle<R>,
) -> Result<HighlightSettingsDto, DomainError> {
    blocking(app, move |st| Ok(settings_view(&st.get()?.reader()?))).await
}

/// Checks `url` + `model` with one short question and saves them. `key`:
/// `null` keeps the saved key, `""` removes it, anything else replaces it.
/// A host other than this PC is refused with `URL_BLOCKED` unless
/// `allowRemote` (AI-D02), and in Offline Mode with `OFFLINE_MODE`.
#[tauri::command]
pub async fn set_highlight_api<R: Runtime>(
    app: AppHandle<R>,
    url: String,
    model: String,
    key: Option<String>,
    allow_remote: bool,
    private_routing: bool,
) -> Result<HighlightSettingsDto, DomainError> {
    blocking(app, move |st| {
        let store = secrets(st)?;
        let base = embed::normalize_url(&url).map_err(|e| match e {
            UrlError::Invalid => DomainError::new(ErrorCode::InvalidUrl, "highlight-url-invalid"),
            UrlError::Credentials => {
                DomainError::new(ErrorCode::UrlHasCredentials, "highlight-url-credentials")
            }
        })?;
        let model = model.trim().to_owned();
        let (old, offline) = {
            let c = st.get()?.reader()?;
            (
                engine::configured(&c),
                settings::offline_mode(&c).unwrap_or(false),
            )
        };
        let old_key = old.as_ref().and_then(|o| o.key_ref.clone());
        let key_text: Option<String> = match &key {
            Some(k) if k.is_empty() => None,
            Some(k) => Some(k.clone()),
            None => old_key
                .as_deref()
                .and_then(SecretRef::parse)
                .and_then(|r| store.get(&r).ok())
                .map(|s| String::from_utf8_lossy(s.expose()).into_owned()),
        };
        let remote_ok = allow_remote || embed::is_loopback(&base);
        let api = vv_engine::suggest::ChatApi::new(&base, &model, key_text, remote_ok, offline)
            .map_err(|e| api_error(&e))?;
        // Network, with no library connection held.
        engine::check_api(&api, private_routing).map_err(|e| api_error(&e))?;
        let key_ref = match &key {
            None => old_key.clone(),
            Some(k) if k.is_empty() => None,
            Some(k) => Some(
                store
                    .put(&Secret::new(k.as_bytes().to_vec()))
                    .map_err(|_| {
                        DomainError::new(ErrorCode::CookieAccessFailed, "highlight-key-store")
                    })?
                    .as_str()
                    .to_owned(),
            ),
        };
        if key.is_some() {
            if let Some(r) = old_key.as_deref().and_then(SecretRef::parse) {
                let _ = store.delete(&r);
            }
        }
        let cfg = HighlightApi {
            url: base,
            model,
            key_ref,
            remote_allowed: remote_ok,
            private_routing,
            checked_at: now(),
        };
        st.get()?.write(|c| {
            settings::set_highlight_api(c, Some(&cfg), now())
                .map_err(|_| internal("highlight-api-save"))?;
            Ok(settings_view(c))
        })
    })
    .await
}

/// The models `url` offers (`GET {url}/models`), for the model picker.
/// `key`: `null` uses the saved key when `url` is the saved address, `""`
/// sends none. Only the key goes out, no library text, so no agreement is
/// asked; Offline Mode blocks a host other than this PC.
#[tauri::command]
pub async fn list_chat_models<R: Runtime>(
    app: AppHandle<R>,
    url: String,
    key: Option<String>,
) -> Result<Vec<engine::ModelInfo>, DomainError> {
    blocking(app, move |st| {
        let base = embed::normalize_url(&url).map_err(|e| match e {
            UrlError::Invalid => DomainError::new(ErrorCode::InvalidUrl, "highlight-url-invalid"),
            UrlError::Credentials => {
                DomainError::new(ErrorCode::UrlHasCredentials, "highlight-url-credentials")
            }
        })?;
        let (old, offline) = {
            let c = st.get()?.reader()?;
            (
                engine::configured(&c),
                settings::offline_mode(&c).unwrap_or(false),
            )
        };
        let key_text = match key {
            Some(k) => Some(k).filter(|k| !k.is_empty()),
            None => match old.filter(|o| o.url == base).and_then(|o| o.key_ref) {
                Some(r) => {
                    let store = secrets(st)?;
                    SecretRef::parse(&r)
                        .and_then(|r| store.get(&r).ok())
                        .map(|s| String::from_utf8_lossy(s.expose()).into_owned())
                }
                None => None,
            },
        };
        // Network, with no library connection held.
        engine::list_models(&base, key_text.as_deref(), offline).map_err(|e| api_error(&e))
    })
    .await
}

/// Forgets the Shorts chat API and its key. Candidates already made stay.
#[tauri::command]
pub async fn clear_highlight_api<R: Runtime>(
    app: AppHandle<R>,
) -> Result<HighlightSettingsDto, DomainError> {
    blocking(app, move |st| {
        let store = secrets(st)?;
        st.get()?.write(|c| {
            if let Some(r) = engine::configured(c)
                .and_then(|o| o.key_ref)
                .as_deref()
                .and_then(SecretRef::parse)
            {
                let _ = store.delete(&r);
            }
            settings::set_highlight_api(c, None, now())
                .map_err(|_| internal("highlight-api-save"))?;
            Ok(settings_view(c))
        })
    })
    .await
}

/// The video's candidates, last run and job.
#[tauri::command]
pub async fn list_highlights<R: Runtime>(
    app: AppHandle<R>,
    item_id: String,
) -> Result<ItemHighlightsDto, DomainError> {
    blocking(app, move |st| {
        let d = dirs(st)?;
        item_view(&st.get()?.reader()?, &d, &item_id)
    })
    .await
}

/// Queues suggestions for the video from one of its transcripts. `force`
/// asks again even when the same question was answered before.
#[tauri::command]
pub async fn suggest_highlights<R: Runtime>(
    app: AppHandle<R>,
    item_id: String,
    transcript_id: String,
    force: bool,
) -> Result<ItemHighlightsDto, DomainError> {
    let woke = app.clone();
    let r = blocking(app, move |st| {
        let d = dirs(st)?;
        st.get()?.write(|c| {
            let r = engine::request(c, &item_id, &transcript_id, force, now()).map_err(|code| {
                DomainError::new(
                    code,
                    match code {
                        ErrorCode::ModelMissing => "highlight-no-api",
                        ErrorCode::FileMissing => "highlight-no-transcript",
                        _ => "highlight-request",
                    },
                )
            })?;
            let mut v = item_view(c, &d, &item_id)?;
            v.outcome = Some(match r {
                Requested::Queued(_) => HighlightOutcome::Queued,
                Requested::Current => HighlightOutcome::Current,
            });
            Ok(v)
        })
    })
    .await?;
    wake(&woke);
    Ok(r)
}

/// Accepts (a draft clip of its range, SHO-11; rendering is the user's
/// next step) or rejects (never suggested again, AC-68) a candidate.
#[tauri::command]
pub async fn decide_highlight<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    accept: bool,
) -> Result<ItemHighlightsDto, DomainError> {
    blocking(app, move |st| {
        let d = dirs(st)?;
        st.get()?.write(|c| {
            let tx = c.transaction().map_err(|_| internal("highlight-tx"))?;
            let cand = rows::get(&tx, &id)
                .map_err(|_| internal("highlight-get"))?
                .ok_or_else(|| DomainError::new(ErrorCode::FileMissing, "highlight-not-found"))?;
            if cand.state != CandidateState::Proposed {
                return Err(DomainError::new(
                    ErrorCode::RevisionConflict,
                    "highlight-decided",
                ));
            }
            let mut short_id = None;
            if accept {
                let asset = vv_engine::screen_text::video_asset(&tx, &cand.item_id)
                    .ok_or_else(|| DomainError::new(ErrorCode::FileMissing, "short-no-video"))?;
                let fp = vv_engine::screen_text::fingerprint(&asset);
                // Captions on, from the transcript the model read, when it
                // is still there.
                let captions = rows_run_transcript(&tx, &cand)
                    .filter(|t| t.origin.item_id == cand.item_id)
                    .map(|t| CaptionConfig {
                        transcript_id: t.id,
                        style: CaptionStyle::Bold,
                    });
                let s = shorts::create(
                    &tx,
                    &NewShort {
                        source_item_id: &cand.item_id,
                        source_asset_id: &asset.id,
                        source_fingerprint: &fp,
                        duration_ms: asset.duration_ms,
                        start_ms: cand.start_ms,
                        end_ms: cand.end_ms,
                        title: &cand.title,
                        description: (!cand.reason.is_empty()).then_some(cand.reason.as_str()),
                        origin: Origin::AiAccepted,
                        proposal_id: Some(&cand.id),
                        config: RenderConfig {
                            version: 1,
                            framing: Framing::Blur,
                            position: None,
                            captions,
                        }
                        .normalized(),
                    },
                    now(),
                )
                .map_err(|_| DomainError::new(ErrorCode::InputRejected, "highlight-short"))?;
                rows::accept(&tx, &id, &s.id, now()).map_err(decide_error)?;
                short_id = Some(s.id);
            } else {
                rows::reject(&tx, &id, now()).map_err(decide_error)?;
            }
            tx.commit().map_err(|_| internal("highlight-commit"))?;
            let mut v = item_view(c, &d, &cand.item_id)?;
            v.short_id = short_id;
            Ok(v)
        })
    })
    .await
}

fn decide_error(e: HighlightError) -> DomainError {
    match e {
        HighlightError::NotFound => DomainError::new(ErrorCode::FileMissing, "highlight-not-found"),
        HighlightError::Decided => {
            DomainError::new(ErrorCode::RevisionConflict, "highlight-decided")
        }
        HighlightError::Db(_) => internal("highlight-db"),
    }
}

/// The transcript the candidate's run read.
fn rows_run_transcript(c: &Connection, cand: &Candidate) -> Option<transcripts::Transcript> {
    let run = rows::run(c, &cand.run_id).ok().flatten()?;
    transcripts::get(c, &run.transcript_id).ok().flatten()
}
