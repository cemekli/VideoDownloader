//! AI highlight suggestions for Shorts (SPEC §7.8 SHO-11, §11.8, §17.5
//! AI-D01…AI-D08; STATE.md F9.4; ADR-0043).
//!
//! A `suggest_highlights` job (`vv_engine::highlights`) asks the user's
//! chat API for good clip ranges in one transcript, checks every answer
//! and stores only the ones that pass, here. Nothing becomes a clip by
//! itself: accepting a candidate makes a draft [`crate::shorts`] clip,
//! and rendering it is a separate step (AC-68). A rejected range is kept
//! so a later run does not suggest it again.

use crate::shorts::{MAX_MS, MIN_MS};
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HighlightError {
    NotFound,
    /// Accepted or rejected already.
    Decided,
    Db(String),
}

impl From<rusqlite::Error> for HighlightError {
    fn from(e: rusqlite::Error) -> Self {
        HighlightError::Db(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, HighlightError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateState {
    Proposed,
    Accepted,
    Rejected,
}

impl CandidateState {
    pub fn as_str(self) -> &'static str {
        match self {
            CandidateState::Proposed => "proposed",
            CandidateState::Accepted => "accepted",
            CandidateState::Rejected => "rejected",
        }
    }

    fn parse(s: &str) -> CandidateState {
        match s {
            "accepted" => CandidateState::Accepted,
            "rejected" => CandidateState::Rejected,
            _ => CandidateState::Proposed,
        }
    }
}

/// A checked candidate as the engine hands it over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCandidate {
    pub start_ms: i64,
    pub end_ms: i64,
    pub title: String,
    pub reason: String,
    pub quote: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub id: String,
    pub run_id: String,
    pub item_id: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub title: String,
    pub reason: String,
    pub quote: String,
    pub rank: i64,
    pub state: CandidateState,
    pub short_clip_id: Option<String>,
    pub decided_at: Option<i64>,
}

/// One finished run, as recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub id: String,
    pub item_id: String,
    pub transcript_id: String,
    pub provider_url: String,
    pub model: String,
    pub prompt_version: String,
    pub input_fingerprint: String,
    pub error_code: Option<String>,
    pub sent_chars: i64,
    pub requests: i64,
    pub tokens_in: Option<i64>,
    pub tokens_out: Option<i64>,
    pub proposed: i64,
    pub kept: i64,
    pub created_at: i64,
}

impl Run {
    pub fn succeeded(&self) -> bool {
        self.error_code.is_none()
    }
}

/// The fingerprint of one question: prompt, API, model, settings and the
/// exact text sent. The same fingerprint is not asked again (AI-D05).
pub fn fingerprint(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for part in parts {
        h.update((part.len() as u64).to_le_bytes());
        h.update(part.as_bytes());
    }
    h.finalize()
        .iter()
        .take(16)
        .map(|b| format!("{b:02x}"))
        .collect()
}

const RUN_COLS: &str = "id, item_id, transcript_id, provider_url, model, prompt_version, \
     input_fingerprint, error_code, sent_chars, requests, tokens_in, tokens_out, proposed, kept, \
     created_at";

fn run_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Run> {
    Ok(Run {
        id: r.get(0)?,
        item_id: r.get(1)?,
        transcript_id: r.get(2)?,
        provider_url: r.get(3)?,
        model: r.get(4)?,
        prompt_version: r.get(5)?,
        input_fingerprint: r.get(6)?,
        error_code: r.get(7)?,
        sent_chars: r.get(8)?,
        requests: r.get(9)?,
        tokens_in: r.get(10)?,
        tokens_out: r.get(11)?,
        proposed: r.get(12)?,
        kept: r.get(13)?,
        created_at: r.get(14)?,
    })
}

const CAND_COLS: &str = "id, run_id, item_id, start_ms, end_ms, title, reason, quote, rank, \
     state, short_clip_id, decided_at";

fn cand_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Candidate> {
    Ok(Candidate {
        id: r.get(0)?,
        run_id: r.get(1)?,
        item_id: r.get(2)?,
        start_ms: r.get(3)?,
        end_ms: r.get(4)?,
        title: r.get(5)?,
        reason: r.get(6)?,
        quote: r.get(7)?,
        rank: r.get(8)?,
        state: CandidateState::parse(&r.get::<_, String>(9)?),
        short_clip_id: r.get(10)?,
        decided_at: r.get(11)?,
    })
}

/// The item's newest run, finished or failed.
pub fn last_run(c: &Connection, item_id: &str) -> Result<Option<Run>> {
    Ok(c.query_row(
        &format!(
            "SELECT {RUN_COLS} FROM highlight_run WHERE item_id = ?1 \
             ORDER BY created_at DESC, rowid DESC LIMIT 1"
        ),
        [item_id],
        run_row,
    )
    .optional()?)
}

/// Was this exact question answered before (AI-D05)?
pub fn answered(c: &Connection, item_id: &str, fingerprint: &str) -> Result<bool> {
    Ok(c.query_row(
        "SELECT 1 FROM highlight_run WHERE item_id = ?1 AND input_fingerprint = ?2 \
               AND status = 'succeeded' LIMIT 1",
        params![item_id, fingerprint],
        |_| Ok(()),
    )
    .optional()?
    .is_some())
}

/// What a run was: sent, asked and answered.
#[derive(Debug, Clone, Default)]
pub struct RunRecord<'a> {
    pub item_id: &'a str,
    pub transcript_id: &'a str,
    pub provider_url: &'a str,
    pub model: &'a str,
    pub prompt_version: &'a str,
    pub input_fingerprint: &'a str,
    pub error_code: Option<&'a str>,
    pub sent_chars: i64,
    pub requests: i64,
    pub tokens_in: Option<i64>,
    pub tokens_out: Option<i64>,
    pub proposed: i64,
}

/// Records a run and, when it succeeded, its candidates. The item's
/// earlier candidates still waiting for a decision are replaced: the new
/// run is the current answer. Accepted and rejected ones stay.
pub fn save_run(
    c: &Connection,
    r: &RunRecord<'_>,
    candidates: &[NewCandidate],
    now: i64,
) -> Result<Run> {
    let id = crate::library::new_id();
    let kept = if r.error_code.is_some() {
        0
    } else {
        candidates.len() as i64
    };
    c.execute(
        &format!("INSERT INTO highlight_run ({RUN_COLS}, status) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)"),
        params![
            id,
            r.item_id,
            r.transcript_id,
            r.provider_url,
            r.model,
            r.prompt_version,
            r.input_fingerprint,
            r.error_code,
            r.sent_chars,
            r.requests,
            r.tokens_in,
            r.tokens_out,
            r.proposed,
            kept,
            now,
            if r.error_code.is_some() { "failed" } else { "succeeded" },
        ],
    )?;
    if r.error_code.is_none() {
        c.execute(
            "DELETE FROM highlight_candidate WHERE item_id = ?1 AND state = 'proposed'",
            [r.item_id],
        )?;
        for (i, n) in candidates.iter().enumerate() {
            let len = n.end_ms - n.start_ms;
            if !(MIN_MS..=MAX_MS).contains(&len) || n.start_ms < 0 {
                continue;
            }
            c.execute(
                &format!(
                    "INSERT INTO highlight_candidate ({CAND_COLS}) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'proposed', NULL, NULL)"
                ),
                params![
                    crate::library::new_id(),
                    id,
                    r.item_id,
                    n.start_ms,
                    n.end_ms,
                    n.title,
                    n.reason,
                    n.quote,
                    i as i64 + 1,
                ],
            )?;
        }
    }
    c.query_row(
        &format!("SELECT {RUN_COLS} FROM highlight_run WHERE id = ?1"),
        [&id],
        run_row,
    )
    .map_err(Into::into)
}

/// The item's candidates waiting for a decision and the accepted ones, in
/// the model's order (newest run first).
pub fn list(c: &Connection, item_id: &str) -> Result<Vec<Candidate>> {
    let mut st = c.prepare(&format!(
        "SELECT {} FROM highlight_candidate hc JOIN highlight_run r ON r.id = hc.run_id \
         WHERE hc.item_id = ?1 AND hc.state != 'rejected' \
         ORDER BY hc.state = 'accepted', r.created_at DESC, hc.rank, hc.id",
        CAND_COLS
            .split(", ")
            .map(|c| format!("hc.{c}"))
            .collect::<Vec<_>>()
            .join(", ")
    ))?;
    let rows = st.query_map([item_id], cand_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn get(c: &Connection, id: &str) -> Result<Option<Candidate>> {
    Ok(c.query_row(
        &format!("SELECT {CAND_COLS} FROM highlight_candidate WHERE id = ?1"),
        [id],
        cand_row,
    )
    .optional()?)
}

/// Ranges of the item the user rejected or already took (not suggested
/// again, AC-68).
pub fn decided_ranges(c: &Connection, item_id: &str) -> Result<Vec<(i64, i64)>> {
    let mut st = c.prepare(
        "SELECT start_ms, end_ms FROM highlight_candidate \
         WHERE item_id = ?1 AND state != 'proposed' ORDER BY start_ms",
    )?;
    let rows = st.query_map([item_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Pending candidates in the whole library.
pub fn pending_count(c: &Connection) -> Result<i64> {
    Ok(c.query_row(
        "SELECT count(*) FROM highlight_candidate WHERE state = 'proposed'",
        [],
        |r| r.get(0),
    )?)
}

/// Rejects a waiting candidate.
pub fn reject(c: &Connection, id: &str, now: i64) -> Result<()> {
    decide(c, id, CandidateState::Rejected, None, now)
}

/// Marks a waiting candidate accepted as `short_clip_id`.
pub fn accept(c: &Connection, id: &str, short_clip_id: &str, now: i64) -> Result<()> {
    decide(c, id, CandidateState::Accepted, Some(short_clip_id), now)
}

fn decide(
    c: &Connection,
    id: &str,
    state: CandidateState,
    short_clip_id: Option<&str>,
    now: i64,
) -> Result<()> {
    let cur = get(c, id)?.ok_or(HighlightError::NotFound)?;
    if cur.state != CandidateState::Proposed {
        return Err(HighlightError::Decided);
    }
    c.execute(
        "UPDATE highlight_candidate SET state = ?2, short_clip_id = ?3, decided_at = ?4 WHERE id = ?1",
        params![id, state.as_str(), short_clip_id, now],
    )?;
    Ok(())
}

/// One run by id.
pub fn run(c: &Connection, id: &str) -> Result<Option<Run>> {
    Ok(c.query_row(
        &format!("SELECT {RUN_COLS} FROM highlight_run WHERE id = ?1"),
        [id],
        run_row,
    )
    .optional()?)
}
