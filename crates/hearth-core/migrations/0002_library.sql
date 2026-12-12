-- Phase 3: store playtime, offline drives, local entries, art back-off.

-- Steam's own playtime/last-played numbers (minutes, Unix seconds). Hearth's
-- tracking (play_sessions, Phase 4) is separate; the UI shows the larger.
ALTER TABLE games ADD COLUMN store_playtime_minutes INTEGER;
ALTER TABLE games ADD COLUMN store_last_played INTEGER;
-- 1 = the store account owns it; 0 = only found on disk (shared, tools).
ALTER TABLE games ADD COLUMN owned INTEGER NOT NULL DEFAULT 0;

-- 1 = the drive holding this install is not mounted right now.
ALTER TABLE installs ADD COLUMN offline INTEGER NOT NULL DEFAULT 0;

-- What a local/manual entry starts: an executable, script, .exe or URL.
ALTER TABLE games ADD COLUMN target TEXT;

-- Art URLs that failed (404 etc.); not retried before `until`.
CREATE TABLE art_misses (
    url   TEXT    PRIMARY KEY,
    until INTEGER NOT NULL
);

-- Steam's numbers come from the last library sync.
CREATE TABLE sync_state (
    provider  TEXT    PRIMARY KEY,
    synced_at INTEGER NOT NULL
);
