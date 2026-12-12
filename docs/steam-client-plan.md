# Hearth's own Steam client (Steamworks games with no Steam process)

Status: **M1 built and tested 2026-12-12** (user approved the plan and M1). M2 next.

## Goal (user's words, 2026-12-12)

"User opens Hearth, picks a game, Hearth does the Steam DRM check to make
sure they own it, Hearth starts the game. No hand-off to Steam, no Steam
running in the background." Hearth is a native Steam client in Rust for the
BSDs.

## The line we keep

- Every answer a game gets comes **from Valve's servers for the signed-in
  account**: ownership (Valve's app ownership ticket, CM message 857),
  SteamID, licences/DLC, auth and encrypted app tickets, stats and
  achievements, cloud saves.
- **Never**: fake or cache-forge ownership, strip/decrypt DRM out of game
  files, patch game binaries, emulate a Steam that is not signed in, or
  spoof anti-cheat.
- **EAC / BattlEye / other anti-cheat titles stay on the hidden Steam
  client** (Track B): making anti-cheat accept a non-Valve client is
  anti-cheat bypass, and it risks the user's account.
- The own-risk notice for unofficial clients already shown at sign-in
  covers this; Hearth adds one line for it.

## How games reach a Steam client today (facts, this machine)

- Game → `steam_api(64).dll` → Proton's `lsteamclient.dll` (Windows side)
  → `lsteamclient.so` (FreeBSD side, our port) → `dlopen`
  `"$HOME/.steam/sdk64/steamclient.so"` (string in the binary) and uses its
  `CreateInterface` and `Steam_BGetCallback` (both required: "unable to
  load …" otherwise).
- `~/.steam/sdk64` → `steam/linux64` (the Linux Steam client under LSU).
- So the seam is: a `steamclient.so` that `lsteamclient` loads. Hearth
  builds its own, native FreeBSD, in Rust.

## Architecture

```
game.exe ─ steam_api64.dll ─ lsteamclient (Proton) ─ dlopen ─▶ hearth-steamclient.so (Rust cdylib)
                                                                  │ unix socket, one per game
                                                                  ▼
                                                    Hearth (window or `hearth steamd`)
                                                    one CM connection (steam-vent), the account
                                                                  │
                                                                  ▼
                                                           Valve's servers
```

- **One CM connection**: Steam allows one client session per account; a
  second login kicks the first ("logged in elsewhere"). So the game's
  `steamclient.so` does not log in itself; it asks Hearth over a socket
  (`$XDG_RUNTIME_DIR/hearth-steam.sock`). If the window is closed, Play
  starts a small `hearth steamd` that holds the session while games run.
- **Picking Hearth's client per game**, without touching real Steam
  (decide in M1, by test):
  (a) our proton-cachyos port's `lsteamclient` reads an env var for the
      path (we own the port; it is Proton, not a game) — cleanest;
  (b) the game process gets a `HOME` whose `.steam/sdk64` points at
      Hearth's library (Wine paths come from `WINEPREFIX`, so this may be
      enough) — no rebuild, needs testing.
- **Interfaces**: C++ vtables with Valve's versioned layouts
  (`SteamClient020`, `SteamUser021`, `STEAMAPPS_INTERFACE_VERSION008`, …).
  Layouts come from Valve's own published headers as used in Proton's
  `lsteamclient` (read for facts). Calls a game makes that Hearth does not
  answer yet are logged by name, so each next step is driven by real games.

## Milestones (each finished, tested on real games and shown before the next)

- **M1 — the seam.** `crates/hearth-steamclient` (cdylib) that
  `lsteamclient` loads; it logs every interface a game asks for and
  answers nothing (the game reports "Steam not running" and exits).
  Proves the loading path and gives the real interface list for the test
  games. Pick (a) or (b).
- **M2 — first game starts with Steam closed.** ISteamClient, ISteamUser
  (SteamID, logged on), ISteamUtils (app id, country, …), ISteamApps
  (`BIsSubscribedApp`/`BIsSubscribed` from Valve's ownership ticket, DLC
  from licences), `GamesPlayed` sent to Valve so the account shows
  "playing". Test: *It gets so lonely here*, then *Doki Doki Literature
  Club Plus*, with `pgrep steam` empty.
- **M3 — callbacks, stats, achievements, rich presence.** Real
  `GetUserStats`/`StoreUserStats` with Valve, achievement unlocks visible
  on the Steam profile.
- **M4 — cloud saves and tickets.** Remote storage via Valve's Cloud
  service; auth session tickets and encrypted app tickets from Valve
  (online-checked games).
- **M5 — Steam DRM wrapper (SteamStub) titles.** These ask the client for
  ownership; with M2 answering truthfully they should start. Test: *FINAL
  FANTASY VIII*. If a title needs anything beyond honest client answers,
  it stays on the hidden client and is listed.
- Play picks Hearth's client automatically when every interface the game
  uses is implemented (learned in M1-style logging), else the hidden
  Steam client, and shows which on the game page. Anti-cheat titles:
  always hidden Steam.

## Dependencies (FreeBSD notes)

None new for M1–M2: the cdylib uses `steam-vent`'s message types only on
Hearth's side; the `.so` side needs `libc`, `serde_json` (socket messages)
and `tracing` — all already built here. Proton's `lsteamclient` source
(BSD-3/LGPL, Valve's repo) is read for interface layouts, not linked.

## Schema

None for M1. M2 adds a per-game column for "client: hearth | steam" and
the interface list seen (migration then).

## How we prove it

- Unit tests: vtable layouts (offsets of every method by index), message
  round trips, ownership refusal when Valve says no.
- Live, per milestone: the named game starts with **no Steam process**
  (`pgrep -fl steam` empty), Valve reports the account as playing it,
  achievements appear on the profile (M3), a cloud save round-trips (M4).
- A game the account does **not** own is refused (Valve's answer), with no
  way around it in Hearth.

## M1 result (2026-12-12, commit 3b2823b)

- `crates/hearth-steamclient`: FreeBSD-native Rust cdylib exporting the 7
  functions lsteamclient looks up; every call logged, answered with
  "nothing", panic-guarded. A FreeBSD .so loads fine through libc6-shim's
  dlopen (no Linux cross-build needed).
- Seam chosen: **(b) per-game HOME** (`home.rs`): `~/.local/share/hearth/
  steamclient/home` with `.steam/sdk64/steamclient.so` → Hearth's library,
  every other real-home entry linked. Real `~/.steam` untouched.
- `hearth launch <appid> --steamclient hearth` (hidden, test only):
  Proton's Steam path (no `UMU_ID`), Valve ownership ticket first.
- Live, no Steam process: It gets so lonely here, FINAL FANTASY VIII,
  Audiosurf → each logs `CreateInterface SteamClient017`, exits code 5.
  The request is the bridge's own (same for every game); per-game needs
  arrive through ISteamClient017's methods → M2 starts by implementing
  ISteamClient017 with every method logged.
- DDLC Plus: Steam app info lists no Windows launch entry (not tested).
- 100x: 8 properties (`verify/ledger.tsv` sc-*, sh-*), all hold;
  22 hand-planted defects caught after closing 2 gaps.
