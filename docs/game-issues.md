# Game issues (reported by the owner, tracked to a fix)

One row per game the owner reports. **Layer** says where the fix belongs:
`hearth-client` (Hearth's Steam client / steamclient.so), `hearth` (launcher),
`proton` (our FreeBSD proton-cachyos port), `steam` (needs Valve's client),
`game`. Logs: `~/.local/state/hearth/logs/<game id>.log` (Proton) and
`steamclient-<appid>.log` (what the game asked Hearth's client).

| Game | Store / id | Reported | Symptom | Cause (evidence) | Layer | Status |
|---|---|---|---|---|---|---|
| DARK SOULS III | Steam 374320 | 2026-12-13 | "Application load error 6:0000065432" after shader compile | Steam DRM wrapper asks `ISteamAppTicket::GetAppOwnershipTicketData`, was unanswered | hearth-client | fixed: Valve's signed ownership ticket handed to the game; live 2026-12-13 runs (2.7 GB, stats loaded) — owner to confirm |
| GreedFall | Steam 606880 | 2026-12-13 (log) | exited at start | ownership ticket (as DS3), then `DEPRECATED_GetISteamUnifiedMessages` returned null | hearth-client | fixed: ticket + old-name getters answered; live runs (3 GB, stats) — owner to confirm |
| FINAL FANTASY VIII | Steam 39150 | 2026-12-12 | stopped at start; now starts, **sound very laggy** (owner 2026-12-13) | start: ownership ticket (fixed). Sound: Proton audio (PulseAudio buffer) suspected | hearth-client (fixed) + proton (sound) | start fixed; sound: try `PULSE_LATENCY_MSEC=60` per game |
| Doki Doki Literature Club Plus! | Steam 1388880 | 2026-12-13 | "Waiting for Steam (starting Steam)" forever | Steam's app info lists no Windows launch entry → set to start through Steam; Steam never answered the start | hearth + steam | investigating |
| Road Trip to the End of the World | Steam 3769330 | 2026-12-13 | starts, laggy | (1) Proton log flooded by Xalia exceptions (`failed evaluation of identifier win32_process_name`); (2) stats answer refused by Hearth's client (`RequestCurrentStats result=2`) | proton + hearth-client | investigating |
| Dressmaker | Steam 4019220 | 2026-12-13 | stops at the Free Lives paw/bow logo | steamclient log ends after stats received; no unanswered call that blocks | ? | investigating |
| Mirror's Edge Catalyst | Steam 1233570 | 2026-12-13 | Steam shows Running, nothing appears | EA game: Steam starts the EA app inside the prefix | steam + proton (EA app) | investigating |
| Class of '09 | Steam | 2026-12-13 | works on Hearth (Ren'Py, no steam_api) | — | — | works |
| Farlight 84 | Steam | 2026-12-13 | works from Steam with EAC (owner's test) | anti-cheat games stay on Steam until auth tickets (M4) + owner opt-in | steam | works via Steam |
