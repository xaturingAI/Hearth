# Phase 3: library, artwork, local games (built 2026-12-08)

Plan: `phase-3-plan.md`.

## What was built

- **hearth-steam**
  - `library`: `Player.GetOwnedGames` with app info (name, sort name,
    playtime, last played, icon hash), and `StoreBrowse.GetItems` with
    `include_assets`, in batches of 100. It returns the exact current file
    names and `asset_url_format`, so hashed art paths work. Host:
    `shared.akamai.steamstatic.com/store_item_assets/`. The logo uses the
    classic `.../steam/apps/<appid>/logo.png` (the proto has no logo field).
  - `local` (moved from hearth-platform): `installed()` scans every
    `libraryfolders.vdf` folder. Mounted folders are scanned first. Apps of
    folders that are not reachable are listed as offline.
  - `is_steam_tool()`: Proton, runtimes and redistributables go under
    "Apps and tools".
  - `SteamAuth::session()`: a CM session from the saved refresh token.
- **hearth-core**
  - Migration `0002_library.sql` adds:
    - `games.store_playtime_minutes`, `store_last_played`, `owned` and
      `target`;
    - `installs.offline`;
    - the `art_misses` and `sync_state` tables.
  - `library.rs`:
    - writes: `sync_owned`, `sync_installs`, `set_store_art` (a changed URL
      re-fetches the art), `add_missing_store_art`, `set_user_art` (user
      art wins), `set_unowned_titles`, `add_local`, `remove_local`,
      `set_favorite`;
    - art queue: `art_to_fetch`, `art_cached`, `art_missed`;
    - reads: `games()` returns one row per visible entry with its install
      and art.
- **hearth-art** (new crate):
  - reqwest 0.13 (the same version steam-vent uses), 6 downloads at a time,
    with the User-Agent `Hearth/<ver> (FreeBSD; game launcher)`;
  - writes to a temporary file, then renames it;
  - capsules are stored as 400x600 JPEG thumbnails;
  - 404, 403, 410 or an HTML reply counts as missing, and the URL is not
    retried for 7 days.
- **apps/hearth**
  - `library_sync`:
    1. owned games and store art;
    2. disk scan, with store names and art for disk-only apps;
    3. capsule and icon downloads.
    Hero and logo are fetched when a game page opens.
  - CLI: `hearth library sync`, `hearth library list [--installed]`.
  - Window (`ui/`):
    - sidebar with Library, Add game or app, Accounts, plus sync progress
      and "Refresh library";
    - Library grid (`grid().fluid(170)`, 2:3 art) or list, with search,
      show filter (Games, Installed, Favorites, Apps and tools,
      Everything) and sort (title, recently played, playtime);
    - game page: hero, logo, facts, favorite, store page, open folder,
      custom art per slot (portal file picker via rfd). Play is disabled
      until Phase 4;
    - Add form: name, kind, target (file, .exe, script or URL), arguments
      (quotes respected), working folder;
    - `hearth --mini`: 360x640 list with favorites first, then recently
      played. Menu entry "Hearth Mini".
  - The library syncs automatically when the window opens if the last sync
    is older than 6 hours.
  - Doctor: a "library" section (counts, last sync, art cache size).
  - Debug: `HEARTH_SCREENSHOT=<png> [HEARTH_SCREENSHOT_PAGE=list|accounts|add|game:<appid>]`
    saves the window after 12 s and exits (grim does not work under KDE).

## Checks run (this machine)

- 54 tests pass; clippy `-D warnings` is clean.
- Live sync: 177 owned, 45 installed (+1 on the unmounted /mnt/vault),
  350 images on the first sync, 23 not on the CDN (mostly tools), 15 MB
  cache, about 60 s for a debug build.
- Bug found and fixed in the live run: /mnt/vault comes before /mnt/tank in
  `libraryfolders.vdf`, so tank's games were first marked "drive offline".
  The test now uses that order.
- Screenshots taken with the debug hook:
  - the grid with real capsules and the "Installed" badge;
  - the Farlight 84 page (hero and logo fetched on open, 526 h, 44.5 GB on
    /mnt/tank);
  - the Mini list.
- Scale: a copy of the database with 5,196 entries renders the grid
  (≈200 MB RSS). Scrolling smoothness at that size has not been measured.
  iced has no virtual list; if it stutters, render rows lazily.

## Known limits

- One app (4183110) has no store name or art; it shows a title card.
- Steam playtime is the account's total from the last sync. Hearth's own
  tracking starts in Phase 4.
- Folder scanners for non-Steam games (PE metadata, SteamGridDB) were not
  built. The manual Add form covers local games for now.
