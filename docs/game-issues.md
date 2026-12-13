# Game issues (reported by the owner, tracked to a fix)

One row per game the owner reports. **Layer** says where the fix belongs:
`hearth-client` (Hearth's Steam client / steamclient.so), `hearth` (launcher),
`proton` (our FreeBSD proton-cachyos port), `steam` (needs Valve's client),
`game`. Logs: `~/.local/state/hearth/logs/<game id>.log` (Proton) and
`steamclient-<appid>.log` (what the game asked Hearth's client).

| Game | Store / id | Reported | Symptom | Cause (evidence) | Layer | Status |
|---|---|---|---|---|---|---|
| DARK SOULS III | Steam 374320 | 2026-12-13 | (1) "Application load error 6:0000065432"; (2) DLC (Ashes of Ariandel, The Ringed City) said not owned/installed | (1) Steam DRM wrapper's `GetAppOwnershipTicketData` unanswered; (2) `BIsSubscribedApp`/`BIsDlcInstalled` knew only the game | hearth-client | (1) fixed d7b59d0, owner saw it start; (2) fixed: DLC ownership checked with Valve at launch (506970, 506971 owned), installed from Steam's manifest — owner to confirm in game |
| GreedFall | Steam 606880 | 2026-12-13 (log) | exited at start | ownership ticket (as DS3), then `DEPRECATED_GetISteamUnifiedMessages` returned null | hearth-client | fixed: ticket + old-name getters answered; live runs (3 GB, stats) — owner to confirm |
| FINAL FANTASY VIII | Steam 39150 | 2026-12-12 | (1) stopped at start; (2) sound laggy; (3) launcher "Remote Sync Failed"; (4) launcher settings window shows boxes but no text | (1) ownership ticket; (2) PulseAudio buffer; (3) Steam Cloud (ISteamRemoteStorage) not answered yet; (4) launcher fonts missing in the prefix (suspected) | hearth-client + proton | (1) fixed; (2) fixed with `PULSE_LATENCY_MSEC=60` (owner confirmed); (3) FF8 makes no cloud API calls: Steam Auto-Cloud (client-side sync) → M4 cloud; (4) prefix has Arial/Tahoma/MS UI Gothic, so not missing fonts; need to see the window (screenshot tool) |
| Doki Doki Literature Club Plus! | Steam 1388880 | 2026-12-13 | "Waiting for Steam", then "Steam lists no Windows launch entry" with Through Hearth | its only Windows launch entry is type "none", which Hearth skipped | hearth | fixed: a lone type-none entry is used; live run 2026-12-13 (1 GB, stats) — owner to confirm |
| Road Trip to the End of the World | Steam 3769330 | 2026-12-13 | sound laggy | not fixed by PULSE_LATENCY_MSEC 60 or 120 (owner) → not just the PulseAudio buffer | proton | next: compare with the same game through Steam; then the port's winepulse/OSS path (proton-freebsd-debug) |
| Dressmaker | Steam 4019220 | 2026-12-13 | stopped at the Free Lives logo | — | — | works now (owner: passed the load) |
| Mirror's Edge Catalyst | Steam 1233570 | 2026-12-13 | Steam shows Running, nothing; Through Hearth said "not installed" | Steam's launch entry is `steam2ea:/launchgame/1233570` — a hand-off to the EA app, which then runs the game after its own login | hearth (EA app support) | message fixed ("Steam hands this game to the EA app, which Hearth does not run yet"); needs EA app support in Hearth (store launcher work) |
| Class of '09 | Steam | 2026-12-13 | works on Hearth (Ren'Py, no steam_api) | — | — | works |
| Farlight 84 | Steam | 2026-12-13 | works from Steam with EAC (owner's test) | anti-cheat games stay on Steam until auth tickets (M4) + owner opt-in | steam | works via Steam |
| The Elder Scrolls III: Morrowind | Steam 22320 | 2026-12-13 | "Application load error P:0000065432" | no steam_api.dll, so Hearth started it without any Steam client; its DRM wrapper needs one | hearth | fixed: every Steam game started without Steam now gets Hearth's client; owner confirmed it loads |
| SILENT HILL f | Steam | 2026-12-13 | — | — | — | works (owner) |
| SOMA | Steam | 2026-12-13 | — | — | — | works; a friend saw the account playing SOMA (presence) |
| DARK SOULS II | Steam 335300 | 2026-12-13 | "Dark Souls 2 services not available" | online login needs an auth session ticket (`GetAuthSessionTicket`) | hearth-client | fixed: Hearth makes the ticket from Valve's token + ownership ticket and registers it; Valve listed it and DS2's server check came back OK (response 0); owner confirmed online works |
| (feature) Print Screen screenshots | — | 2026-12-13 | owner wants a screenshot key while playing | no screenshot tool installed (Spectacle missing; grim not supported by KWin); needs a capture path + a hotkey | hearth | planned |
