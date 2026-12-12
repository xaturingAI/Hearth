# Phase 4: runners and launching (built 2026-12-08)

Plan: `phase-4-plan.md`.

## What was built

- **hearth-runners**
  - `pe`: PE header check (x86 or x86_64) and Windows-program detection by
    extension.
  - `launch`:
    - `build()` turns an entry into a `LaunchSpec`:
      - URL: `xdg-open`;
      - native program or script: run directly (must be executable);
      - `.exe`: proton-cachyos `proton waitforexitandrun` or Wine with
        `WINEPREFIX`, refused early when the support table says no
        (32-bit on NetBSD/OpenBSD);
    - `pick_runner()` order: the game's choice, the config default, then
      proton-cachyos, wine-proton, wine, custom;
    - `parse_env()`.
- **hearth-core**
  - `runners()`, `launch_config()` / `save_launch_config()` (args and env
    stored as JSON via serde_json), `ensure_prefix()`;
  - `session_start()` / `session_end()`, `hearth_minutes()`.
  - No schema change.
- **apps/hearth**
  - `launch.rs`:
    - `plan()`:
      - Steam game installed: `steam://rungameid/<appid>`;
      - Steam game on an unmounted drive: a clear error;
      - Steam game not installed: `steam://install/<appid>`;
      - local entry: the command built by `hearth-runners`, with a
        per-game prefix in `~/.local/share/hearth/prefixes/<id>`;
    - `run()`:
      - Steam URL: written to `~/.steam/steam.pipe` (opened with
        O_NONBLOCK; ENXIO means Steam is not running, so Hearth runs
        `steam-launch <url>` instead);
      - Steam games are followed by the
        `reaper SteamLaunch AppId=<id> --` process (3 s poll, up to
        3 minutes to start);
      - local games are spawned in their own process group, with
        stdout/stderr in `~/.local/state/hearth/logs/<id>.log`;
    - `stop()`: SIGTERM to the process group, plus `wineserver -k` for the
      prefix.
  - CLI:
    - `hearth launch <appid | local id | title>`: waits for the game and
      records the session;
    - `hearth library add <title> <target> [args]`.
  - Window:
    - Play / Install in Steam / Running / Stop on the game page;
    - launch settings for local entries: runner picker, arguments, working
      folder, environment editor (`KEY=value` lines);
    - "Open prefix folder" and "Open last log";
    - launch errors shown on the page;
    - Mini: ▶ on every playable row, and a running indicator.
  - Debug: `HEARTH_DEBUG_PLAY=<id>` presses Play at start, together with
    `HEARTH_SCREENSHOT`.

## Proton outside Steam: what had to be set (found by testing)

1. Plain `proton waitforexitandrun game.exe` crashed in Proton's
   `steam.exe`: `err:steamclient:steamclient_call Access violation in
   steamclient_init`. lsteamclient loads the Linux `steamclient.so`, which
   only works through the libc6 shim (`c6-shim-env`) that our Steam
   compat-tool wrapper adds.
   - Fix: `UMU_ID=hearth-<id>` (Proton's own non-Steam path, proton lines
     2539-2551). The game then starts through `umu.exe` and lsteamclient is
     never loaded.
2. Then `vrclient_main.c:61 assert(!status)`, OpenVR failing for the same
   reason.
   - Fix: `WINEDLLOVERRIDES=vrclient,vrclient_x64=` and
     `DISABLE_VK_LAYER_VALVE_steam_overlay_1=1`, the same as
     `freebsd-run.sh`.
   - The user's own `WINEDLLOVERRIDES` is appended, not replaced.

## Checks run (this machine)

- 64 tests pass; clippy `-D warnings` is clean.
- Custom app (a shell script with arguments):
  - from the CLI: arguments arrive, the output is in the log, and the
    session is recorded (2 s, exit 3);
  - from the Mini window's ▶: the same.
- DRM-free Windows game: Class of '09 (Ren'Py, no steam_api DLL), as a
  local entry through proton-cachyos with a new Hearth prefix.
  - Prefix created; `umu.exe` started the game.
  - The game's own log: OpenGL 4.6 on the GTX 1060 (NVIDIA 580), and it
    found the Xbox controller.
  - Started from the CLI and from the Desktop window (screenshot: Running
    plus Stop).
  - Stop ended it; the session was recorded.
  - Tested in a scratch copy of the database, not the real library.
- The game keeps running when the Hearth window closes (own process group).

## Fix after the user's first Steam Play (2026-12-08)

- The user reported that Play started the game, but Hearth stayed on
  "Waiting for Steam". No session was recorded: the
  `reaper SteamLaunch AppId=` process match never hit from FreeBSD.
- Hearth now reads Steam's own record in `~/.steam/steam/logs/console_log.txt`
  ("Game process added : AppID <id>" / "Game process removed: AppID <id>"):
  - it follows the file from the offset at Play;
  - only whole lines are read;
  - a restarted (shorter) log is read again from the start;
  - it polls every 1 s.
  Tests use lines copied from this machine's log.
- When Hearth has to start Steam it passes `-silent` (tray, no window).
  `/usr/local/bin/steam` passes its arguments to the Linux client
  (`*ARGV`).
- New option on Accounts, "Start Steam in the background when Hearth opens"
  (`[steam] start_with_hearth`): Play is then instant and no Steam window
  shows.

## Not tested / known limits

- Steam log watching has passed only its unit tests. The next real Play is
  the live check.
- If Hearth closes while a game runs, that session keeps `ended_at` NULL
  and does not count towards playtime.
- gamemode (needs root) and pre/post-launch commands are not done.
