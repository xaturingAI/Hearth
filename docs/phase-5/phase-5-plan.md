# Phase 5 plan: console mode (fullscreen shell) and controller

Spec: build prompt §7.3, §8, §9, phase 5. Design and decisions:
`.claude/skills/hearth-launcher/reference/console-shell.md`.
Done when (build prompt): the whole flow (browse, open game, change runner,
launch, return) works with a controller only.

Split so the ground work needs no new dependencies; every later step that
adds a crate is shown to the user first.

## 5a: ground work (no new dependencies) — started 2026-12-10

- `hearth --console`: fullscreen, borderless iced window over the same `App`
  (`HEARTH_CONSOLE_WINDOWED=1` for development).
- `ui/console/`: `home_tiles` layout: top bar (clock, account, running
  game), tile row (recent, favorites, installed, rest), focused tile scaled,
  backdrop = hero art crossfade with dim, info + action row (Play/Install,
  Details, Favorite), quick menu (`Menu`/`Guide`: stop game, Desktop window,
  exit).
- `Action` enum + keyboard mapping (arrows/WASD, Enter/Space, Esc/Backspace,
  Tab, F1/Home = Guide). Focus model as pure functions with unit tests.
- Greyscale art for games that are not installed (all three windows):
  `hearth_art::greyscale()` writes a cached grey copy next to the art;
  the UI shows it dimmed; installed games keep full colour.
- Config `[console]`: `layout = "home_tiles"`, `reduce_motion = false`.
  No database schema change.

## 5b: controller input — built 2026-12-10 (user approved sdl3)

Built: `crates/hearth-input` (`sdl3` 0.23 → `libSDL3.so` 3.4.20 from pkg;
built and run here). Events in our own button names, d-pad/left-stick
repeat with acceleration (`Repeater`, tested), stick hysteresis, triggers as
buttons, pad kind for hints. Console mode maps South=Confirm, East=Back,
Start/Guide/Select=Menu, shoulders/triggers=page ±5. Pads are released
while a game from Hearth runs (libusb pads are one-process-only).
`docs/controllers.md`, test: `cargo run -p hearth-input --example pads`.
Not yet: glyph drawings, battery, rumble, in-app test screen, evdev
fallback (SDL covered the pads so far).

Original plan:

| Crate | Why | FreeBSD notes (verify before adopting) |
|---|---|---|
| `sdl3` (+ `sdl3-sys`, dynamic link) | gamepad API, mapping DB, hotplug, rumble, battery | pkg `sdl3` provides `libSDL3.so` (found by `hearth_platform::input`); build the crate here first; SDL needs its own thread |
| `evdev` *or* own ioctl code | fallback on `/dev/input/event*` | the `evdev` crate is Linux-oriented; FreeBSD's evdev uses the same ioctl numbers, but test or write a small reader in `hearth-platform` |

New crate `crates/hearth-input`: backends → `Action` stream → iced
subscription; stick repeat/acceleration; glyph set from controller type
(our own drawn glyphs). Controller test screen + `docs/controllers.md`
(devfs rules for `/dev/input/event*`, `hgame`, `xb360gp`, `ps4dshock`).

## 5c: theme engine — built 2026-12-10 (user approved notify)

Built: `crates/hearth-theme`: `theme.toml` schema v1 (colors, console
layout/tiles/focus/glow/radius/dim/background mode/visibility, typography
scale), every key optional (merged over `themes/default/theme.toml`, which is
compiled in), unknown keys/sections rejected with the known list, one-line
errors with line/column, range + path checks. Packs in
`~/.local/share/hearth/themes/<name>/`, chosen by `[console] theme`. Hot
reload via `notify` 9 (kqueue, tested); a broken save keeps the last good
theme and shows why on screen. Console view reads every colour/size from
the theme. Not yet: fonts, sounds, shaders/video backgrounds, per-game
overrides, accent from art, the controller-operable theme editor,
`.hearththeme` import/export.

Original plan:

`crates/hearth-theme`: `theme.toml` schema (build prompt §9), validation with
readable errors, packs in `~/.local/share/hearth/themes/`, hot reload via
`notify` (check its kqueue backend on FreeBSD). Shipped `themes/default/`
with original art. Then the controller-operable theme editor.

## 5d: rest of the shell

`cross_menu` layout, library grid page, search with on-screen keyboard,
game details (runner/prefix change), downloads, accounts with LoginFlow +
OSK, settings, "reduce motion", hide shell while a game runs and restore
focus on exit.

## 5e: console session

`hearth-session` + `/usr/local/share/wayland-sessions/hearth.desktop`
(SDDM). Test compositors on this machine: gamescope (pkg 3.13.8, not
installed), cage, kwin kiosk-style. Decide power-menu privileges with the
user. Packaging: install the session files from a Hearth port later.

## Later phases that plug into the shell

Store launchers in Wine (`reference/store-launchers.md`), Nexus mods
(`reference/mods.md`), Epic (phase 6), GOG (phase 7).
