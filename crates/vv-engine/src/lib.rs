//! VideoVault download engine (STATE.md F3; SPEC §6, §7.5, §13, §14, §20.2;
//! ADR-0021).
//!
//! - [`toolset`]: managed tool health check at start-up (F3.2).
//! - [`ytdlp`]: one yt-dlp run behind its own network guard (F3.3).
//! - [`metadata`]: remote metadata and thumbnail jobs (F3.4).
//! - [`formats`]: quality presets from real format data (F3.5).
//! - [`download`]: download, merge, verification, staging → final (F3.6).
//! - [`captions`]: the site's own captions as a transcript (F6.2).
//! - [`transcribe`]: local transcription with whisper.cpp (F6.2).
//! - [`embed`]: search by meaning, the embedding index (F7.1).
//! - [`resources`]: memory, disk and CPU limits for local AI work (F6.6).
//! - [`storage`], [`storage_move`]: quota, usage and moving a root (F3.9).
//! - [`runtime`]: the scheduler and its worker pools.
//!
//! Process handling is `vv-process`, queue state is
//! `vv-persistence::jobs`, error handling `vv-persistence::classify`.

pub mod auth;
pub mod browsers;
pub mod captions;
pub mod context;
pub mod cookiefile;
pub mod download;
pub mod embed;
pub mod formats;
pub mod highlights;
pub mod meaning;
pub mod metadata;
pub mod models;
pub mod proc;
pub mod resources;
pub mod runtime;
pub mod screen_text;
pub mod shorts;
pub mod storage;
pub mod storage_move;
pub mod suggest;
pub mod toolset;
pub mod transcribe;
pub mod verify;
pub mod worker;
pub mod ytdlp;

pub use context::{Context, Dirs, Events, NoEvents, Store, Tools, WhisperTool};
pub use runtime::Engine;
