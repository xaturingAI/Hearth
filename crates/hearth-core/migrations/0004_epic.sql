-- Epic Games Store (phase-6-plan.md). One row per owned Epic app name,
-- cached from Epic's catalog so a sync only asks about new items.
CREATE TABLE epic_games (
    app_name           TEXT    PRIMARY KEY,   -- = games.provider_game_id
    namespace          TEXT    NOT NULL,
    catalog_item_id    TEXT    NOT NULL,
    title              TEXT    NOT NULL,
    kind               TEXT    NOT NULL DEFAULT 'game'
                       CHECK (kind IN ('game', 'app', 'dlc', 'mod')),
    windows_build      TEXT,                  -- latest Windows build; NULL = not installable on Windows
    requires_ot        INTEGER NOT NULL DEFAULT 0,  -- needs an ownership token at launch
    can_run_offline    INTEGER NOT NULL DEFAULT 1,
    art                TEXT,                  -- JSON {tall, wide, logo, thumb}
    developer          TEXT,
    installed_build    TEXT,                  -- build on disk (install step)
    launch_exe         TEXT,                  -- from the manifest (install step)
    launch_args        TEXT,
    catalog_fetched_at INTEGER NOT NULL
);
