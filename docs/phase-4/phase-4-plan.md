# Phase 4 plan: runners and launching

Acceptance (build prompt §12): a DRM-free Windows game and a custom app
launch from the windows on FreeBSD. The console window is Phase 5, so
here that means the Desktop window, the Mini window and the CLI.

## How each kind of entry starts

| Entry | How | Facts checked on this machine |
|---|---|---|
| Steam game, installed | `steam://rungameid/<appid>` written to `~/.steam/steam.pipe` while Steam runs; otherwise `~/.local/bin/steam-launch <url>` starts Steam with it | Pipe exists while Steam runs; `steam-launch` already uses it for `steam://open/main` |
| Steam game, not installed | `steam://install/<appid>` (Steam's own install dialog; Hearth's own installs are Phase 8) | same |
| Local native program or script | spawned directly | |
| Local URL | `xdg-open <url>` | |
| Local Windows `.exe` | runner: proton-cachyos `proton waitforexitandrun <exe>`, or Wine `wine <exe>`, with a per-game prefix | the proton script needs `STEAM_COMPAT_DATA_PATH`, `STEAM_COMPAT_CLIENT_INSTALL_PATH`, `STEAM_COMPAT_INSTALL_PATH`, `STEAM_COMPAT_LIBRARY_PATHS` (proton lines 327-343, 2576) |

Steamworks games always go through the Steam client: no DRM or anti-cheat
bypass.

## Knowing when a game runs (playtime)

- Processes Hearth starts: Hearth waits on the child. Each game runs in its
  own process group, so "Stop" can end the whole game.
- Steam games: Steam starts each game as
  `reaper SteamLaunch AppId=<appid> -- ...` (seen in
  `~/.steam/steam/logs/gameprocess_log.txt`). Hearth polls for that process
  (`pgrep -U <uid> -f`) every 3 s: it waits up to 3 minutes for the game to
  start, then until it exits. Install-script runs (`Install=1`) don't count.
- Each run is a `play_sessions` row (started_at, ended_at, exit_code). The
  library shows the larger of Steam's playtime and Hearth's own.

## Prefixes and runners

- Per-game prefix: `~/.local/share/hearth/prefixes/<game id>/`. Proton
  puts `pfx/` inside it; Wine uses `pfx/` as `WINEPREFIX`. It's recorded in
  `prefixes` and `launch_configs.prefix_id`.
- Runner choice:
  1. the game's own setting (`launch_configs.runner_id`);
  2. otherwise `config.runners.default`;
  3. otherwise proton-cachyos;
  4. otherwise wine-proton, then wine.
- PE header check: x86 or x86_64. The support table from Phase 1 refuses
  combinations that can't work (32-bit on OpenBSD/NetBSD) before
  launching.
- Logs: `~/.local/state/hearth/logs/<game id>.log` (last run; the
  runner's stdout/stderr).

## Schema

No migration: Phase 1 already has `runners`, `prefixes`,
`launch_configs` and `play_sessions`. `launch_configs.args` and `env` are
JSON, now read with serde_json.

## UI

- The Play button works.
- While a game runs, the button shows "Running" plus "Stop" (games Hearth
  started) or "Running in Steam".
- Game page settings for local entries: runner picker, arguments,
  environment (`KEY=value` lines), prefix folder, last log.
- Mini: a Play button on every row.
- CLI: `hearth launch <appid | local id | title>` waits for the game and
  records the session.

## Not in Phase 4

- gamemode: `bsd-gamemode` needs root; it stays a manual step until a
  privileged helper is decided.
- Pre- and post-launch commands.
- Controller UI (Phase 5).
