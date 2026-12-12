CREATE TABLE accounts (
    id           INTEGER PRIMARY KEY,
    provider     TEXT    NOT NULL,              -- 'steam', 'epic', 'gog'
    account_id   TEXT    NOT NULL,              -- provider's user id
    display_name TEXT,
    state        TEXT    NOT NULL DEFAULT 'signed_out'
                 CHECK (state IN ('signed_out', 'signed_in', 'expired')),
    secret_ref   TEXT,                          -- key in hearth-secrets, never the token
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL,
    UNIQUE (provider, account_id)
);

CREATE TABLE games (
    id                 INTEGER PRIMARY KEY,
    provider           TEXT    NOT NULL,        -- 'steam', ..., 'local'
    provider_game_id   TEXT    NOT NULL,        -- appid, or a uuid for local entries
    title              TEXT    NOT NULL,
    sort_title         TEXT,
    category           TEXT    NOT NULL DEFAULT 'game'
                       CHECK (category IN ('game', 'app', 'emulator', 'tool', 'media')),
    account_id         INTEGER REFERENCES accounts(id) ON DELETE SET NULL,
    needs_store_client INTEGER NOT NULL DEFAULT 0, -- 1 = Steamworks etc.: start the client first
    favorite           INTEGER NOT NULL DEFAULT 0,
    hidden             INTEGER NOT NULL DEFAULT 0,
    added_at           INTEGER NOT NULL,
    updated_at         INTEGER NOT NULL,
    UNIQUE (provider, provider_game_id)
);

CREATE TABLE scan_roots (                       -- drives/folders to look in
    id      INTEGER PRIMARY KEY,
    path    TEXT    NOT NULL UNIQUE,
    kind    TEXT    NOT NULL CHECK (kind IN ('steam_library', 'folder')),
    enabled INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE installs (
    id           INTEGER PRIMARY KEY,
    game_id      INTEGER NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    path         TEXT    NOT NULL,
    scan_root_id INTEGER REFERENCES scan_roots(id) ON DELETE SET NULL,
    exe_path     TEXT,
    pe_arch      TEXT    CHECK (pe_arch IN ('x86', 'x86_64', 'unknown')),
    size_bytes   INTEGER,
    version      TEXT,                           -- buildid for Steam
    source       TEXT    NOT NULL
                 CHECK (source IN ('steam_manifest', 'scan', 'manual', 'hearth')),
    detected_at  INTEGER NOT NULL,
    UNIQUE (game_id, path)
);

CREATE TABLE runners (
    id          INTEGER PRIMARY KEY,
    kind        TEXT    NOT NULL CHECK (kind IN ('native', 'wine', 'wine_proton_bsd',
                        'proton_cachyos', 'proton_linux', 'linuxulator', 'custom')),
    name        TEXT    NOT NULL,
    version     TEXT,
    path        TEXT    NOT NULL UNIQUE,
    is_default  INTEGER NOT NULL DEFAULT 0,
    detected    INTEGER NOT NULL DEFAULT 1,     -- 0 = added by the user
    added_at    INTEGER NOT NULL
);

CREATE TABLE prefixes (
    id           INTEGER PRIMARY KEY,
    path         TEXT    NOT NULL UNIQUE,
    runner_id    INTEGER REFERENCES runners(id) ON DELETE SET NULL,
    wine_version TEXT,                           -- version that last updated it
    arch         TEXT    CHECK (arch IN ('win64', 'wow64', 'win32')),
    shared       INTEGER NOT NULL DEFAULT 0,
    created_at   INTEGER NOT NULL
);

CREATE TABLE launch_configs (                    -- per-game overrides
    game_id          INTEGER PRIMARY KEY REFERENCES games(id) ON DELETE CASCADE,
    runner_id        INTEGER REFERENCES runners(id) ON DELETE SET NULL,
    prefix_id        INTEGER REFERENCES prefixes(id) ON DELETE SET NULL,
    via_store_client INTEGER NOT NULL DEFAULT 0, -- 1 = steam://rungameid/<appid>
    args             TEXT,                       -- JSON array of strings
    env              TEXT,                       -- JSON object, e.g. {"DXVK_HUD":"fps"}
    working_dir      TEXT,
    pre_launch       TEXT,                       -- command, run with the game's env
    post_launch      TEXT,
    gamemode         INTEGER NOT NULL DEFAULT 1  -- turn on bsd-gamemode while running
);

CREATE TABLE artwork (
    id         INTEGER PRIMARY KEY,
    game_id    INTEGER NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    slot       TEXT    NOT NULL CHECK (slot IN ('icon', 'capsule', 'hero', 'logo', 'header', 'video')),
    source     TEXT    NOT NULL CHECK (source IN ('store', 'steamgriddb', 'user', 'generated')),
    url        TEXT,
    cache_path TEXT,
    width      INTEGER,
    height     INTEGER,
    fetched_at INTEGER,
    UNIQUE (game_id, slot, source)
);

CREATE TABLE play_sessions (
    id         INTEGER PRIMARY KEY,
    game_id    INTEGER NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    runner_id  INTEGER REFERENCES runners(id) ON DELETE SET NULL,
    started_at INTEGER NOT NULL,
    ended_at   INTEGER,                          -- NULL while running or after a crash
    exit_code  INTEGER
);

CREATE TABLE collections (
    id   INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE
);

CREATE TABLE collection_games (
    collection_id INTEGER NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
    game_id       INTEGER NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    PRIMARY KEY (collection_id, game_id)
);

CREATE INDEX games_title      ON games (sort_title, title);
CREATE INDEX installs_game    ON installs (game_id);
CREATE INDEX sessions_game    ON play_sessions (game_id, started_at);
