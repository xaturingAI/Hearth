# Pick up here (last updated 2026-12-13, evening)

> **2026-12-14: Hearth is on a short break.** The owner is working on the
> back end first: our proton-cachyos port and NVIDIA on FreeBSD (NVAPI/Reflex,
> game sound through PulseAudio/PipeWire). See PLAN.md "Current focus" and
> `.claude/skills/freebsd-gaming-ports/reference/roadmap.md`. Hearth resumes
> after that; the rest of this page is still accurate for Hearth.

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

0. **Settings screen "Hearth Runes"** (rundown: `docs/console-what-next.md`) (built 2026-12-13, branch
   `100x/hearth-runes`, needs your test). Console mode: View/Select button,
   F10, or quick menu → Settings. Stick spins the circle, A opens a page,
   LB/RB turn pages, Y toggles glow, B goes back. Rows show and save your
   real config; rows not built yet say `TODO(settings): <key>`. Display
   layout / Console shows on go through the 15 s screens trial in the login
   session. Screenshots: `HEARTH_SCREENSHOT_PAGE=console-settings[:<page>][:glowoff]`.
   Controllers page confirmed by the owner 2026-12-13 (sticks, d-pad,
   buttons, trigger pressure); polish passes 1-3 done and judged.
   Measured 2026-12-13: RAM 166 MB (console home) / 171 MB (Settings);
   1920x1080 release, glow on: 111-119 fps, slowest steady frame 14 ms
   (`HEARTH_FPS=1 HEARTH_WINDOW=1920x1080`). Next: Steam Big Picture
   baseline (RAM, fps), Winter Ice theme, home hint badges. HDR: KDE says
   HDMI-A-1 is "HDR: incapable" (NVIDIA on FreeBSD), so the HDR row stays TODO.

1. **Hearth login session** (rebuilt 2026-12-13 evening, needs your test).
   Install the new Hearth first (no root):
   `cargo install --locked --path apps/hearth --root ~/.local`.
   The login entry is already installed. Log out, pick **Hearth (console)**.
   What to try, in this order (every step writes to
   `~/.local/state/hearth/logs/session.log`; the login before is kept as
   `session.prev.log`, so send Claude that file if anything goes wrong):
   - Log out (Tab menu → Log out): back at the login screen in ~1 s.
   - Both screens: the console should be on the laptop and the HDMI screen
     (same picture). Tab menu → **Screens** switches to "others beside it"
     or "main screen only", and picks the main screen.
   - Switch to Plasma / Hyprland from the menu.
   - Power off / Restart: the menu says "Powering off…"; a refusal shows
     its reason there.
   - Steam should NOT start by itself any more.
   Bug tracker for the console session: the table below.

### Console session bugs

| # | What you saw | Cause | Fix | Status |
|---|---|---|---|---|
| S1 | Log out: black screen with a cursor | Hearth's window closed but the process waited ~8 s on background work; the compositor waited for it | Hearth ends at once in the session (`ui::quit`); measured 8 s → ~1 s | fixed, nested test; your test |
| S2 | Power off: black screen with a cursor, looked hung | The request DID reach the OS (03:19:30 shutdown started); Hearth gave no feedback and a running Steam slowed the shutdown | "Powering off…" stays on screen; refusals shown with the reason; call off the UI thread; no Steam in the session | fixed, nested test with fake ConsoleKit; your test |
| S3 | Console on one screen only | Cage/gamescope drew on one GPU; HDMI is on the NVIDIA card | Hyprland with Hearth's own config, NVIDIA card first, mirror by default; Screens setting (mirror / extend / single, main screen), applied live | built, config passes `Hyprland --verify-config`; your test |
| S4 | Switch to desktop: black screen | Old compositor kept running; desktop env had Hearth's variables | Compositor ends with Hearth; desktop gets clean `XDG_*`; X11 desktops refused (no X server) | fixed, nested test with a fake desktop; your test |
| S5 | Steam started at login | `start_with_hearth = true` in your config | Never in the login session (any config); default off | fixed, unit test |
| S6 | PC froze during Claude's test (15:40) | A test started the real Hyprland from inside Plasma; it took the screens | `hearth session run` inside a desktop never starts a real desktop; tests use a fake Hyprland | fixed, unit test |
| S7 | gamescope crashes at start (FreeBSD port) | port bug | now the last fallback | open |
| S8 | SDDM's own greeter (Hyprland, user sddm) crashes at every login hand-over (nvidia modeset -22) | SDDM greeter config, not Hearth | — | open, harmless so far |
| S9 | Screens → main screen only + laptop panel: nothing shown, 200 Hz monitor off; Hyprland looked broken | main screen was eDP-1 (laptop, 60 Hz), so HDMI-A-1 was turned off; also the session asked for the "preferred" mode (60 Hz on that monitor) | config main_screen = HDMI-A-1 (backup config.toml.bak-2026-12-13); main screen uses `highrr` (200 Hz); a Screens choice is tried for 15 s and saved only on "Keep these screens", else it goes back by itself | fixed, config passes `Hyprland --verify-config`; your test |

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
