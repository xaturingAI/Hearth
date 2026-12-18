# Build Prompt: Hearth Runes settings UI (console mode)

> Paste this into your AI coding agent inside the Hearth repo.
> If the **hearth-runes** skill is installed, the agent should load it first: it holds the full design spec (colors, geometry, glyph paths, states, per-page settings). The essentials are repeated at the bottom so this prompt also works on its own.

---

## Task

Build the **Settings** screen for Hearth's fullscreen console mode, using the approved "Hearth Runes" design:

1. **The Circle (settings home):** 10 rune stones in an ellipse around a glowing hearth. The focused rune is bigger and glows, and the center shows its glyph, name, one-line summary and an "A · Open" button.
2. **The Grimoire (settings page):** opening a rune shows a two-page spellbook on parchment. The left page has the chapter numeral, big glyph, name, a short flavor line and "Page N of 10". The right page lists that rune's settings rows. A thin rune rail on the left switches chapters.
3. **Glow:** a global setting (default on) for the glow effect. Y toggles it anywhere, and so does the "Rune glow" row on the Rice page. Glow off also stops embers and flicker (it doubles as reduce-motion). Focus must stay visible with glow off.

## Ground rules

- Use the UI stack Hearth already uses for console mode. Don't add a new UI framework. Before coding, tell me which framework and renderer you found, and how you plan to draw glow (see "Glow rendering").
- The settings screen reads and writes Hearth's existing config. Every row binds to a real setting, or to a clearly marked `TODO(settings): <key>` stub. Rows never fake a saved value.
- Everything is controller-first: the stick or D-pad moves focus, A opens or activates, B goes back, LB/RB turn pages, and Y toggles glow. Mouse and keyboard work too.
- All colors, fonts, sizes, glow and motion values come from the theme (`[runes]` table in `theme.toml`, see the skill). Nothing visual is hardcoded except the defaults.
- Rune glyphs are original stroked paths on a 40×40 grid (listed below). Don't swap in Blizzard/Hearthstone, Sony, or any other company's art.
- Bundle the fonts (Cinzel, Cormorant Garamond, Inter, all SIL Open Font License) with their license files.

## Glow rendering (choose and explain)

The mockup uses two stacked blurred copies of the glyph (radius ~4 px and ~14 px at 1280×720) plus a soft halo on the stone, breathing in opacity 0.75→1 over 2.6 s. Recommended approach:
- Tessellate each glyph once (`lyon`, or `tiny-skia` paths), render it to an offscreen texture, and blur it with a separable Gaussian (in a shader if you're on wgpu, else once on the CPU with tiny-skia, and cache it).
- Draw it additively under the crisp glyph, and animate only alpha (cheap).
- Cache per (glyph, color, strength), and rebuild only when the theme changes.
- Glow strength levels: Off, Soft (2 / 5 px), Warm (4 / 12 px, the default), Blaze (6 / 22 px plus a larger halo).
- Software renderer fallback: precomputed blurred sprites only, no per-frame blur.

## Work plan

1. **Read first:** find the console-mode shell, the focus/navigation system, the input layer, the theme loader and the config store. Report back what exists and what's missing.
2. **Theme:** add the `[runes]` theme section with defaults, validation and hot reload.
3. **Glyphs:** add the 10 glyph paths and the renderer for crisp glyphs and cached glow sprites.
4. **Circle view:** layout, focus ring, the selection rule (stick moves focus; A on the focused rune opens it; mouse click focuses, then a second click opens), center hub, embers, and the bottom button-hint bar.
5. **Grimoire view:** page layout, rune rail, row types (value-with-arrow, toggle, slider, swatches), and page-turn and open/close transitions.
6. **Wire settings:** bind each row from the per-rune table to the config store. Missing keys become visible `TODO(settings)` stubs.
7. **Glow plus reduced motion:** global toggle, Y binding, Rice-page row, strength levels, embers and flicker off when glow is off.
8. **Polish and test:** 60 fps on modest hardware, scaling to 1080p/1440p/4K (all values are in 1280×720 units × scale), and screenshot tests of: circle focused (glow on/off), each grimoire page, and Rice with glow off.

At each step: build, run, and show me a screenshot or describe what's on screen before moving on.

## Acceptance criteria

- With a controller only, I can open Settings, move around the circle, open every rune, switch pages with LB/RB and the rail, change a value, toggle glow with Y, and go back with B.
- Glow off: no blur, no embers, no breathing, and focus still obvious (border, size, bright label).
- Changing `[runes]` colors in `theme.toml` restyles the screen live.
- No frame drops below 60 fps during transitions at 1080p.

---

## Essentials (in case the skill isn't loaded)

**Layout units:** 1280×720 virtual canvas, scaled uniformly. Top bar 84 px (HEARTH wordmark, breadcrumb "Settings" / "Settings · <Rune>", "Y · Glow on/off", clock). Side margin 48.

**Circle:** ellipse center (640, 372), radii 300 × 205. Rune i sits at angle `i/10·2π − π/2` (Display at the top, going clockwise). Stones are 60 px (idle) and 76 px (focused) circles; glyph 34 px; label 13 px uppercase, 1 px tracking. The hub is a 260 px disc at the center with a 72 px glyph, a 26 px Cinzel name, a 13 px summary and the "A · Open" pill.

**Grimoire:** book at (152, 96), size 1080×580, radius 10, parchment `#e9dcc0`, ink `#2b1f15`, umber `#8a4316`, dashed dividers `#c9b48f`. Left page 46% wide, padding 40/44; right page 54%, padding 32/44, rows ≥ 64 px. Rail: 120 px column with 46 px cells and 8 px gaps. Opening: fade plus scale 0.92→1 with a 24 px rise over 450 ms ease-out. Back to the circle: the ring fades in from scale 1.06.

**Colors (warm default):** background radial `#3b2314` → `#1b120c` → `#0d0907`; text `#f3e6d0`; dim `#b8a487` / `#a8957a`; ember accent `#ff9a3c`; stone idle `#221812`, focused `#3a2416`; idle stone border `rgba(255,177,92,.28)`.

**Fonts:** Cinzel (wordmark, names, numerals), Cormorant Garamond (page text and row labels, 22 px), Inter (UI text).

**Glyph paths (SVG, 40×40, stroke 2.6, round caps and joins, no fill):**
| Rune | Path |
|---|---|
| Display | `M20 4 L32 20 L20 36 L8 20 Z M20 4 V36` |
| Audio | `M12 6 V34 M12 12 L28 6 M12 20 L28 14 M28 6 V26` |
| Controllers | `M8 12 L20 28 L32 12 M20 28 V36 M14 5 H26` |
| Library | `M10 6 V34 M30 6 V34 M10 20 H30 M14 6 H26` |
| Runners | `M20 4 V36 M8 12 L20 20 L32 12 M8 28 L20 20 L32 28` |
| Accounts | `M20 4 V36 M20 10 L30 16 L20 22` |
| Network | `M6 20 H34 M20 6 V34 M10 10 L30 30` |
| Rice | `M20 4 L34 32 H6 Z M20 16 V26` |
| Session | `M8 8 L32 32 M32 8 L8 32 M20 4 V12 M20 28 V36` |
| Power | `M14 6 V34 M26 6 V34 M14 6 L26 34` |

**Settings rows per rune:**
- **I Display:** Display layout · Console shows on · Interface scale · Refresh rate · HDR · Night warmth
- **II Audio:** Output device · Interface sounds · Sound pack · Background music · Master volume
- **III Controllers:** Connected pads · Button glyphs · Remap buttons · Rumble · Stick sensitivity · Controller test
- **IV Library:** Library drives · Scan folders · Sort by · Show apps and tools · Collections
- **V Runners:** Default runner · One prefix per game · DXVK · Manage runners · Winetricks
- **VI Accounts:** Steam · Epic Games · GOG · Sign out everywhere
- **VII Network:** Download limit · Install to · Offline mode · Check for updates
- **VIII Rice:** Rune glow (toggle) · Glow strength · Candle flicker · Ink color · Page-turn sound · Shell backdrop
- **IX Session:** Start in console mode · Login session · Compositor · Display arrangement · Autostart apps
- **X Power:** Sleep · Restart Hearth · Return to desktop · Quit Hearth
