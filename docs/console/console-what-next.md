# Console Settings ("Hearth Runes"): what is done, what is next

Last updated 2026-12-14 (Audio page built). Branch `100x/hearth-runes` (on top of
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

### Rows that work (29 of 53)
| Page | Row | What it uses |
|---|---|---|
| Display | Display layout | `[console] screens` (in the login session: 15 s trial, kept only when you say so) |
| Display | Console shows on | `[console] main_screen` (same trial) |
| Display | Interface scale | `[ui] scale` |
| Audio | Output device | live: the sound server's default output (games follow it) |
| Audio | Interface sounds, Sound pack, Background music | `[audio] ui_sounds, sound_pack, music` |
| Audio | Master volume | live: default output volume (A mutes) |
| Audio | Equalizer → page | `[audio] eq, eq_gains` (preset + five bands) |
| Audio | Microphone → page | live: default input, input volume, Hear yourself, Test speakers, level bar |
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

### Audio (2026-12-14)
- **Crate `hearth-audio`** (new; only new outside crate: `symphonia` 0.6 with mp3/ogg/vorbis/wav, owner OK):
  - `server`: PipeWire or PulseAudio through `pactl` (games use the same Pulse layer), plain OSS without a server (`/dev/sndstat`, `/dev/mixerN`).
  - `eq`: five bands (60 Hz shelf, 250 Hz, 1 kHz, 4 kHz, 12 kHz shelf, ±12 dB) and presets. With PipeWire it is a filter-chain "smart filter" in front of the default output, so every program goes through it; Hearth runs it as its own `pipewire -c ~/.local/share/hearth/audio/hearth-eq.conf` client, left running after Hearth quits; bands change live (`pw-cli set-param`). Without PipeWire it shapes Hearth's own sounds only (software biquads).
  - `engine`: one mixing thread, played as one `pacat` stream "Hearth sounds" (or `/dev/dsp`); closes after 20 s of quiet. Interface sounds, theme music (streamed, 2 s fade in, pauses while a game from Hearth runs), mic test (`parec`, level, Hear yourself).
- **Sounds:** each theme has its own original pack, synthesised by `packaging/sounds/make_sounds.py`: Embers (default, wood and fire), Frost (winter-ice, glass bells), Petals (cherry-blossom, plucked strings). Theme schema: `[sounds] pack, pack_name, music, music_credit`. The default theme's sounds and music are built into the binary.
- **Login session:** Hearth starts the sound server when none answers: PipeWire (which starts WirePlumber), then pipewire-pulse; PulseAudio only when PipeWire is missing. The start script no longer runs `pulseaudio --start`.
- **Checked live** (2026-12-14, this machine): all 3 outputs and the mic found under PulseAudio 17 and PipeWire 1.6.12; Hearth's sounds, the left/right test chime and music captured on the output's monitor; the mic level read; the PipeWire equalizer started, changed live (read back) and stopped. Music decode: 6 MB RSS, little CPU.
- **Try:** `cargo run -p hearth-audio --example audio_check -- status | sounds themes/default/sounds | music <mp3> 5 | mic 3`.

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

### Rows that are placeholders (24)
| Page | Rows (`TODO(settings)` key) |
|---|---|
| Display | Refresh rate (`display.refresh_rate`), HDR (`display.hdr`), Night warmth (`display.night_warmth`) |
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
- **Audio left:**
  - Your KDE desktop still runs PulseAudio (the system equalizer needs PipeWire there too). Switching it is a desktop setting, not done by Hearth.
  - Music and UI sound volume are config keys only (`[audio] music_volume`, `ui_volume`); there was no room for rows (7 per page).
  - Credits: all four tracks are Eric Matyas (soundimage.org, Soundimage International Public License: free, commercial OK, credit required **in the app**). Shown on the Audio page; `CREDITS.txt` in each music folder.
  - Rice → Page-turn sound is still a stub (the Page sound already plays on LB/RB).
- **Optional (spec):** page-curl animation, custom glyph sets (`glyph_set`), more than 12 runes (paging the ring).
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
| Config keys (`[runes]`, `[controllers]`, `[audio]`) | `crates/hearth-core/src/config.rs` |
| Sound: devices, equalizer, engine, decoding | `crates/hearth-audio/src/{server,eq,engine,decode,oss}.rs` |
| Sound in the app (sync, live rows) | `apps/hearth/src/ui/audio.rs` |
| Sound pack generator | `packaging/sounds/make_sounds.py` |
| Themes | `themes/default`, `themes/winter-ice`, `themes/cherry-blossom` |
| Controller notes | `docs/controllers.md` |
