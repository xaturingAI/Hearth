# Hearth console session: a cozy gaming desktop (roadmap)

Owner's idea (2026-12-13): log in straight into Hearth's console; it is a
whole, themeable "console desktop" built for games, where any app (not only
games) can also run full screen inside it, with layouts and themes changed
like a Linux rice. Like what Sony built on FreeBSD for the PS5, but our
own, from scratch, without anyone's code.

## Update (2026-12-13 evening)

The login session now runs Hearth inside **Hyprland** with a config Hearth
writes at every login (both screens, mirrored by default; a Screens
setting in the console menu; NVIDIA card first). Cage, then gamescope, are
the fallbacks. gamescope stays the plan for the quick menu over games once
its FreeBSD port stops crashing. Bugs: the table in `PICK-UP-HERE.md`.

## Architecture (decided 2026-12-13, morning)

- **Compositor: gamescope**, not one of Hearth's own (owner's call). Hearth
  is the *shell*; gamescope draws. This is the SteamOS model: the shell
  tells gamescope which window to show (gamescope's X11 atoms, documented in
  gamescope's BSD-2 source: e.g. the base-layer app id, the overlay layer),
  so Hearth can switch between its home screen, a running game and a
  running app, and draw its quick menu over a game.
- **Cage** is the fallback when gamescope cannot start (one full-screen app,
  no switching).
- A compositor of Hearth's own stays a "later, only if needed" option (if
  gamescope blocks something essential, e.g. picture-in-picture); then on
  Smithay (Rust, MIT) with Hearth's own design.

## Steps

1. **Login session** — done 2026-12-13: `hearth session run` (gamescope →
   Cage → falls back to the user's desktop instead of a black screen);
   console menu in the session: Switch to <desktop> (asked once from the
   installed sessions, remembered), Change desktop, Restart, Power off
   (ConsoleKit, confirmed), Log out.
2. **gamescope on FreeBSD** — blocker: 3.13.8 crashes (SIGILL in
   `mutex::unlock` on its SDL thread, nested mode). Test the DRM path from
   the login screen; fix/update the port (freebsd-gaming-ports skill).
3. **Apps inside the console**: an "Apps" row (browser, music, files, any
   .desktop app), started full screen; Home (controller Guide button)
   returns to Hearth's home while the app keeps running; switch between
   running apps/games.
4. **Quick menu over games** (gamescope overlay layer): performance info,
   volume, brightness, Home, screenshots (Print / controller button).
5. **Themes and layouts**: Hearth's console themes and layouts (home tiles
   now; cross menu and more later), shareable theme folders.
