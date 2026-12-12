-- Steam without the Steam window (phase-8-plan.md).

-- PICS app info per Steam app (launch entries, depots), as JSON written by
-- hearth-steam. Refreshed when Steam's change number moves.
CREATE TABLE steam_apps (
    appid         INTEGER PRIMARY KEY,
    change_number INTEGER NOT NULL,
    info          TEXT    NOT NULL,
    fetched_at    INTEGER NOT NULL
);

-- 1 = the install contains steam_api*.dll (needs a running Steam client);
-- 0 = it does not; NULL = not checked yet.
ALTER TABLE installs ADD COLUMN uses_steam_api INTEGER;

-- How a Steam game starts: NULL/'auto' (directly when it has no Steam API,
-- else through Steam), 'steam' or 'direct'.
ALTER TABLE launch_configs ADD COLUMN steam_mode TEXT
    CHECK (steam_mode IS NULL OR steam_mode IN ('auto', 'steam', 'direct'));
