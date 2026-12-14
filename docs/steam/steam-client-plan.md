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

## M2 result (2026-12-12)

- Every interface in Proton's headers: 212 versions, 6571 vtable slots
  generated from `steam_api` declarations (`gen/gen_interfaces.py`, header
  sha in `gen/header.sha256`), destructors as two slots, per-interface slot
  counts checked against an independent awk count. Each slot not answered
  logs `<version>::<method>` once and returns nothing of its exact kind
  (RAX, XMM0, RAX:RDX or N zero bytes through the hidden pointer).
- Real answers: ISteamClient (pipe, user, every `GetISteam*` getter only
  for its own family, user 0 or 1), ISteamUtils (app id, language,
  country, universe, time), ISteamApps (`BIsSubscribed*`/`BIsAppInstalled`
  only for the launched app Valve confirmed, install dir, build id),
  ISteamUser (SteamID, HSteamUser; `BLoggedOn` false until M3's link).
- The session file: written by Hearth (0600, `$XDG_RUNTIME_DIR`, private
  dir checked) only after Valve's ownership ticket; removed when the game
  ends; the library reads only a private regular file of this user.
- A C++ caller (clang++) checks every return kind and the slots after a
  virtual destructor through real virtual calls.
- Live, Steam closed: It gets so lonely here, Bring Me that Shawarma,
  FINAL FANTASY VIII, Audiosurf and others start and run on Hearth's
  client; they next ask for `RequestCurrentStats` (M3) and FF8 for
  `GetAppOwnershipTicketData` (M5).
- Moved to M3: Valve showing the account as playing (needs the live link).
  Open: DLC ownership (`BIsDlcInstalled` says no), small-buffer
  `GetAppInstallDir`.
- 100x: 22 properties hold (`verify/ledger.tsv`), every planted defect
  caught (5 rows needed stronger tests first); judge round answered in
  `.100x/loops/steam-m2/answers.md`.

## M3 plan (2026-12-12): live link, callbacks, stats and achievements

What real games asked for in M2 (logs, Steam closed): *It gets so lonely
here* and *Bring Me that Shawarma* call
`STEAMUSERSTATS_INTERFACE_VERSION012::RequestCurrentStats` and then wait
for `UserStatsReceived_t`; Audiosurf asks for `SteamFriends015`.

- **Live link** (Hearth side, `apps/hearth/src/steamlink.rs`). While a game
  runs on Hearth's client, the launching Hearth keeps its one Steam
  connection and serves a Unix socket `$XDG_RUNTIME_DIR/hearth-steamclient-
  <appid>.sock` (private runtime dir, socket 0600, peer must be the same
  uid). Path in `HEARTH_STEAMCLIENT_LINK`. One request line, one answer
  block, same escaped text format as the log. Hearth sends
  `CMsgClientGamesPlayed` (this app) when the game starts and an empty one
  when it ends, so Valve shows the account playing it (the M2 item).
- **Callbacks** (`.so`, `callbacks.rs`). A FIFO of (callback id, bytes in
  the Linux x86-64 layout from Proton's `steamclient_structs_generated.h`).
  `Steam_BGetCallback` shows the front entry (pointer stays valid until
  `Steam_FreeLastCallback` pops it); call results keep their bytes for
  `Steam_GetAPICallResult` / `ISteamUtils::GetAPICallResult` and announce
  themselves with `SteamAPICallCompleted_t` (703).
- **Stats and achievements** (Valve's messages, `hearth-steam/src/stats.rs`):
  `CMsgClientGetUserStats` (818) → response (819) with the binary-KeyValues
  schema, stat values and achievement unlock times; `CMsgClientStoreUserStats2`
  (5466) → `CMsgClientStoreUserStatsResponse` (821). Achievements are bits
  of their achievement-block stat; Hearth sends the parsed table to the
  game's client, which answers `GetStat`/`GetAchievement*`/`GetNumAchievements`/
  `GetAchievementName`/`GetAchievementDisplayAttribute`, keeps `Set*`/
  `Clear*` local and sends only changed stats on `StoreStats`.
  `RequestCurrentStats` (and 013's automatic fetch) queue
  `UserStatsReceived_t` (1101); `StoreStats` queues `UserStatsStored_t`
  (1102) and `UserAchievementStored_t` (1103) for each new unlock.
  Game calls never block: link requests run on one worker thread.
- **Honest limits.** Only the signed-in account's own stats for the
  launched app (game id = session appid; settor = settee = own SteamID).
  No link or Valve offline → `UserStatsReceived_t` with
  `k_EResultNoConnection` (3), nothing invented. `BLoggedOn` is true only
  while the link says Hearth is connected to Valve.
- **Rich presence** (after stats): `SetRichPresence`/`ClearRichPresence`
  → `CMsgClientRichPresenceUpload`.

Proof: properties for the KeyValues schema parser, bit ↔ achievement
mapping, change set for a store, callback FIFO/pointer lifetime, link
protocol round trip and peer check, Linux struct sizes/offsets checked by
the C++ ABI test; planted defects; a judge; live: *It gets so lonely here*
with Steam closed receives its real stats (`UserStatsReceived_t` eResult 1),
reads achievements, and Valve shows the account playing it. No test run
forces an achievement unlock on the real account.

## M3 result (2026-12-13)

- Live link: Hearth serves `$XDG_RUNTIME_DIR/hearth-steamclient-<appid>.sock`
  (0600, same-uid peers) while a game runs on its client, holding the
  connection from the ownership check. `hello` reports a real probe (an
  ownership-ticket request every 30 s).
- Callbacks and API call results (`Steam_BGetCallback`, `FreeLastCallback`,
  `GetAPICallResult`, `ISteamUtils` call methods) in Proton's Linux layouts,
  checked by a C++ caller with Proton's own struct declarations.
- ISteamUserStats (all versions): Valve's schema (binary KeyValues), values
  and unlock times via `CMsgClientGetUserStats`; `StoreStats` sends only the
  game's changes with Valve's crc (`CMsgClientStoreUserStats2`), read in the
  worker so quick repeated stores never reuse a stale crc. 013+ games get
  their stats fetched automatically, as Steam does.
- BLoggedOn: Valve-confirmed session and live link only. GetPersonaName:
  Valve's name (in the session), never null.
- Presence: `ClientGamesPlayedWithDataBlob` with the game, then the persona
  state the user saved in Steam (offline choice left alone). Valve's answer
  confirmed playing <appid> at start and nothing at the end. Non-obvious:
  Valve shows no game for an offline persona, and asking Valve for your own
  persona with RequestFriendData always says offline.
- Live (Steam client not used by the games): It gets so lonely here,
  Bring Me that Shawarma (UserStats012), Dressmaker (013, persona name) got
  their real stats (two real unlocked achievements with their times for
  Lonely); a store of an unchanged value went to Valve and back (result 1).
- Not yet: a live store of a *changed* value (changes the real profile;
  needs the owner's OK), rich presence (no tested game calls it yet),
  playing-session conflicts, the game language (english for now).
- 100x: 9 new properties (m3-*); judge verdict "fine", answers in
  `.100x/loops/steam-m3/answers.md`.

## Play uses Hearth's client (2026-12-13)

- "Automatic" and "Directly (no Steam)" now start a game that uses
  steam_api on Hearth's own Steam client (game page says so). Through Steam
  only for: games with anti-cheat (Easy Anti-Cheat / BattlEye files in the
  game folder; auth tickets from Valve are M4), a non-proton-cachyos runner,
  missing launch info, or the user's choice "Through Steam".
- The library is looked up next to the program, then in
  `<prefix>/lib/hearth/` (installed: `~/.local/lib/hearth/libhearth_steamclient.so`,
  from `cargo build --release -p hearth-steamclient`).
- Games get the language set in the Steam client (`~/.steam/registry.vdf`).

## M4 part 1 + M5 result (2026-12-13)

- **Steam DRM wrapper (M5)**: `ISteamAppTicket::GetAppOwnershipTicketData`
  answers with Valve's signed ownership ticket from the launch check (DS3,
  FF8, GreedFall, Morrowind start). Every Steam game started without Steam
  now gets Hearth's client (wrappers without steam_api.dll: Morrowind).
- **DLC**: each DLC from the app info is checked with Valve at launch;
  installed = owned + depots in Steam's manifest (DS3: 506970, 506971).
- **Auth session tickets (M4)**: `GetAuthSessionTicket` = Valve's game
  connect token + session header + ownership ticket, registered with
  `CMsgClientAuthList` (Valve acks its CRC); `CancelAuthTicket` drops it.
  Live: Dark Souls 2 online works; Valve reported its server's check OK.
- Left in M4: Steam Cloud (FF8 "Remote sync").
- **Web API tickets (2026-12-14, Infinity Nikki's Steam sign-in)**:
  `GetAuthTicketForWebApi(identity)` returns a handle at once; the worker
  asks Hearth (`webticket\t<hex identity>`), which builds the session
  ticket with header type 5, registers it with `CMsgClientAuthList`
  (`server_secret = "str:<identity>\0"`) and pads it to 2560 bytes
  (SteamKit2 `SteamAuthTicket.cs`); the game gets it in
  `GetTicketForWebApiResponse_t` (168). `CancelAuthTicket` drops it, also
  while it is still being made.

## M4 part 2 plan: Steam Cloud (2026-12-13, shown to the owner before coding)

Two kinds, both Valve's Cloud service (`steammessages_cloud.steamclient`):
- **Steam Auto-Cloud** (most games, FF8's "Remote sync"): the client syncs
  files matching the app's `ufs` rules (app info: save folders/patterns per
  OS, e.g. `WinMyDocuments/…`) before the game starts and after it exits.
  The game makes no calls.
- **ISteamRemoteStorage API** (FileWrite/FileRead/GetFileCount…): the game
  reads and writes cloud files through the client.

Protocol: `Cloud.GetAppFileChangelist` (what Valve has, with change
numbers and SHA-1s), `Cloud.ClientFileDownload` (a URL to fetch),
`Cloud.BeginAppUploadBatch` / `ClientBeginFileUpload` (HTTP PUT to the
given URL) / `ClientCommitFileUpload` / `CompleteAppUploadBatch`,
`ClientDeleteFile`.

Safety first (saves are irreplaceable):
1. **Read-only first**: `hearth steam cloud <app>` lists Valve's files vs
   local files (size, SHA-1, time) and maps the `ufs` paths into the Wine
   prefix. No writes anywhere.
2. **Before any change, a backup**: every local file Hearth would replace
   and every cloud file it would overwrite is copied to
   `~/.local/share/hearth/backups/cloud/<app>/<time>/` first.
3. **Download on start** only when Valve's copy is newer and the local
   file is unchanged since the last sync (Hearth keeps the last-synced
   SHA-1s, like Steam's `remotecache.vdf`); otherwise it stops and asks
   (conflict: keep local / keep cloud), never guessing.
4. **Upload on exit** only files that changed during the session.
5. RemoteStorage API on top of the same store, after Auto-Cloud works.
Test order: a game with tiny saves first, read-only, then download into a
copy of the prefix, then a real round trip with the owner watching.
