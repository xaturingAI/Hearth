# Console Settings ("Hearth Runes"): what is done, what is next

Last updated 2026-12-13. Branch `100x/hearth-runes` (on top of
`100x/console-session`). Spec: `.claude/skills/hearth-runes/SKILL.md` and
`docs/hearth-runes-build-prompt.md`.

## How to open it

Console mode (`hearth --console` or the Hearth login session):
**View/Select** on the pad, **F10** on the keyboard, or quick menu →
**Settings**.

| Where | Stick / D-pad | A | B | Y | LB / RB | X |
|---|---|---|---|---|---|---|
| Circle | spin the ring | open the rune | leave Settings | glow on/off | spin the ring | — |
| Page | move between rows; left/right change toggles, sliders, swatches; left on another row = rune rail | choose / open a picker | back to the circle | glow on/off | turn the page | — |
| Controller test | — | set the left stick's centre | back | glow on/off | — | reset the centre |

## Done

### The screen
- **Circle:** ten rune stones on an ellipse around a glowing hub. The focused stone is bigger, ringed and glowing. The hub shows the glyph, name, summary and "A · Open". Embers rise under the hub.
- **Grimoire:** a two-page book per rune. The left page has the chapter, glyph, name, flavour line, a "N of M settings work" plate and the page number. The right page has the rows. The rune rail sits on the left.
- **Row types:** value (›, opens a picker page), toggle, slider and swatches. Stub rows are dimmed and say `not yet · TODO(settings): <key>`, as the spec requires.
- **Glow:** global on/off (Y, the top-bar pill, or Rice → Rune glow), with four strengths: off, soft, warm and blaze. Glow off also stops embers, breathing and flicker (it doubles as reduce motion), and focus stays clear without it.
- **Motion:**
  - Opening Settings: stones light up clockwise while the hub fire swells.
  - Focus moves: the newly focused stone pops.
  - Opening the book: the rail slides in.
  - Turning a page: the page slides in from the side you turned to.
  - Pressing a row: a short flash; toggles slide; "✓ Saved" appears under the row.
  - All of this is shortened or off with reduce motion.
- **Fonts:** Cinzel, Cormorant Garamond and Inter, bundled with their SIL OFL licences (`apps/hearth/assets/fonts/`).
- **Hints** follow the input in use: Xbox, PlayStation, Nintendo or keyboard names.

### Themes (`[runes]` in `theme.toml`, live reload)
- **Default (hearth):** warm embers, round stones.
- **Winter Ice** (`themes/winter-ice/`): ice teal, diamond stones, ley lines, falling snow, frosted pages, cold inks.
- **Cherry Blossom** (`themes/cherry-blossom/`): plum night, sakura glow, drifting petals, washi pages, sakura inks.
- **Theme settings:** stone shape (circle or diamond), ley lines, particles (ember, snow, petals or none), and each theme's own ink swatches (`inks = [...]`). Every colour on the screen comes from the theme.
- **Install:** copy a theme folder to `~/.local/share/hearth/themes/`, then pick it in Rice → Shell backdrop.

### Rows that work (22 of 51)
| Page | Row | What it uses |
|---|---|---|
| Display | Display layout | `[console] screens` (in the login session: 15 s trial, kept only when you say so) |
| Display | Console shows on | `[console] main_screen` (same trial) |
| Display | Interface scale | `[ui] scale` |
| Controllers | Connected pads | live: the pad names, or "Not answering: plug it in again" |
| Controllers | Stick sensitivity | `[controllers] stick_percent` (5 steps) |
| Controllers | Trigger point | `[controllers] trigger_percent` (5 steps) |
| Controllers | Test and calibrate | live sticks, triggers, last button; A sets the stick centre (`left_center`) |
| Library | Scan folders | `scan_roots` (shown; edited in Desktop mode) |
| Runners | Default runner | `[runners] default` |
| Accounts | Steam, Epic Games | live sign-in names (sign-in itself happens in Desktop mode) |
| Network | Install to | `[epic] install_root` (shown) |
| Rice | Rune glow, Glow strength, Candle flicker, Ink color | `[runes] glow, glow_strength, flicker, ink` |
| Rice | Shell backdrop | `[console] theme` |
| Session | Login session | live: whether the login entry is installed |
| Session | Compositor | `[console] compositor` |
| Session | Display arrangement | `[console] screens` |
| Power | Return to desktop, Quit Hearth | actions, each asks first |

### Controllers
- **Detection:** the console top bar names the pad (or "No controller" / "Controller not answering"), and a notice appears when a pad is plugged in or unplugged.
- **Fix:** SDL was blocked by the Corsair Scimitar mouse. Hearth now keeps SDL away from USB mice and keyboards, and a watchdog says when a pad stops answering (fix: re-plug it).
- **Calibration:** stick sensitivity, trigger point, live test and stick centre. The test tells stick from D-pad. Owner-confirmed 2026-12-13 on the Xbox One S.

### Proof
- **Must not break:** every row shows exactly what `config.toml` holds, saves exactly what it shows, and changes only its own setting.
  - The check runs 348 row actions from 2 start configs, 12 known answers and 4 login-session trials.
  - 6 of 6 planted defects were caught.
  - Ledger row `runes-rows-truth` in `verify/ledger.tsv`.
- **Failed saves:** a failed save puts the config back, so no row ever shows an unsaved value. `config.toml` is flushed to disk before it replaces the old file.
- **Tests:** 309 tests pass and clippy runs with `-D warnings`.
- **Measured (release build):**
  - RAM: 166 MB on the console home, 171 MB in Settings.
  - Frame rate: 111–119 fps in a 1920×1080 window with glow on; the slowest steady frame was 14 ms.
  - Measure it yourself: `HEARTH_FPS=1 HEARTH_WINDOW=1920x1080 HEARTH_CONSOLE_WINDOWED=1 hearth --console`.
- **Reviews:**
  - Three polish passes, each judged by a separate Claude subagent (Sonnet 5.5, same vendor as the builder; your choice).
  - Review rounds 1 and 2 of 5 (code) are done and their findings fixed.
  - Screenshots: `.100x/shots/`; screenshot mode: `HEARTH_SCREENSHOT_PAGE=console-settings[:<page>][:glowoff]…`.

## Still left

### Rows that are placeholders (29)
| Page | Rows (`TODO(settings)` key) |
|---|---|
| Display | Refresh rate (`display.refresh_rate`), HDR (`display.hdr`), Night warmth (`display.night_warmth`) |
| Audio | all five: Output device, Interface sounds, Sound pack, Background music, Master volume (`audio.*`) |
| Controllers | Button glyphs, Remap buttons, Rumble (`controllers.glyphs/remap/rumble`) |
| Library | Library drives, Sort by, Show apps and tools, Collections (`library.*`) |
| Runners | One prefix per game, DXVK, Manage runners, Winetricks (`runners.*`) |
| Accounts | GOG (phase 7), Sign out everywhere |
| Network | Download limit, Offline mode, Check for updates |
| Rice | Page-turn sound |
| Session | Start in console mode, Autostart apps |
| Power | Sleep, Restart Hearth |

Good first picks:
- **Refresh rate:** the session already uses the fastest mode; the row only needs to show it and offer a choice.
- **Restart Hearth** and **Start in console mode:** small changes.
- **Runners → Manage runners / Winetricks:** link to the existing Manage screen.
- **Library → Show apps and tools:** the Desktop library has that filter already.

### Known gaps
- **HDR:** KDE reports the HDMI monitor (NVIDIA, FreeBSD) as "HDR: incapable". The GTX 1060 can do HDR, so the missing part is the FreeBSD driver/compositor path. The monitor's own HDR mode works, but it is SDR stretched by the monitor.
- **Steam Big Picture baseline (RAM and frame rate) is still to do.** Steam's URL pipe ignored `steam://open/bigpicture`, so the owner opens Big Picture by hand and Claude measures. Steam before Big Picture: 1,390 MB (client 153 MB, web helpers 1,237 MB).
- **Motion** (cascade, pop, slides) is checked in code and by the owner's eyes only; still screenshots cannot show it.
- **Per-pad stick centres:** one centre is shared by all pads.
- **Config edits:** Settings rewrites the whole `config.toml` from memory, so a hand edit made while Hearth runs is lost on the next change.
- **Config typos:** a typo in `config.toml` stops Hearth starting. In the login session it should fall back to defaults and say so.
- **Console home** hint line still uses plain small text; it should get the round pad badges Settings uses.
- **Optional (spec):** page-curl animation, sounds (page turn, UI clicks), custom glyph sets (`glyph_set`), more than 12 runes (paging the ring).
- **100x run:** review rounds 3–5 (UI/UX, then the ship test) and `100x finish`. The branch is not merged into `main`.

## Files

| What | Where |
|---|---|
| Runes, rows, bindings, input | `apps/hearth/src/ui/console_runes.rs` |
| Drawing (five stacked canvases) | `apps/hearth/src/ui/console_runes_draw.rs` |
| Glow sprites, blur, gradients | `apps/hearth/src/ui/console_runes_art.rs` |
| Pad state, notices, calibration hand-off | `apps/hearth/src/ui/console.rs` |
| Controller input, ignore list, watchdog | `crates/hearth-input/src/{lib,sdl}.rs` |
| Theme schema | `crates/hearth-theme/src/lib.rs` |
| Config keys (`[runes]`, `[controllers]`) | `crates/hearth-core/src/config.rs` |
| Themes | `themes/default`, `themes/winter-ice`, `themes/cherry-blossom` |
| Controller notes | `docs/controllers.md` |
