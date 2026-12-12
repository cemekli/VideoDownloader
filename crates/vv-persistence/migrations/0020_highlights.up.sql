-- 0020: AI highlight suggestions for Shorts (SPEC §7.8 SHO-11, §11.8,
-- §17.5 AI-D01…AI-D08; STATE.md F9.4; ADR-0043).
--
-- One `highlight_run` per finished `suggest_highlights` job (or failed
-- one): which API and model read which transcript, how much text went
-- there and what came back. `provider_url` is the normalized base address;
-- it never holds a key or credentials (those are refused when it is set).
CREATE TABLE highlight_run (
    id                TEXT PRIMARY KEY NOT NULL,
    item_id           TEXT NOT NULL REFERENCES library_item (id) ON DELETE CASCADE,
    transcript_id     TEXT NOT NULL,
    provider_url      TEXT NOT NULL CHECK (length(provider_url) BETWEEN 1 AND 2048),
    model             TEXT NOT NULL CHECK (length(model) BETWEEN 1 AND 200),
    prompt_version    TEXT NOT NULL,
    input_fingerprint TEXT NOT NULL CHECK (length(input_fingerprint) BETWEEN 1 AND 256),
    status            TEXT NOT NULL CHECK (status IN ('succeeded', 'failed')),
    sent_chars        INTEGER NOT NULL CHECK (sent_chars >= 0),
    requests          INTEGER NOT NULL CHECK (requests >= 0),
    tokens_in         INTEGER CHECK (tokens_in IS NULL OR tokens_in >= 0),
    tokens_out        INTEGER CHECK (tokens_out IS NULL OR tokens_out >= 0),
    -- Answers the model gave and how many of them passed the checks.
    proposed          INTEGER NOT NULL CHECK (proposed >= 0),
    kept              INTEGER NOT NULL CHECK (kept >= 0),
    error_code        TEXT,
    created_at        INTEGER NOT NULL,
    CHECK ((status = 'failed') = (error_code IS NOT NULL))
) STRICT;

CREATE INDEX highlight_run_item ON highlight_run (item_id, created_at DESC);

-- A checked candidate (AI-D03). Only checked ones are stored. `rank` is
-- the model's own order. A rejected range is kept so it is not suggested
-- again (AC-68); an accepted one points at the draft clip it became.
CREATE TABLE highlight_candidate (
    id            TEXT PRIMARY KEY NOT NULL,
    run_id        TEXT NOT NULL REFERENCES highlight_run (id) ON DELETE CASCADE,
    item_id       TEXT NOT NULL REFERENCES library_item (id) ON DELETE CASCADE,
    start_ms      INTEGER NOT NULL CHECK (start_ms >= 0),
    end_ms        INTEGER NOT NULL,
    title         TEXT NOT NULL CHECK (length(title) BETWEEN 1 AND 300),
    reason        TEXT NOT NULL CHECK (length(reason) <= 1000),
    quote         TEXT NOT NULL CHECK (length(quote) BETWEEN 1 AND 1000),
    rank          INTEGER NOT NULL CHECK (rank >= 1),
    state         TEXT NOT NULL CHECK (state IN ('proposed', 'accepted', 'rejected')),
    short_clip_id TEXT REFERENCES short_clip (id) ON DELETE SET NULL,
    decided_at    INTEGER,
    CHECK (end_ms - start_ms BETWEEN 5000 AND 180000),
    CHECK ((state = 'proposed') = (decided_at IS NULL))
) STRICT;

CREATE INDEX highlight_candidate_item ON highlight_candidate (item_id, state, rank);
CREATE INDEX highlight_candidate_run ON highlight_candidate (run_id);
