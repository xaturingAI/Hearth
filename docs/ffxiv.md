# FINAL FANTASY XIV on Hearth

User decisions (2026-12-11):

- **Stage 1 first**: the official Square Enix launcher (`ffxivboot.exe`)
  runs in its own prefix with proton-cachyos (store-launcher model, like
  Battle.net). Stage 2 (Hearth does the login and patching itself) comes later.
- Account type: **Square Enix account** (not Steam-linked), so no Steam
  client is involved.
- Stage 2 may read XIVLauncher (GPL-3.0) source **for protocol facts only**;
  no code copied into Hearth (BSD-2-Clause). Write facts down here with the
  file they came from.
- Passwords (stage 2): ask every time by default; an optional "Save
  password" checkbox (like the official launcher) stores it in the system
  keyring through `hearth-secrets`, never in config/DB/logs. One-time codes
  are never stored.
- **Never mods** for FFXIV (ban risk). No Dalamud, no plugins.

## Do we need wine-xiv-git? No (checked 2026-12-11)

wine-xiv-git (goatcorp) is the wine-tkg build system plus a few patches.
Its FFXIV-related parts, checked against our proton-cachyos 11 source
(`~/src/debug-src/wine-cachyos-*`):

| wine-xiv piece | What it does | Our port |
|---|---|---|
| `ffxiv-launcher-workaround` | old launcher 404 fix | off in their own config (`_ffxivlauncher_fix="false"`); fixed in Wine 4.10. Wine also has its own FFXIV launcher quirk in `dlls/mshtml/mutation.c:1224`. Not needed. |
| `make-HideWineExports-opt-out` | hide Wine's ntdll exports by default | our Wine reads `HKCU\Software\Wine\HideWineExports` (and per-app `AppDefaults`) in `dlls/ntdll/loader.c`; Lutris' official FFXIV installer sets that key to `Y`. **Registry value, no patch.** |
| `proton-ntdll-Strip-gameoverlayrenderer.so` | Steam overlay hang hack | already in our tree (`dlls/ntdll/unix/loader.c:550`). |
| `server-Dynamically-relocate-.exes-by-default-too` | ASLR for .exe images | added for **Dalamud plugin hooks** (goatcorp/wine-xiv-git PR #34). Not needed without mods. Could become an opt-in port patch later if a vanilla bug ever needs it. |
| `do-not-prompt-for-mono-install` | silence mono prompt | Proton handles mono itself. Not needed. |
| `implement-unix-pid-maps-in-winedbg` | winedbg debugging command | debugging only. Not needed. |
| esync/fsync/staging/GE build options | Linux sync + patch sets | Linux-only (futex); we use ntsync. Not portable as-is. |

Conclusion: **no wine-xiv patch is needed for unmodded FFXIV.** Use
proton-cachyos; Hearth sets `HideWineExports=Y` in the FFXIV prefix.

### Licence

- The wine-xiv-git repository has **no licence file** (GitHub reports
  `license: null`). Without one, the repo's own scripts are not licensed for
  reuse.
- The patches change Wine, which is LGPL-2.1-or-later, so a patch only makes
  sense under that licence, the same as our port. Two were written by
  individual contributors (Marc-Aurel Zent, Jade Macho); one comes from
  Proton (Rémi Bernon, CodeWeavers), and we already have it.
- If we ever take one in, it must be the trivial ones (a 3-line removal for
  relocation), written by us in our port's patch files with credit to the
  original PR, or taken from Wine upstream once merged. Do not copy the
  wine-tkg scripts.

## Stage 1 facts

- Official installer: `https://download.finalfantasyxiv.com/inst/ffxivsetup.exe`
  (redirects to `gdl.square-enix.com/ffxiv/inst/ffxivsetup.exe`; also the
  URL in Lutris' "Official" installer by GloriousEggroll). Checked 2026-12-11:
  28,269,384 bytes, Last-Modified 2025-11-28, PE32+ x86-64 GUI,
  sha256 `2a4ed21ace2eb947f5ccd107c30f9326f44fdb9b9cc20580b1306c8ebd816f97`.
- Default game location (Lutris): `drive_c/Program Files (x86)/SquareEnix/FINAL FANTASY XIV - A Realm Reborn/`,
  launcher `boot/ffxivboot.exe`, game `game/ffxiv_dx11.exe`.
- Lutris also writes `Documents/My Games/FINAL FANTASY XIV - A Realm Reborn/FFXIV.cfg`
  with `CutsceneMovieOpening 1` (skips the opening movie, a known Wine
  trouble spot). Verify on our build before copying.
- Test status: see "Test log" below.

## Test log

- 2026-12-11 run 1: `ffxivsetup.exe` -> "An error has occurred (3)".
  Cause: our port dropped the empty folders of Proton's prefix template,
  so the prefix had no %TEMP% (PLAN.md item 34). Fixed in the port.
- 2026-12-11 run 2 (scratch prefix repaired by hand): InstallShield
  (`Temp\TempInstaller\ffxivinstaller.exe`, 32-bit, + `ISBEW64.exe`) shows
  its pages and installs. User picked `/mnt/tank/games/SquareEnix/FINAL FANTASY XIV - A Realm Reborn`
  (Z: path): `boot/` (27 MB, 2019 files: ffxivboot(64), ffxivlauncher(64),
  ffxivupdater(64), ffxivconfig, CEF `libcef.dll`) + empty `game/`.
  The launcher is CEF (Chromium), not IE as older notes said.
- 2026-12-11 run 3: `HideWineExports=Y` set, `boot/ffxivboot.exe` started.
  First start is slow: boot updates itself (`Documents/My Games/FINAL FANTASY XIV - A Realm Reborn/downloads/ffxivupdater.exe`)
  and **installs Microsoft Edge WebView2 159** into the prefix
  (`MicrosoftEdgeWebview2Setup.exe`); the current launcher
  (`ffxivlauncher64.exe`) draws with WebView2, not CEF. Then: **sign-in
  page shown** (user confirmed). Stage 1 works on proton-cachyos.
- RAM with the sign-in page open: **60 msedgewebview2 processes, ~2.9 GB
  RSS summed** (shared pages counted more than once, so real use is lower,
  but far above a normal WebView2 app's ~6-10 processes). To check:
  respawn loop (GPU process?) vs normal; try
  `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` (e.g. `--disable-gpu`) and
  measure. Hearth should close the launcher's WebView2 once the game runs
  if the launcher leaves it alive.

## Stage 1 plan (for the user's OK)

1. **Port**: rebuild proton-cachyos `_2` with the prefix-folder fix
   (PLAN.md 34). User runs the commands.
2. **Hearth prefix repair**: when Hearth prepares any prefix, create any
   folder of the runner's `files/share/default_pfx` that is missing
   (fixes prefixes 197-200 and future ones; never deletes anything).
3. **FFXIV as a launcher-backed game** (first of the store-launcher model):
   - prefix `~/.local/share/hearth/prefixes/ffxiv` (the test prefix moves
     there; it already has WebView2 and the updated boot files);
   - Install: download `ffxivsetup.exe` from the official URL over HTTPS,
     check it is a PE x86-64 file, log its sha256, run it; the user picks
     the folder in the installer;
   - Import: point Hearth at an existing `.../FINAL FANTASY XIV - A Realm Reborn`
     folder (the one on /mnt/tank) instead of reinstalling;
   - set `HideWineExports=Y` in the prefix (as Lutris does);
   - Play runs `boot/ffxivboot.exe` (the launcher logs in and patches);
     Hearth tracks `game/ffxiv_dx11.exe` for running state + playtime.
4. **No mods for FFXIV**: Mods/loader/LOOT pages hidden for it; Wine tools
   stay (they do not touch game files).
5. **WebView2 RAM**: measure and, if a flag helps without breaking login,
   apply it to this prefix only.
6. Docs + status.md; tests for detection/import and the prefix repair.

Stage 2 (own login/patching) waits until stage 1 is done.

- 2026-12-11 23:0x: **the launcher saves patches in the prefix's
  `%TEMP%\SquareEnix\FINAL FANTASY XIV Online\downloads\ffxivpatch\...`**
  (1.4 GB per patch file), then applies them into `game/`. The test prefix
  sat on /tmp (tmpfs, RAM, 8 GB), so the download was stopped
  (`wineserver -k`; closing the window leaves `ffxivupdater.exe` and 60
  WebView2 processes running in the background) and the prefix moved to
  `~/.local/share/hearth/prefixes/ffxiv` (cp -Rp, identical but
  `config_info` path). Rule for Hearth: an FFXIV prefix must live on a
  disk with room for the patch files (tens of GB during first install),
  never on tmpfs; Hearth should warn if it is.
- User had added a local entry (id 201, "XIVLauncher", ffxivlauncher64.exe,
  no prefix). Changed in the DB (backup library.sqlite3.bak-2026-12-11-ffxiv):
  title "FINAL FANTASY XIV Online", target `boot/ffxivboot.exe`, runner
  proton-cachyos, prefix ~/.local/share/hearth/prefixes/ffxiv, working dir
  default (boot/).
- 2026-12-11: Play from Hearth -> "file access failed during version check
  20428 199900 3". Cause (my DB change): working dir cleared -> Hearth sets
  STEAM_COMPAT_INSTALL_PATH/LIBRARY_PATHS = `boot/`, Proton maps `S:` there
  (proton `try_get_game_library_dir`), launcher runs as `S:\ffxivboot.exe`
  and cannot reach `..\game` (error 3 = path not found). Fixed by setting
  the entry's working dir to the FFXIV root (S: = root, as in the working
  test). Hearth to-do: local Windows games need a "game folder" (the S:
  root) separate from the exe folder, or no S: drive at all; the FFXIV
  provider sets it to the install root.
