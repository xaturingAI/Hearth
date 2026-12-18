# Phase 8 plan (moved up): Steam games without the Steam window

The user asked on 2026-12-08: Hearth should log in, download and play Steam
games without the Steam client in between, because the hand-off feels slow
and like a launcher for a launcher.

## The hard limit

A game that calls Steam's API (`steam_api.dll` / `steam_api64.dll`)
connects to a running Steam client at start-up. That's how it gets
ownership checks, Steam DRM, achievements, multiplayer sign-in and cloud
saves. Without a client it quits or refuses to start. The only way around
that is a fake client (a Steam emulator such as Goldberg), which is ruled
out: no DRM or anti-cheat bypass.

Count on this machine (2026-12-08, `steam_api*.dll` within 7 levels):

- 28 of 32 installed games need the client, among them Helldivers 2,
  Marvel Rivals, Cyberpunk 2077, the Dark Souls games and Skyrim SE.
- 4 have no `steam_api`: Farlight 84, Class of '09, Yuki, Z.A.T.O.

## What Hearth will do

### A. Install, update and verify without the Steam client

This is the real Steam content protocol, the same as `steamcmd` and
DepotDownloader. It works only for games the account owns.

1. App info (PICS) from the CM: depots for Windows/x64, branches, current
   manifest ids. The account's licenses come from the session.
2. Per depot: the depot decryption key
   (`ContentServerDirectory` / `GetDepotDecryptionKey`), a manifest
   request code, and the CDN server list.
3. Manifest download (zip, protobuf): the file list with chunk SHA-1s.
4. Chunk download from the CDN: AES-256 decrypt, then decompress (VZip
   LZMA or zstd), SHA-1 check. Parallel and resumable.
5. Writes a normal Steam library layout (`steamapps/common/<dir>` plus
   `appmanifest_<id>.acf`), so the Steam client also sees the install.
6. Updates download only changed chunks; Verify re-hashes the files.

UI: an Install button with a size estimate and a free-space check per
drive, a download queue with pause, resume and a bandwidth limit, and
progress in the sidebar.

### B. Direct Play for games without Steam's API

Hearth starts these itself through proton-cachyos, with no Steam involved.
The prefix is Steam's own `compatdata/<appid>`, so saves are shared with
Steam launches. The anti-cheat runtimes (EAC, BattlEye) are passed the same
way our Steam wrapper passes them. The game page shows "Starts directly" or
"Needs Steam running".

Farlight 84 has to be tested first: its login may still go through Steam.

### C. Games that need Steam: keep Steam out of sight

- Steam runs as a hidden background helper: started with `-silent` when
  Hearth starts (already an option), never shown, and restarted if it
  crashes.
- Play is the pipe hand-off, which takes about 1 s once Steam is up.
  Hearth shows Steam's own progress ("updating", "installing",
  "launching") on the game page, read from Steam's console log, so you
  never need Steam's window.

## Open question for the user

- Build A + B + C now, before Phase 5 (console window and controller)?
