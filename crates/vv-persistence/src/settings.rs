//! App settings (SPEC §11.6 `AppSettings`; STATE.md F2.7, F2.8; ADR-0016).
//!
//! One JSON value per key in `app_setting`. Each key has a fixed shape here;
//! a value that does not parse (an older or newer app wrote it, or it was
//! edited by hand) reads as the default instead of failing the app.

use crate::library::{LibraryError, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    /// SPEC §9.7: dark is the default.
    #[default]
    Dark,
    Light,
    /// Follows the operating system.
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum UpdateCheck {
    /// SPEC §9.7: checking by hand is the default.
    #[default]
    Manual,
    Automatic,
}

/// How much of the CPU a local transcription may use (STATE.md F6.6;
/// SPEC AI-A05). Threads per level: `vv_engine::resources::threads`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CpuUse {
    /// Two threads: slower, the PC stays free for other work.
    Light,
    /// Half the cores.
    Balanced,
    /// All cores but one, at most 8 (the speeds measured in F6.2).
    #[default]
    Full,
}

/// Every setting with its value (defaults filled in).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// DATA-05: VideoVault and the tools it runs do not use the network.
    pub offline_mode: bool,
    pub theme: Theme,
    pub update_check: UpdateCheck,
    /// UI language. Only `en` ships today (§9.6).
    pub locale: String,
    /// First run finished or skipped (§9.7).
    pub onboarding_completed_at: Option<i64>,
    /// The legal notice was acknowledged (§9.7 step 2).
    pub legal_ack_at: Option<i64>,
    /// `StorageRoot(kind = managed_media)` new downloads go to (§11.6).
    pub active_download_root_id: Option<String>,
    /// CPU limit for local transcription (F6.6).
    pub transcription_cpu: CpuUse,
    /// Downloads that run at once (§13.3); one of
    /// [`CONCURRENT_DOWNLOADS`]. The rest wait in the queue.
    pub concurrent_downloads: u8,
}

/// Choices for `concurrent_downloads`; the first is the default (§13.3's
/// starting value).
pub const CONCURRENT_DOWNLOADS: &[u8] = &[2, 4, 6, 8];

impl Settings {
    pub fn defaults() -> Self {
        Settings {
            locale: "en".into(),
            concurrent_downloads: CONCURRENT_DOWNLOADS[0],
            ..Default::default()
        }
    }
}

/// A change to one setting. Unknown keys are refused by deserialization.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsPatch {
    pub offline_mode: Option<bool>,
    pub theme: Option<Theme>,
    pub update_check: Option<UpdateCheck>,
    pub locale: Option<String>,
    pub transcription_cpu: Option<CpuUse>,
    pub concurrent_downloads: Option<u8>,
}

/// Locales the UI has messages for.
pub const LOCALES: &[&str] = &["en"];

const OFFLINE: &str = "offline_mode";
const THEME: &str = "theme";
const UPDATE: &str = "update_check";
const LOCALE: &str = "locale";
const ONBOARDING: &str = "onboarding_completed_at";
const LEGAL: &str = "legal_ack_at";
const DOWNLOAD_ROOT: &str = "active_download_root_id";
const TRANSCRIPTION_CPU: &str = "transcription_cpu";
const CONCURRENT: &str = "concurrent_downloads";
const EMBEDDING_API: &str = "embedding_api";
const SUGGEST_API: &str = "suggest_api";
const HIGHLIGHT_API: &str = "highlight_api";

/// The user's embedding API for search by meaning (STATE.md F7.1, SPEC
/// AI-C07, ADR-0035): an OpenAI-compatible `/v1/embeddings`. Saved only
/// after a check answered with vectors of `dims` values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingApi {
    /// Base address, normalized (`http://localhost:11434/v1`).
    pub url: String,
    pub model: String,
    /// Length of the vectors the check got back.
    pub dims: usize,
    /// The API key in the OS credential store, if one was given.
    pub key_ref: Option<String>,
    /// The user agreed that transcript text goes to this address (a host
    /// other than this PC, AI-C07).
    pub remote_allowed: bool,
    pub checked_at: i64,
}

/// The embedding API, if one was set.
pub fn embedding_api(c: &Connection) -> Result<Option<EmbeddingApi>> {
    Ok(read::<Option<EmbeddingApi>>(c, EMBEDDING_API)?.flatten())
}

/// Sets or clears (`None`) the embedding API.
pub fn set_embedding_api(c: &Connection, api: Option<&EmbeddingApi>, now_ms: i64) -> Result<()> {
    write(c, EMBEDDING_API, &api, now_ms)
}

/// The user's chat API for tag suggestions (STATE.md F7.3, SPEC AI-B01,
/// ADR-0037): an OpenAI-compatible `/v1/chat/completions`. Saved only
/// after a check got an answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestApi {
    /// Base address, normalized (`http://localhost:11434/v1`).
    pub url: String,
    pub model: String,
    /// The API key in the OS credential store, if one was given.
    pub key_ref: Option<String>,
    /// The user agreed that item text goes to this address (a host other
    /// than this PC, AI-C07).
    pub remote_allowed: bool,
    pub checked_at: i64,
}

/// The suggestion API, if one was set.
pub fn suggest_api(c: &Connection) -> Result<Option<SuggestApi>> {
    Ok(read::<Option<SuggestApi>>(c, SUGGEST_API)?.flatten())
}

/// Sets or clears (`None`) the suggestion API.
pub fn set_suggest_api(c: &Connection, api: Option<&SuggestApi>, now_ms: i64) -> Result<()> {
    write(c, SUGGEST_API, &api, now_ms)
}

/// The user's chat API for Shorts highlight suggestions (STATE.md F9.4,
/// SPEC §17.5, ADR-0043): its own setting, so tags can stay on a small
/// local model while highlights use a larger one (for example on
/// OpenRouter). Saved only after a check got an answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HighlightApi {
    /// Base address, normalized (`https://openrouter.ai/api/v1`).
    pub url: String,
    pub model: String,
    /// The API key in the OS credential store, if one was given.
    pub key_ref: Option<String>,
    /// The user agreed that transcript text goes to this address (AI-D02).
    pub remote_allowed: bool,
    /// Ask OpenRouter to route only to providers that keep no data
    /// (`provider.zdr` and `data_collection: deny`, AI-D07).
    #[serde(default)]
    pub private_routing: bool,
    pub checked_at: i64,
}

/// The highlight API, if one was set.
pub fn highlight_api(c: &Connection) -> Result<Option<HighlightApi>> {
    Ok(read::<Option<HighlightApi>>(c, HIGHLIGHT_API)?.flatten())
}

/// Sets or clears (`None`) the highlight API.
pub fn set_highlight_api(c: &Connection, api: Option<&HighlightApi>, now_ms: i64) -> Result<()> {
    write(c, HIGHLIGHT_API, &api, now_ms)
}

fn read_raw(c: &Connection, key: &str) -> Result<Option<String>> {
    Ok(
        c.query_row("SELECT value FROM app_setting WHERE key = ?1", [key], |r| {
            r.get(0)
        })
        .optional()?,
    )
}

fn read<T: serde::de::DeserializeOwned>(c: &Connection, key: &str) -> Result<Option<T>> {
    Ok(read_raw(c, key)?.and_then(|v| serde_json::from_str(&v).ok()))
}

fn write<T: Serialize>(c: &Connection, key: &str, value: &T, now_ms: i64) -> Result<()> {
    let json = serde_json::to_string(value).map_err(|_| LibraryError::Invalid("setting"))?;
    c.execute(
        "INSERT INTO app_setting (key, value, updated_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT (key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, json, now_ms],
    )?;
    Ok(())
}

pub fn get(c: &Connection) -> Result<Settings> {
    let d = Settings::defaults();
    Ok(Settings {
        offline_mode: read(c, OFFLINE)?.unwrap_or(d.offline_mode),
        theme: read(c, THEME)?.unwrap_or(d.theme),
        update_check: read(c, UPDATE)?.unwrap_or(d.update_check),
        locale: read::<String>(c, LOCALE)?
            .filter(|l| LOCALES.contains(&l.as_str()))
            .unwrap_or(d.locale),
        onboarding_completed_at: read(c, ONBOARDING)?.flatten(),
        legal_ack_at: read(c, LEGAL)?.flatten(),
        active_download_root_id: read(c, DOWNLOAD_ROOT)?.flatten(),
        transcription_cpu: read(c, TRANSCRIPTION_CPU)?.unwrap_or(d.transcription_cpu),
        concurrent_downloads: read::<u8>(c, CONCURRENT)?
            .filter(|n| CONCURRENT_DOWNLOADS.contains(n))
            .unwrap_or(d.concurrent_downloads),
    })
}

/// Applies `patch` and returns the settings after it.
pub fn update(c: &Connection, patch: &SettingsPatch, now_ms: i64) -> Result<Settings> {
    if let Some(v) = patch.offline_mode {
        write(c, OFFLINE, &v, now_ms)?;
    }
    if let Some(v) = patch.theme {
        write(c, THEME, &v, now_ms)?;
    }
    if let Some(v) = patch.update_check {
        write(c, UPDATE, &v, now_ms)?;
    }
    if let Some(v) = &patch.locale {
        if !LOCALES.contains(&v.as_str()) {
            return Err(LibraryError::Invalid("unknown locale"));
        }
        write(c, LOCALE, v, now_ms)?;
    }
    if let Some(v) = patch.transcription_cpu {
        write(c, TRANSCRIPTION_CPU, &v, now_ms)?;
    }
    if let Some(v) = patch.concurrent_downloads {
        if !CONCURRENT_DOWNLOADS.contains(&v) {
            return Err(LibraryError::Invalid("concurrent downloads"));
        }
        write(c, CONCURRENT, &v, now_ms)?;
    }
    get(c)
}

/// How many downloads may run at once (the scheduler reads it each pass).
pub fn concurrent_downloads(c: &Connection) -> Result<u8> {
    Ok(read::<u8>(c, CONCURRENT)?
        .filter(|n| CONCURRENT_DOWNLOADS.contains(n))
        .unwrap_or(CONCURRENT_DOWNLOADS[0]))
}

pub fn offline_mode(c: &Connection) -> Result<bool> {
    Ok(read(c, OFFLINE)?.unwrap_or(false))
}

pub fn set_legal_ack(c: &Connection, now_ms: i64) -> Result<()> {
    write(c, LEGAL, &Some(now_ms), now_ms)
}

pub fn set_onboarding_done(c: &Connection, now_ms: i64) -> Result<()> {
    write(c, ONBOARDING, &Some(now_ms), now_ms)
}

pub fn set_download_root(c: &Connection, root_id: &str, now_ms: i64) -> Result<()> {
    write(c, DOWNLOAD_ROOT, &Some(root_id), now_ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Database, OpenOptions};

    fn db() -> (tempfile::TempDir, Database) {
        let d = tempfile::tempdir().unwrap();
        let db = Database::open(&d.path().join("s.sqlite"), &OpenOptions::default()).unwrap();
        (d, db)
    }

    #[test]
    fn defaults_then_patch_then_read_back() {
        let (_d, mut db) = db();
        let c = db.writer();
        let s = get(c).unwrap();
        assert_eq!(s, Settings::defaults());
        assert_eq!(s.theme, Theme::Dark);
        assert_eq!(s.update_check, UpdateCheck::Manual);
        assert!(!s.offline_mode);

        let patch: SettingsPatch =
            serde_json::from_value(serde_json::json!({ "offlineMode": true, "theme": "light" }))
                .unwrap();
        let s = update(c, &patch, 5).unwrap();
        assert!(s.offline_mode);
        assert_eq!(s.theme, Theme::Light);
        assert!(offline_mode(c).unwrap());

        set_legal_ack(c, 7).unwrap();
        set_onboarding_done(c, 8).unwrap();
        let s = get(c).unwrap();
        assert_eq!(s.legal_ack_at, Some(7));
        assert_eq!(s.onboarding_completed_at, Some(8));
    }

    #[test]
    fn transcription_cpu_is_kept() {
        let (_d, mut db) = db();
        let c = db.writer();
        assert_eq!(get(c).unwrap().transcription_cpu, CpuUse::Full);
        let p: SettingsPatch =
            serde_json::from_value(serde_json::json!({ "transcriptionCpu": "light" })).unwrap();
        assert_eq!(update(c, &p, 1).unwrap().transcription_cpu, CpuUse::Light);
        assert!(serde_json::from_value::<SettingsPatch>(
            serde_json::json!({ "transcriptionCpu": "turbo" })
        )
        .is_err());
    }

    #[test]
    fn bad_values_read_as_defaults_and_unknown_input_is_refused() {
        let (_d, mut db) = db();
        let c = db.writer();
        c.execute(
            "INSERT INTO app_setting (key, value, updated_at) VALUES ('theme', '\"neon\"', 1)",
            [],
        )
        .unwrap();
        assert_eq!(get(c).unwrap().theme, Theme::Dark);
        assert!(serde_json::from_value::<SettingsPatch>(serde_json::json!({ "x": 1 })).is_err());
        let p = SettingsPatch {
            offline_mode: None,
            theme: None,
            update_check: None,
            locale: Some("xx".into()),
            transcription_cpu: None,
            concurrent_downloads: None,
        };
        assert!(update(c, &p, 1).is_err());
    }

    #[test]
    fn concurrent_downloads_takes_only_the_offered_choices() {
        let (_d, mut db) = db();
        let c = db.writer();
        assert_eq!(get(c).unwrap().concurrent_downloads, 2);
        assert_eq!(concurrent_downloads(c).unwrap(), 2);
        let p: SettingsPatch =
            serde_json::from_value(serde_json::json!({ "concurrentDownloads": 6 })).unwrap();
        assert_eq!(update(c, &p, 1).unwrap().concurrent_downloads, 6);
        assert_eq!(concurrent_downloads(c).unwrap(), 6);
        for bad in [0, 3, 9] {
            let p: SettingsPatch =
                serde_json::from_value(serde_json::json!({ "concurrentDownloads": bad })).unwrap();
            assert!(update(c, &p, 2).is_err());
        }
        assert_eq!(concurrent_downloads(c).unwrap(), 6);
        // A value written by hand that is not a choice reads as the default.
        c.execute(
            "UPDATE app_setting SET value = '5' WHERE key = 'concurrent_downloads'",
            [],
        )
        .unwrap();
        assert_eq!(get(c).unwrap().concurrent_downloads, 2);
    }
}
