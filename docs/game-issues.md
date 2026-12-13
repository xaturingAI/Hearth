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
| FINAL FANTASY VIII | Steam 39150 | 2026-12-12 | (1) stopped at start; (2) sound laggy; (3) launcher "Remote Sync Failed"; (4) launcher settings window shows boxes but no text | (1) ownership ticket; (2) PulseAudio buffer; (3) Steam Cloud (ISteamRemoteStorage) not answered yet; (4) launcher fonts missing in the prefix (suspected) | hearth-client + proton | (1) fixed; (2) fixed with `PULSE_LATENCY_MSEC=60` (owner confirmed); (3) M4 cloud; (4) investigate (corefonts via Wine tools?) |
| Doki Doki Literature Club Plus! | Steam 1388880 | 2026-12-13 | "Waiting for Steam (starting Steam)" forever | Steam's app info lists no Windows launch entry → set to start through Steam; Steam never answered the start | hearth + steam | investigating |
| Road Trip to the End of the World | Steam 3769330 | 2026-12-13 | starts, **sound** laggy (still with 60 ms buffer, owner) | stats result 2 is Valve's own answer (no stats). Sound: Proton audio | proton | trying `PULSE_LATENCY_MSEC=120`; if still bad, look at the port's winepulse/OSS path |
| Dressmaker | Steam 4019220 | 2026-12-13 | stops at the Free Lives paw/bow logo | steamclient log ends after stats received; no unanswered call that blocks | ? | investigating |
| Mirror's Edge Catalyst | Steam 1233570 | 2026-12-13 | Steam shows Running, nothing appears | EA game: Steam starts the EA app inside the prefix | steam + proton (EA app) | investigating |
| Class of '09 | Steam | 2026-12-13 | works on Hearth (Ren'Py, no steam_api) | — | — | works |
| Farlight 84 | Steam | 2026-12-13 | works from Steam with EAC (owner's test) | anti-cheat games stay on Steam until auth tickets (M4) + owner opt-in | steam | works via Steam |
| The Elder Scrolls III: Morrowind | Steam 22320 | 2026-12-13 | "Application load error P:0000065432" | no steam_api.dll, so Hearth started it without any Steam client; its DRM wrapper needs one | hearth | fixed: every Steam game started without Steam now gets Hearth's client; owner confirmed it loads |
| SILENT HILL f | Steam | 2026-12-13 | — | — | — | works (owner) |
| SOMA | Steam | 2026-12-13 | — | — | — | works; a friend saw the account playing SOMA (presence) |
| DARK SOULS II | Steam 335300 | 2026-12-13 | "Dark Souls 2 services not available" | online login needs an auth session ticket (`GetAuthSessionTicket`) | hearth-client | fixed: Hearth makes the ticket from Valve's token + ownership ticket and registers it; Valve listed it and DS2's server check came back OK (response 0); owner confirmed online works |
