# Phase 6 plan: Epic Games Store (sign-in, library, install, launch)

Status: **6a + 6b built 2026-12-12** (sign-in, library, art). 6c–6e next.

## Decisions (2026-12-12)

- User approved the plan and chose **automatic browser sign-in**: Epic's
  device authorization. Only some Epic clients may start it (live check:
  the launcher client gets `unsupported_grant_type`), so step 1 uses the
  Fortnite Switch client (`98f7e42c…`, EpicResearch `auth_clients.md`) and
  the session is swapped for a launcher session with an exchange code, then
  the Switch session is ended. Fallback: the code way (Legendary style).
- Live answers recorded: `deviceAuthorization` returns `user_code`,
  `device_code`, `verification_uri_complete`
  (`https://www.epicgames.com/activate?userCode=…`), `expires_in` 600,
  `interval` 10; polling before confirmation gives
  `errors.com.epicgames.account.oauth.authorization_pending`; a bad device
  code gives `errors.com.epicgames.common.oauth.invalid_grant`.

## Built (6a + 6b)

- `crates/providers/hearth-epic`: `Client` (device sign-in, code sign-in,
  refresh, verify, exchange code, end session), `library` (library items
  with paging, Windows assets, catalog, Legendary's filters, art picks).
- `apps/hearth/src/epic.rs`: saved sign-in (refresh token only, key
  `epic:session`), one refresher per process, library sync into `games`
  (`provider='epic'`) with catalog cache in `epic_games`.
- Accounts page Epic card (`ui/epic.rs`): notice once, Sign in with Epic
  Games → browser → Hearth notices → verifies with Epic → loads games.
  Code way, Cancel, Sign out, ended sign-in shown as "sign in again".
- CLI `hearth epic status|login|code|logout|sync`; `--doctor` Epic line.
- Art jobs now carry their store (cache under `art/epic/…`).


Goal: Hearth signs into Steam *and* Epic at the same time, shows Epic games
in the same library (greyed when not installed), installs them, and plays
them through proton-cachyos with Epic's own auth arguments. Same bar as the
rest of Hearth: as close to 100% working as we can get before moving on.

## Where the facts come from

Legendary (GPL-3.0, read for facts only, no code copied):
`legendary/api/egs.py`, `legendary/core.py`, `README.md`.

| Fact | Value | Source |
|---|---|---|
| OAuth token | `POST https://account-public-service-prod03.ol.epicgames.com/account/api/oauth/token`, form, HTTP Basic with the launcher client, `token_type=eg1` | egs.py `start_session` |
| Grants | `authorization_code` (`code`), `refresh_token`, `exchange_code` | egs.py |
| Login page | `https://www.epicgames.com/id/login?redirectUrl=` + url-encoded `https://www.epicgames.com/id/api/redirect?clientId=<launcher id>&responseType=code`; page shows JSON with `authorizationCode` | egs.py `get_auth_url`, README |
| Session check | `GET …/account/api/oauth/verify` | egs.py |
| Library | `GET https://library-service.live.use1a.on.epicgames.com/library/api/public/items?includeMetadata=true`, paged by `responseMetadata.nextCursor` | egs.py |
| Assets | `GET https://launcher-public-service-prod06.ol.epicgames.com/launcher/api/public/assets/Windows?label=Live` | egs.py |
| Manifest URL | `…/launcher/api/public/assets/v2/platform/Windows/namespace/{ns}/catalogItem/{id}/app/{app}/label/Live` | egs.py |
| Catalog (title, art, attributes) | `GET https://catalog-public-service-prod06.ol.epicgames.com/catalog/api/shared/namespace/{ns}/bulk/items?id=…` | egs.py |
| Launch token | `GET …/account/api/oauth/exchange` → `code` | egs.py `get_game_token` |
| Ownership token | `POST https://ecommerceintegration-public-service-ecomprod02.ol.epicgames.com/ecommerceintegration/api/public/platforms/EPIC/identities/{account}/ownershipToken`, form `nsCatalogItemId={ns}:{id}`; only when catalog `customAttributes.OwnershipToken == "true"` | egs.py, core.py `prepare_download` |
| Launch args | `-AUTH_LOGIN=unused -AUTH_PASSWORD=<code> -AUTH_TYPE=exchangecode -epicapp=<app> -epicenv=Prod [-epicovt=<file>] -EpicPortal -epicusername=<name> -epicuserid=<id> -epiclocale=<lang> -epicsandboxid=<ns> [-epicdeploymentid=…]` | core.py `get_launch_parameters` |

This is Epic's **unofficial** launcher API (the launcher's own client id).
Hearth shows the own-risk notice once, as the hard rules ask.

## Steps (one at a time, each finished and shown before the next)

**6a. Sign-in (backend + Accounts UI + CLI).** (built) New crate
`crates/providers/hearth-epic`: auth client, token refresh, session verify.
Refresh token only goes into `hearth-secrets` (never a password; tokens
redacted in logs). UI: an Epic card next to Steam on Accounts (desktop and
console Manage), showing signed-in name, sign out, re-sign-in. CLI:
`hearth epic status|login|logout`.

How the user signs in, two ways behind one switch:
- **A. Browser + code (default, works today, no new deps).** Hearth asks
  before opening the default browser at the login page. After sign-in Epic
  shows a small JSON page; the user copies it (or just the code), Hearth
  reads the clipboard / paste box, pulls out `authorizationCode` and signs in.
- **B. Built-in sign-in window (later, needs your OK).** A small WebKitGTK
  helper that catches the redirect and signs in with no copy step. Needs
  `pkg install webkit2-gtk_41` (not installed) and a new crate. Only worth it
  if A feels clunky to you.

**6b. Library.** `hearth library sync` also pulls Epic: library items +
assets + catalog (title, cover art from `keyImages`, `OwnershipToken`,
`CanRunOffline`). Rows go in `games` with `provider='epic'` (the schema
already allows it). Epic and Steam copies of the same game show as two
entries with a store badge (merging is a later choice). Greyed art when not
installed, like Steam.

**6c. Find existing installs.** Pick up Epic games already on disk:
folders with `.egstore/*.manifest`, Legendary/Heroic `installed.json`, and an
Epic Games Launcher inside a Wine prefix (`LauncherInstalled.dat`). Add-folder
in the UI checks for `.egstore`.

**6d. Launch.** Play runs the game exe through proton-cachyos in its own
prefix (`~/.local/share/hearth/prefixes/epic/<app>`), with the auth args
above; the `.ovt` file goes to `~/.cache/hearth/epic/` and is deleted after.
Hearth is the parent process, so Stop and playtime work like local games.
Offline play when `CanRunOffline` is true and the network is down.
EAC titles follow the same winesud path as on Steam.

**6e. Install / update / verify / uninstall.** Hearth's own downloader:
Epic's binary/JSON manifest parser, chunk download from the CDN list in the
manifest response, zlib + SHA-1 checks, resume, shown in the Downloads tab.
Biggest step; done last so you can sign in and play installed games first.

## Dependencies (FreeBSD notes)

None new for 6a–6e with sign-in way A. Everything is already in the
workspace and builds here: `reqwest 0.13`, `serde_json`, `url`, `base64`,
`flate2 1.1` (zlib chunks), `sha1 0.10`, `tokio`, `rusqlite`.
Way B would add WebKitGTK (pkg `webkit2-gtk_41`) and a binding crate; asked
separately.

## Schema change (migration `0004_epic.sql`)

`epic_games`: app name, namespace, catalog id, title, kind
(game/app/dlc/mod), latest Windows build, requires_ot, can_run_offline,
art JSON, developer, installed build / launch exe / args (install step),
catalog_fetched_at. See the migration file.
Accounts use the existing `accounts` table (`provider='epic'`).

## How we prove it is 100%

- Unit tests on recorded, redacted JSON (token, library page with cursor,
  assets, catalog), the login-code parser (whole JSON page, bare code, junk),
  launch-arg building (with and without `.ovt`, offline), manifest parser on
  a real manifest file.
- Live tests only with `HEARTH_TEST_EPIC=1`: sign in, refresh after a
  restart, library count matches the Epic website, sign out removes the token.
- End to end on this machine with your account: sign in from the window,
  see your Epic games, install one small free game, Play, Stop, playtime
  recorded. Screenshots of each screen.
- `cargo build && cargo test && cargo clippy --workspace --all-targets -D warnings`
  and `hearth --doctor` gains an Epic line.

## Questions for you

1. OK to start with 6a using sign-in way A (browser + copy the code)?
2. Do you already have Epic games on disk anywhere (Heroic, Legendary, or the
   Epic launcher in Wine)? That decides how much 6c matters.

## After the first real sign-in (2026-12-12)

User signed in; first sync listed ~1,570 Epic items, mostly Unreal Engine
marketplace content, many repeated (one app name per engine version).
Changes (migration `0005_tags.sql`, `games.tag`):
- **One entry per catalog item** (`library::pick_entry`): 747 entries.
- **Unreal Engine tag** (`unreal_engine`): category under
  `asset-format/game-engine/unreal-engine`, a release with
  `compatibleApps: UE_*`, namespace `ue`, or Epic's `engines` category
  (UT Editor, ARK ModKit). **Fab asset tag** (`fab_asset`): `asset-format…`
  or `type/format-item` (Unity/FBX packs, "… Format Audience"). Both are
  category tool and hidden unless `[library] show_unreal_engine = true`
  (library note "Show them", Epic card checkbox, tab "Unreal Engine & Fab").
  Live result: 448 Unreal + 13 Fab hidden, 285 games + Discord shown.
- **Games owned on two stores show once** (`library::one_per_title`, title
  compared without punctuation/™): installed copy, then most played, then
  Steam. "Also on Epic" on the tile, "Epic + Steam" in the list,
  `[library] show_duplicates` to list every copy. Console and Mini always
  show one copy. Live: 10 games merged (BioShock ×3, Fallout: New Vegas,
  Destiny 2, Borderlands 2, …).
- **Store filter** in the library: All stores / Steam / Epic Games /
  Added by you.

## 6c–6e built (2026-12-12, later)

- `hearth-epic::manifest`: binary manifests (v13–v24; v22+ ChunksV5 paths
  with `plain`/secret part, header v4 chunks), old JSON manifests (number
  blobs, big-endian GUID words), chunk files (zlib, SHA-1 checked).
  Encrypted manifests/chunks are refused with a clear message (none seen
  yet). Facts from Legendary `models/manifest.py`, `chunk.py`,
  `json_manifest.py`, `core.py`.
- `hearth-epic::install`: size or full SHA-1 check, chunk downloads in
  first-use order (8 at a time, cache with cap), `.hearthpart` then
  rename, executable bit, removed-file list for updates.
- App `epic_install.rs`: Install (folder `<root>/<title>`, root in
  `[epic] install_root`, default `~/Games/Epic`), Update (changed files by
  SHA-1 vs saved manifest), Verify (full), Link (existing folder: full
  check + repair; the player's own entry for that folder hands over
  playtime, settings and Wine prefix, then is hidden), Uninstall (only
  manifest files, empty folders; prefix/saves kept). Manifests kept in
  `<data>/epic/manifests/`. Free-space check before writing.
- Play: proton-cachyos like local games, args = manifest launch command +
  Legendary's Epic args (exchange code, `.ovt` when required, offline
  start with an empty code when `CanRunOffline`), working dir = exe folder.
  `-AUTH_PASSWORD` is redacted in printed commands.
- UI: Install / Change… / "I already have it on a drive…", Update,
  Verify files, Uninstall… (confirm), Downloads entries (source Epic),
  launch settings for Epic games, "Hide from library" on every game and a
  Hidden view with "Show again".
- CLI: `hearth epic install|update|verify|link|uninstall`.
- Tested live: Minit installed (105 MB, 62 s), verified, uninstalled
  (only game files removed), reinstalled and played (user got in-game).
  Minit's start crash ("Async Event: HTTP … oCameraInit") is the game's
  dead camera server (minit.camera now redirects to minitgame.com); fix
  per game: env `http_proxy`/`https_proxy=http://127.0.0.1:9` (set for
  Minit). 20XX (JSON manifest) and Ghostrunner link: see status.md.
