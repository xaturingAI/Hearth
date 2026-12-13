# Pick up here (last updated 2026-12-13)

Read this first when you (or Claude) come back. It says where Hearth stands,
what is open, and how to check things yourself.

## Where we are

Hearth is a native Steam client for the BSDs with extras (Epic, mods, LOOT,
Wine tools, console mode). Games now start **without the Steam client** on
Hearth's own Steam client (`crates/hearth-steamclient`):

- Valve checks ownership at every start (and DLC); games get Valve's signed
  tickets (Steam DRM wrapper, online login tickets, encrypted tickets).
- Stats and achievements come from Valve; friends see what you play.
- Working, owner-confirmed: Class of '09, SOMA, Morrowind, Silent Hill f,
  DS3 (DLC fix to confirm), DS2 online, FF8 (sound fixed), Dressmaker,
  Farlight 84 (opt-in "Through Hearth"; a crash is being fixed).
- Plan and results: `docs/steam-client-plan.md` (milestones M1–M5).

## Open right now (in this order)

1. **Hearth login session** (built 2026-12-13, needs your test):
   - Install the login entry (needs root), from the project folder:
     `sudo install -m 644 /home/nohearth/Projects/Hearth/launcher/packaging/hearth.desktop /usr/local/share/wayland-sessions/hearth.desktop`
   - Log out, pick **Hearth (console)** in the login screen's session list.
   - Gamescope may crash (known, tracked); Hearth then tries Cage, and if
     that fails starts your desktop. Tell Claude what you saw.
   - Roadmap for the cozy console desktop: `docs/console-session-roadmap.md`.
2. **Proton audio fixes** (real fixes in the Proton port): Road Trip's
   sound still stutters (PULSE_LATENCY 60/120 did not help).
3. **Farlight 84**: retest after the "never null text" fix (2026-12-13).
4. **Steam Cloud** (milestone 4, last part): plan is written (read-only
   first, backups before any change); waiting for your go.
5. **Mirror's Edge Catalyst**: EA account mismatch (error 10011): sign the
   EA app out/in with the EA account linked to your Steam account.
6. Smaller: FF8 launcher settings window has no text; gamescope port crash;
   EA app / Ubisoft / Rockstar as stores; web API tickets; Print Screen
   screenshots (install `spectacle`).

Every game problem you report is a row in **`docs/game-issues.md`** (game,
what you saw, cause, where the fix belongs, status).

## How to check things yourself

- What Hearth's Steam client did for a game:
  `~/.local/state/hearth/logs/steamclient-<appid>.log`
- The Proton log of a game: `~/.local/state/hearth/logs/<game id>.log`
- Is Hearth healthy: `hearth --doctor`
- What Valve shows you playing (debug): `hearth steam playing <appid>`
- A game's stats from Valve (debug): `hearth steam stats <appid>`
- Desktops the session can switch to: `hearth session desktops`
- The code's proof list: `100x verify status` in the launcher folder
  (37 checks, all must say "holds").
- Recent work: `git log --oneline | head -20` in the launcher folder.

## For Claude, when resuming

Load the `hearth-launcher` skill, then read this file,
`docs/game-issues.md`, `docs/steam-client-plan.md` and
`docs/console-session-roadmap.md`. Verify with 100x (ledger in
`verify/ledger.tsv`); build the steamclient library with
`cargo build --release -p hearth-steamclient` and install it to
`~/.local/lib/hearth/`; install Hearth with
`cargo install --locked --path apps/hearth --root ~/.local`.
