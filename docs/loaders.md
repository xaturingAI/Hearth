# Mod loaders (script extenders, me3)

Started 2026-12-11 (WHAT-NEXT section D1).

## What Hearth does

- Knows SKSE64, SKSE VR, F4SE, F4SE VR, SFSE (`crates/hearth-mods/src/loaders.rs`;
  facts from each official page, cited there).
- Detects them in the game folder: loader exe, runtime dll
  (`skse64_1_7_104.dll` = game 1.7.104), the loader's own version (PE),
  and the game exe's version. Mismatch = Play refuses with a clear reason.
- `check` reads the official page for the current build. The current
  SKSE/F4SE/SFSE builds are only on Nexus Mods ("Do not directly link to
  these files"), so Hearth downloads them through its Nexus support;
  SKSE VR / F4SE VR still have direct .7z links (`direct_link`).
- Installs extender archives as **game-folder mods** (`Mod::game_dir`):
  loader + dll next to the game's exe, `Data/...` into Data, `src/`
  dropped. Exact undo (deploy manifest, `:game/` paths); a hand-installed
  copy is backed up and restored; a newer build replaces the older one.
- Play: Steam starts these games (steam_api), so Steam must run the
  loader. Hearth puts one hook into the game's Steam launch options, once,
  while Steam is closed (Steam rewrites `localconfig.vdf` on exit):
  `sh '<data>/steam-hook.sh' <appid> %command%`. The hook swaps the game
  exe for the loader only when `<data>/steam-hook/<appid>` exists (on/off
  never touches Steam again) and logs to `<data>/steam-hook.log`.
  localconfig.vdf is edited surgically (one value), backed up first.
- Non-Steam Bethesda entries (GOG, by hand): Proton starts the loader
  directly. The on/off switch is per appid (shared with a Steam copy).
- UI: Mods page box (status, "Play starts it", check, Get it from Nexus);
  console Manage list item; CLI `hearth mods <g> loader
  status|on|off|check|unhook`.

## Tested

- Unit: runtimes/versions/page parsing, status, archive root, full deploy
  cycle (install, replace with newer, undo restores the hand-installed
  loader), localconfig edit (surgical, escaping, existing options kept),
  hook script (FreeBSD sh and Linux bash: swap, pass-through, spaces).
- Real (read-only): the user's SKSE 2.3.1 found, matches game 1.7.104;
  official page says 2.3.1 is current. Fallout 4 1.11.240: F4SE not
  installed. Hearth refused to edit launch options while Steam ran.
- Not yet: a real Play of Skyrim through the hook (needs Steam closed
  once, user's OK).

## me3 (built 2026-12-11)

- MIT/Apache-2.0. Games: darksouls3 (Game/DarkSoulsIII.exe), sekiro,
  eldenring, armoredcore6, nightreign (`crates/mod-protocol/src/game.rs`).
- Its Linux CLI rebuilds Steam's compat-tool command and reads
  /proc/mounts: not a fit for FreeBSD. Plan: the same Steam hook swaps the
  game exe for the Windows `me3.exe launch -g <game> -p <profile>` inside
  Proton (needs hook `arg=` lines). Profiles: `.me3` TOML.
- Rules: me3 blocks official online servers by default (keep it); Hearth
  never sets `disable_arxan` (anti-tamper) and warns about profiles that do.

Built: `crates/hearth-mods/src/me3.rs` (games, profile writer, refused
options), `apps/hearth/src/me3.rs` (install from the GitHub release into
`<data>/tools/me3/<tag>/`, hook file with `arg=` lines, profile at
`<data>/me3/<appid>/hearth.me3` rewritten before every Play). With me3 on,
`GameLayout::loader_reads_mods` makes deploy keep the game folder vanilla.
CLI `hearth mods <g> me3 status|install|on|off|profile`; Mods page box;
console item. me3 v0.13.0 installed for the user (tools folder only).
Not yet: a real Play (user's DS3 is modded by hand; turn on only on a game
the user picks). mod_root no longer unwraps FromSoftware content folders
(`mod`, `parts`, `chr`, ...).

## One-click extender install (2026-12-11)

"Download and install" (Mods page, console, `loader pick|get`): the
official page's build for the player's game version (`builds`,
`build_for_game`), the Steam file of that build on Nexus
(`pick_nexus_file`: MAIN before OLD_VERSION, never GOG/VR/ARCHIVED), then
Hearth's Nexus download pipeline; `loaders::after_install` turns "Play
starts it" on. Real check: Fallout 4 1.11.240 -> F4SE 0.7.9 file 407709.

## Not supported yet

Dark Souls (PTDE 211420 / Remastered 570940) and Dark Souls II (SotFS
335300): me3 does not support them; their loaders need research first
(user asked 2026-12-11).
