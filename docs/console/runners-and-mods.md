# Runner downloads (FreeBSD builds only) and the mod manager

## Runner downloads — `hearth-runners::catalog`, `hearth runners`

- Sources: `[runners] repos = [...]` in `~/.config/hearth/config.toml`:
  http(s) FreeBSD pkg repo URLs (`<url>/packagesite.pkg`) or folders
  (a local repo, or a folder of `.pkg` files incl. `All/`).
- Only ports Hearth knows are offered (`emulators/proton-cachyos`,
  `emulators/wine-proton`), only when the package ABI fits this machine
  (`FreeBSD:<major ≤ host>:<same arch>`). Linux builds (GE-Proton tarballs
  etc.) are never offered on FreeBSD.
- Install: download to `<runners>/.<name>.pkg.part` (size must equal the
  repo's `pkgsize`), read `+COMPACT_MANIFEST` from the file (name, version,
  abi must match the repo entry), unpack only `/usr/local/<runner dir>` with
  bsdtar, check `files/bin/wine` is a FreeBSD ELF (OSABI 9), move to
  `~/.local/share/hearth/runners/<name>-<version>/`, record
  `hearth-runner.json`, add to the runner table. Any failure removes it all.
- The repo's `sum` is a hash of package metadata (not of the file); pkg
  signatures are not checked yet (trust = HTTPS + the checks above).
- A runner chosen for a Steam game is used when Hearth starts it directly;
  through Steam, Steam's own compatibility-tool choice applies.
- Kernel modules (ntsync, winesud) still come from the system package.

Verified 2026-12-10: `pkg repo` of the user's packages served over local
HTTP; `hearth runners install proton-cachyos-11.0.20261015_1` downloaded
448 MB, unpacked 1.0 GB; the relocated `wine` created a prefix and ran
`cmd /c ver` in 7.6 s (ntsync on).

## Mod manager — `crates/hearth-mods`, `hearth mods`, console Manage → Mods

- Staging `~/.local/share/hearth/mods/<game id>/staging/<mod>/`, unpacked
  with bsdtar (zip/7z/rar/tar.*). One wrapper folder is unwrapped unless the
  game has a folder of that name; Bethesda games map onto `Data/`.
- Deploy: priority order (later wins), hard links on the same filesystem,
  else symlinks; replaced game files go to `backup/`; `deployed.json` lists
  every file; undeploy removes only files still ours (same inode / our
  symlink) and restores backups; `Plugins.txt` written for Skyrim SE,
  Fallout 4, Fallout NV, Oblivion (base plugins first), user's own restored.
- FOMOD installers open a chooser (console + Desktop; see nexus.md); the
  headless CLI still refuses them. Nexus Mods (nxm://,
  API key or SSO) is the next step and needs the user's choice of login.
- Verified: unit tests (priority, reorder, exact vanilla restore, user edits
  kept, FOMOD refused) and a scratch game: 2 files hard-linked, vanilla
  restored exactly.

## Console: Manage screen (X / Square, `M`, or the "Manage" pill)

Sections Mods / Wine tools / Runner (←→), items ↑↓, A confirm, LB/RB move a
mod's priority, B back. Wine tools: winecfg, regedit, control, file manager,
stop all, 12 common verbs (output shown on screen). Runner: per-game choice
+ FreeBSD downloads from the configured sources with progress.
