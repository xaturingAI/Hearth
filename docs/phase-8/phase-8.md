# Phase 8 (moved up): Steam games without the Steam window (built 2026-12-08)

Plan and the hard limit: `phase-8-plan.md`. The user chose A + B + C.

## A. Installs, updates and verify without the Steam client

`hearth-steam::content`:

- `format`:
  - Steam's symmetric decryption (ECB-encrypted IV, then CBC/PKCS7);
  - chunk decompression: VSZa (zstd), VZa (LZMA, rebuilt as a `.lzma`
    stream for lzma-rs) and zip;
  - Steam's Adler-32 variant;
  - the binary manifest (payload/metadata/signature sections, encrypted
    base64 file names; whitespace inside the base64 is ignored, as .NET
    does).
  - Names with `..` or a leading `/` are refused.
- `install`:
  - `Cdn::discover` (GetServersForSteamPipe), `depot_key`
    (CMsgClientGetDepotDecryptionKey), `manifest` (GetManifestRequestCode
    plus the CDN), `prepare` (Windows depots for the language; DLC depots
    only if owned; inaccessible depots skipped);
  - `run`: 24 chunks in parallel; each chunk is checked on disk by SHA-1
    first and downloaded only if different. That single path covers
    install, update, resume and verify;
  - writes the Steam `appmanifest_<id>.acf` at the end, so the Steam client
    sees the install.
- App: `steam_install` (job with progress, free-space check, refuses while
  the Steam client is updating the same game, rescans afterwards).
  - CLI: `hearth steam install <game> [--library]`,
    `hearth steam verify <game>`.
  - Window: Install with a library picker, progress on the page and in the
    sidebar, Pause (press Install to resume), Update (when Steam's public
    build differs from the installed one), Verify files.

## B. Direct Play (no Steam client) for games without Steam's API

- The library sync checks every installed Steam game for `steam_api*.dll`
  (8 levels deep) and fetches its PICS app info (`appinfo.rs`; multi-part
  replies via `job_multi`). Both are stored in migration 0003
  (`steam_apps`, `installs.uses_steam_api`, `launch_configs.steam_mode`).
- `hearth-runners::launch::steam_direct` builds the command:
  - `c6-shim-env <proton> waitforexitandrun <exe>` in Steam's own
    `compatdata/<appid>`;
  - EAC/BattlEye runtimes passed as in `freebsd-run.sh`;
  - `UMU_ID=umu-<appid>` and `STORE=steam`.
- The game page says how a game starts and why, with a choice of Automatic,
  Through Steam or Directly.

## C. Steam out of sight for games that need it

- `[steam] start_with_hearth` is on by default: Steam starts with `-silent`
  and is restarted every 30 s if it is gone.
- Steam's launch steps (from `GameAction ... changed task to`) show as
  status on the Play button.

## Fixes in this round

- Battle.net (Lutris prefix on /mnt/tank) did not start: Hearth used a new
  empty prefix. Now a program inside a Wine prefix runs in that prefix:
  - `pfx -> .` and Steam layouts are used as-is;
  - plain prefixes get a `pfx` link;
  - a stored Hearth default no longer hides a detected prefix.
  - Tested: Battle.net and its Agent ran.
- Ghostrunner (Epic copy, /mnt/tank/games) ran fine on retest (DXVK
  d3d11). The first try was most likely the first-launch prefix setup.

## Checks (this machine)

- 78 tests; clippy clean.
- Live content checks:
  - Class of '09 manifest decrypted (2,583 files in 1.2 s); 2,915 chunks on
    disk match by SHA-1 (123 differ: files the game rewrote);
  - Undertale installed from scratch: 125.7 MB in about 61-70 s, which is
    the line speed (1.8 MB/s measured separately);
  - the second run fetched 0 bytes;
  - Undertale is now installed in /mnt/tank/SteamLibrary by Hearth.
- Direct Play: Class of '09 (Steam copy) ran from Steam's compatdata through
  c6-shim-env with no Steam client involved.
- Only 3 installed games lack `steam_api` (Class of '09, Invisible
  Apartment, app 4183110). Farlight 84 does use it (found 8 levels deep).

## Limits

- Downloads run while Hearth is open; closing Hearth pauses them.
- No uninstall button yet; no bandwidth limit or queue ordering yet.
- Steam's own launch options are not applied to direct launches.
