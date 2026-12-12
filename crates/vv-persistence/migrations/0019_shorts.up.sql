-- 0019: short clips (SPEC §7.8, §11.8, §13.1; STATE.md F9.1; ADR-0040).
--
-- 1. Two job types: `render_short` (F9.1) and `suggest_highlights` (F9.4).
--    The `job.type` CHECK lists the types, and SQLite cannot change a
--    CHECK with ALTER TABLE. Rebuilding `job` is not possible here either:
--    a migration runs in a transaction with foreign keys on, and dropping
--    `job` would delete the attempts and dependencies that reference it.
--    A CHECK does not change how rows are stored, so the table's SQL is
--    edited in place, the way SQLite documents for such changes (ALTER
--    TABLE, "making other kinds of table schema changes"). Existing rows
--    all pass the wider CHECK. `RESET` reloads the schema for this
--    connection; the CREATE TABLE below changes the schema cookie, so
--    every other connection reloads it too.
PRAGMA writable_schema = ON;
UPDATE sqlite_schema
   SET sql = replace(sql, '''reindex'', ''storage_move''))',
                          '''reindex'', ''storage_move'', ''render_short'', ''suggest_highlights''))')
 WHERE type = 'table' AND name = 'job';
PRAGMA writable_schema = RESET;

-- 2. One row per clip. The source may go away (SHO-07): the clip and its
-- file stay, the links become NULL. `render_config` is the typed, versioned
-- setting the file is (to be) made with; `rendered_key` is the key of the
-- file there now, so a changed setting shows the file is `stale` (SHO-10).
CREATE TABLE short_clip (
    id                     TEXT PRIMARY KEY NOT NULL,
    source_item_id         TEXT REFERENCES library_item (id) ON DELETE SET NULL,
    source_asset_id        TEXT REFERENCES media_asset (id) ON DELETE SET NULL,
    source_fingerprint     TEXT NOT NULL CHECK (length(source_fingerprint) BETWEEN 1 AND 256),
    start_ms               INTEGER NOT NULL CHECK (start_ms >= 0),
    end_ms                 INTEGER NOT NULL,
    title                  TEXT NOT NULL CHECK (length(title) BETWEEN 1 AND 300),
    description            TEXT CHECK (description IS NULL OR length(description) <= 5000),
    origin                 TEXT NOT NULL CHECK (origin IN ('manual', 'ai_accepted')),
    proposal_id            TEXT,
    render_config          TEXT NOT NULL CHECK (json_valid(render_config)),
    caption_overrides      TEXT CHECK (caption_overrides IS NULL OR json_valid(caption_overrides)),
    status                 TEXT NOT NULL CHECK (status IN (
                               'draft', 'queued', 'rendering', 'ready', 'failed', 'stale')),
    error_code             TEXT,
    output_storage_root_id TEXT REFERENCES storage_root (id) ON DELETE SET NULL,
    output_ref             TEXT,
    output_size_bytes      INTEGER CHECK (output_size_bytes IS NULL OR output_size_bytes >= 0),
    rendered_key           TEXT,
    created_at             INTEGER NOT NULL,
    updated_at             INTEGER NOT NULL,
    rendered_at            INTEGER,
    -- SHO-03: 5 s to 3 min.
    CHECK (end_ms - start_ms BETWEEN 5000 AND 180000),
    CHECK ((status = 'failed') = (error_code IS NOT NULL)),
    CHECK ((output_ref IS NULL) = (rendered_key IS NULL))
) STRICT;

CREATE INDEX short_clip_source ON short_clip (source_item_id);
CREATE INDEX short_clip_created ON short_clip (created_at DESC, id);
