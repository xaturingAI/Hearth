# Phase 1 plan: Foundation (for approval before any code)

Source of truth for the product: `../../game-launcher-build-prompt.md`.
Decisions made 2026-12-07:

- **One account.** Hearth runs Steam (linux-steam-utils) and every game as
  the desktop user (`nohearth`), not a separate `nohearth-games` account.
  Why: with two accounts, game audio cannot reach the user's
  PipeWire/PulseAudio (falls back to raw OSS), and games cannot be traced or
  debugged from the desktop session. Accepted trade-off: LSU disables the
  sandbox of Steam's web browser, so Steam can read the user's home. Hearth
  shows this once on first start (Section 10 of the build prompt: honest
  notices).
- Steamworks games (Farlight 84, Helldivers 2, Marvel Rivals) need the Steam
  client running; Hearth starts it, it never bypasses it.
- Runner for Windows games: our native `proton-cachyos`
  (`/usr/local/proton-cachyos`), plus system Wine / wine-proton.

## Goal and acceptance criteria

`hearth --doctor` prints, with a clear ok / warn / missing per line:

1. OS: name, release, arch (`uname`), and on NetBSD the two Wine sysctls
   (`vm.user_va0_disable`, `machdep.user_ldt`) with the fix command.
2. Runners: proton-cachyos (path, version from its `version` file), wine,
   wine-devel, wine-proton (pkg + PATH), custom dirs from config.
3. Our stack on FreeBSD: `ntsync` and `winesud` loaded (kldstat),
   `/dev/ntsync`, `/dev/winesud`, linprocfs at `/compat/linux/proc`
   (wineserver's fast memory path), mac_priority + `realtime` group membership,
   `bsd-gamemode` state.
4. Steam: LSU installed (`/usr/local/steam-utils`), the Steam home of the
   **current user** (`~/.steam/steam`), every library from
   `libraryfolders.vdf`, and a **warning if Steam data or a library is owned
   by another user** (the old two-account setup), with the migration commands.
5. GPU / Vulkan: physical devices and driver names through the Vulkan loader.
6. Controller backends: `/dev/input/event*` readable, SDL3 library present,
   kernel drivers loaded (`hgame`, `xb360gp`, `ps4dshock`, `usbhid`).
7. Paths: config/data/cache dirs (XDG), the SQLite DB opens and migrates.

Also done in Phase 1: workspace, core models, SQLite schema + migrations,
TOML config, secrets crate (no store logins yet), tracing with redaction,
unit tests, `docs/phase-1.md`.

## Workspace (Phase 1 crates only)

```
launcher/
├─ Cargo.toml              # workspace
├─ crates/
│  ├─ hearth-core/         # models, DB + migrations, config, events
│  ├─ hearth-platform/     # OS detection, sysctl, mounts, kld, groups, paths
│  ├─ hearth-secrets/      # keyring + encrypted-file fallback
│  └─ hearth-runners/      # Runner trait + detection only (no launching yet)
├─ apps/hearth/            # binary: CLI (--doctor, --mode later)
└─ docs/
```

Later crates (steam, art, input, theme, UI) are added in their own phases.

## Dependencies and FreeBSD notes

Versions are pinned when added (`cargo add`), at the newest release that
builds on FreeBSD 15.1 amd64 with the pkg `rust`. "Verify" = I will build it
here before relying on it.

| Crate | Use | FreeBSD notes |
|---|---|---|
| tokio (rt-multi-thread, macros, process, fs) | async runtime | mio uses kqueue on FreeBSD; well supported |
| clap (derive) | CLI flags | pure Rust |
| serde, toml | config files | pure Rust |
| rusqlite (bundled) | SQLite | compiles sqlite3 C with base clang; no pkg dep |
| tracing, tracing-subscriber | logging | pure Rust |
| thiserror, anyhow | errors | pure Rust |
| directories | XDG paths | treats the BSDs like Linux (XDG) |
| libc | sysctlbyname, getmntinfo, getgrouplist, kldfind | FreeBSD bindings are first-class in libc |
| keyring (secret-service backend) | refresh tokens | needs a running Secret Service (gnome-keyring / KeePassXC) over D-Bus; verify the BSD target gates and pick the pure-Rust zbus backend over libdbus |
| chacha20poly1305, rand | encrypted-file fallback (key in a 0600 file) | pure Rust |
| ash (loaded) | Vulkan device list for --doctor | dlopens `libvulkan.so.1` at runtime (vulkan-loader pkg); no build-time C dep |
| keyvalues-parser | `libraryfolders.vdf`, `appmanifest_*.acf` | pure Rust; verify it handles Steam's escaping |

Deliberately **not** in Phase 1: reqwest/rustls (no network yet), iced/winit
(no UI yet), sdl3 (detected, not linked), notify (theme hot reload is Phase 5).
No dependency needs a C library outside FreeBSD base or pkg.

## SQLite schema (migration 1)

Migrations are numbered SQL files applied in order; `PRAGMA user_version`
records the last one. Every connection sets `journal_mode=WAL` and
`foreign_keys=ON`. Times are Unix seconds (INTEGER).

```sql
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
```

Settings and themes stay in TOML (`~/.config/hearth/config.toml`), not in
the DB.

## One-account migration (later phase, user runs the privileged steps)

Not part of Phase 1 code; `--doctor` only detects the situation and prints
these. Moving Steam from `nohearth-games` to `nohearth`:

1. Quit Steam. Copy the Steam home: `~nohearth-games/.steam`,
   `~nohearth-games/.local/share/Steam` (wherever `~/.steam/steam` points)
   into `~nohearth/`, then `lsu-bootstrap` + `steam` as `nohearth`.
2. The library `/mnt/tank/SteamLibrary` is owned by `nohearth-games`: either
   `chown -R nohearth` it, or give both users a shared group with write access.
   Prefixes in `steamapps/compatdata/<appid>` move with it.
3. Steam login and Steam Guard need doing once more as the new user.

## Before coding (user)

- Install Rust: `sudo pkg install rust` (cargo comes with it).
- Approve or change the dependency list and the schema above.
