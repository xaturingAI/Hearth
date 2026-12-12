# Phase 3 plan: library, artwork, local games

Acceptance (build prompt §12): a real library renders in the Desktop grid
and the Mini list. Here: the user's 177 Steam games plus installed games
from every Steam library on every drive, plus manual entries, with artwork.

## What the user will see

- **Desktop window** gets a sidebar: Library · Accounts (the Phase 2 card).
- **Library**: grid of portrait capsules (600x900), lazily loaded, plus a
  list view. Search as you type; filters: installed / all, store,
  category; sort by title, recently played, playtime.
  Each tile: art, title, "Installed" badge, playtime.
- **Game page** (click a tile): hero backdrop, logo, playtime, install
  folder and size if installed, store link. The Play/Install button is
  shown but disabled until Phase 4 (launching).
- **Mini window**: `hearth --mini`: 360x640 list (icon, title, installed,
  playtime), search, favorites first, then recently played.
- **Add game/app**: pick an executable, `.exe`, script or URL; title,
  category, args, env, working dir; choose art files per slot.
- **CLI**: `hearth library sync` (refresh from Steam + disks),
  `hearth library list [--installed]`.

## How the data is gathered (all real services)

1. **Owned games**: `Player.GetOwnedGames` (already used in Phase 2), now
   with `include_appinfo = true`: appid, name, playtime_forever,
   rtime_last_played, img_icon_url. Source:
   `steammessages_player.steamclient.proto` in steam-vent-proto-steam.
2. **Artwork filenames**: `StoreBrowse.GetItems` with
   `data_request.include_assets = true`, in batches of ~100 appids. Returns
   `StoreItem.Assets` (`asset_url_format`, `library_capsule`,
   `library_hero`, `library_logo`, `header`). This gives exact current
   filenames, including the hashed ones newer games use, so no guessing
   CDN paths. Base host: `shared.akamai.steamstatic.com/store_item_assets/`
   (confirmed from a live response before coding it in).
   Fallback for delisted apps: the classic
   `.../steam/apps/<appid>/library_600x900.jpg`; then a generated
   placeholder (title on a colour from the appid). SteamGridDB: optional
   key in config, Phase 3b if wanted.
3. **Installed games**: move `steam_local` from hearth-platform to
   hearth-steam; read every `libraryfolders.vdf` library, every
   `appmanifest_*.acf` (StateFlags, installdir, SizeOnDisk, LastUpdated).
   Unmounted libraries (`/mnt/vault/p1`) are shown as "drive offline", not
   as uninstalled.
4. **Manual entries**: `games` rows with provider `local`, art slots in
   `artwork` with source `user`.

## Artwork cache

- New crate `hearth-art` (named in the build prompt §4): fetch with
  `reqwest` (rustls, already in the tree through steam-vent), at most 6
  parallel downloads, honest User-Agent `Hearth/<ver> (FreeBSD)`, ETag /
  Last-Modified revalidation after 30 days, no re-fetch of 404s for 7 days.
- Files: `~/.cache/hearth/art/steam/<appid>/<slot>.<ext>`; capsules also
  saved as a 300x450 thumbnail (`image` crate) so the grid stays fast.
- `artwork` table rows record url, cache_path, size, fetched_at. User art
  always wins over store art.

## Schema changes

Migration `0002`: none needed for games/artwork/installs (the Phase 1
tables already have them). Adds:
- `games.store_playtime_minutes INTEGER` and `games.store_last_played
  INTEGER`: Steam's own numbers. 0001 only has `play_sessions` (Hearth's
  own tracking, Phase 4); the UI shows the larger of the two.
- `art_misses(url TEXT PRIMARY KEY, until INTEGER)` for the 404 back-off.

## New dependencies (FreeBSD notes)

| Crate | Why | FreeBSD |
|---|---|---|
| reqwest 0.12 (rustls) | CDN downloads | already built here via steam-vent |
| image 0.25 (jpeg, png) | thumbnails, decoding | pure Rust |
| iced `image` feature | show art | same renderer as now (wgpu/Vulkan) |
| rfd 0.15 (xdg-portal) | file pickers for "Add game" | portal over D-Bus; falls back to a text path field if no portal runs |

## Order of work

1. hearth-steam: owned games with appinfo, StoreBrowse assets, local scan
   (moved); `hearth library sync|list`. Test against the real account.
2. hearth-art: fetch, cache, thumbnails, misses. Unit tests with a local
   HTTP server.
3. Window: sidebar, grid + list (virtualised by rows), search/filter/sort,
   game page. Mini window.
4. Add game/app dialog and custom art.
5. Doctor: library counts and art cache size. Docs, status, tests, clippy.

## Not in Phase 3

Launching, playtime tracking (Phase 4), installs (Phase 8), controller UI
(Phase 5), Epic/GOG (6/7).
