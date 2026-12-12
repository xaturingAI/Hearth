# Hearth: what is next

Written 2026-12-10. This is the work list. `docs/NEXT.md` is the short
prompt that sends a new session here.

## The working rule (from the user, always applies)

**One thing at a time, until it is 100% done.** Finish a piece, test it,
show it working on this machine (real game data where possible, numbers
in the report), and get the user's OK before starting the next piece.
Groundwork that helps a later task is fine, but it must not leave the
current piece half done. Do not jump ahead in this list without asking.

Done means all of these:
- built, `cargo test --workspace` and
  `cargo clippy --workspace --all-targets -- -D warnings` clean;
- tested for real: the CLI and the window (screenshot hooks), on a scratch
  copy of game data first, then the real game when it is safe;
- installed (`cargo install --locked --path apps/hearth --root ~/.local`)
  so the user's `hearth` is the new build;
- recorded in `.claude/skills/hearth-launcher/reference/status.md` and the
  matching doc (`docs/nexus.md` for mods, `docs/steam-native-plan.md` for
  Steam);
- reported to the user in plain words: what works, what was tested, what
  is still missing.

## Order

1. LOOT side: finish and report (section A).
2. Dark Souls II on Nexus: investigate and fix (section B).
3. Native Steam: "open Hearth, press Play, the game opens" (section C).
4. Mod management (section D).
5. Everything else (section E), in the order the user picks.

Ask the user before moving from one numbered item to the next.

---

## A. LOOT side (load order sorting for Bethesda games)

Where: `crates/hearth-mods/src/loot/`, `loadorder.rs`, `plugins.rs`,
`archives.rs`, `openmw.rs`; UI in `apps/hearth/src/ui/mods.rs` and
`ui/console_hub.rs`. History and design: `docs/nexus.md` (rounds 1 to 6).

Licence rule: libloot, esplugin and libloadorder are GPL-3.0. Never link
or copy their code into Hearth (BSD-2-Clause). Facts (app ids, flag
values, file names) and black-box comparison are fine. The LOOT
masterlists are CC0.

### Done (do not redo)
- Own LOOT-style sorter, with LOOT masterlists and prelude downloaded,
  plus a saved-copy fallback when offline.
- Conditions, groups, plugin rules, Bash Tags, messages, dirty/clean info,
  links, and user rules with a full editor (Desktop and console).
- Load order formats for 14 games:
  - Skyrim SE/VR/LE, Enderal (both), Fallout 4/VR, Fallout 3, New Vegas,
    Oblivion, Nehrim, Oblivion Remastered;
  - Morrowind and OpenMW;
  - Starfield (built, not tested on a real install).
- Preview, apply, undo (5 steps), "Copy load order", plugin on/off and
  ghosted plugins, and limit warnings (254/4096, light range, old header
  version).
- Exact LOOT parity, checked against libloot with a fuzzer (scratch
  harness, not in the repo):

  | Test set | Identical to LOOT |
  |---|---|
  | Small load orders | 1,000 of 1,000 |
  | Large, with rules | 399 of 400 |
  | Large, without rules | 395 of 400 |
  | Starfield | 597 of 600 |

  The rest differ only in which of two equally short rule paths is
  followed; both orders are valid.
- Real tests:
  - Skyrim SE sort (read-only);
  - Morrowind, installed by Hearth: same result as LOOT, and the restore
    is byte-exact.

- 2026-12-11, LOOT feature gaps closed (compared item by item with
  LOOT's app):
  - error when a master's header lists a non-master (sort fails, as LOOT);
  - Bash Tags already in the description (`{{BASH:...}}`) shown as
    current, and not suggested again;
  - badges: empty plugin, loads archive;
  - filters: hide inactive / without messages / notes / versions / CRCs /
    Bash Tags, and "show only plugins that conflict with X" (records or
    archive files; base game plugins not included, their records are
    not read);
  - counts row (plugins, active, errors, warnings, notes);
  - "Copy report" (LOOT's Copy content), "Copy metadata" per plugin
    (LOOT YAML, conditions kept, checked by re-parsing), "Clear all my
    plugin rules" (asks twice; groups kept);
  - console mode: counts row (A copies the report), filter switch,
    "Conflicts with N plugins…" page, copy metadata, current tags.
  Tested: 3 new unit tests; real SSE plugins read-only (FNIS.esp shown
  empty: its header says 0 records); scratch copy in the window and
  console (screenshots). Screenshot hook: `mods:<id>:sort:@filters`.
- Known differences from LOOT that stay: no drawn group graph (Hearth
  has a list editor); copied metadata has links as plain text (the
  parser drops markdown); no "Fix ambiguous load order" (Hearth writes
  its own distinct mtimes on deploy, so ties cannot happen for games it
  manages); ~1% tie-break orders (item 5 below).

- 2026-12-11 later: small leftovers closed: failed masterlist update is a
  warning with the reason (tested with the network blocked, CLI + window);
  copied metadata keeps markdown links; base-game plugins in conflict lists
  (via the masters each plugin changes); group stages view. User: Fallout 4
  real test OK.

### LOOT progress vs real LOOT (update this table as it changes)

Estimated 2026-12-11: **about 92% overall**.

| Area | Hearth | Why not 100% |
|---|---|---|
| Sorting result | 99.0% (groups-heavy) / 100% (small) | Fresh sets: 593/600 and 595/600 big with random group graphs, 600/600 and 600/600 small; real Fallout 4 + masterlist 5/5. Left (about 1%): libloot sometimes skips an overlap edge or picks a different tie-break path depending on the order of its own earlier internal searches (docs/loot-repro). Not matched black-box; Hearth's orders there are still valid |
| Masterlist format, conditions, languages | 98% | all 12 condition functions, prelude, groups, tags, translations; a real masterlist update failure tested |
| Checks and messages | 95% | LOOT's plugin/limit/header/master checks done; some Starfield-only checks untested on a real game |
| Plugin list tools (filters, copy, editors, undo) | 92% | group graph shown as stage columns, not a drawn graph |
| Games | 80% | 14 games built; real tests: Skyrim SE (read-only), Morrowind, Fallout 4. Not tested for real: FO3, NV, Oblivion, Starfield, VR, Enderal, Nehrim, Oblivion Remastered |
| Real use on the user's games | 75% | fresh Skyrim SE apply/undo cycle and RaceMenu + SKSE through Hearth still to do |

### Left to check or finish
1. **Real Skyrim SE apply cycle.** The user's own SSE: preview, apply,
   start the game through Hearth, then undo. Check that Plugins.txt and
   the restore are exact, and that the first-time cross-filesystem
   backup works on `/mnt/tank`.
2. **The mods the user uses.** Install RaceMenu (the user tested it)
   through Hearth with SKSE present, sort, and check LOOT's messages for
   it. This needs SKSE support, which is section D1. Ask the user
   whether to do that part now or later.
3. **Other games when installed.** Fallout 4 / New Vegas / Oblivion each
   need one real sort and apply. Only when the user owns and installs
   them; ask first, as downloads are large.
4. **Starfield** stays untested (not owned). Say so in every report.
5. **Remaining tie-break cases** (about 1%). Valid orders, but not
   byte-identical to LOOT. Matching them would need LOOT's internal graph
   search order, which means copying GPL code. Leave as is unless the user
   decides otherwise.
6. **UI pass on the load order page.** Desktop and console, every button
   and rule type with mouse and controller. Earlier, console Manage rows
   were not clickable (fixed). Check that nothing like that is left.
   Take screenshots with the screenshot hooks.
7. **Masterlist update and status.** Check that "Update masterlist" shows
   the masterlist date and source, and that a failed download says
   clearly it used the saved copy.

Report to the user: a list of what works (with test numbers) and what is
still not done or not tested, in plain words.

## B. Dark Souls II does not show Nexus mod support (bug)

What the user saw: in Hearth, Dark Souls II shows no mod support on the
Nexus side, but Nexus Mods does have Dark Souls II mods.

Lead (not confirmed; check it first):
- `apps/hearth/src/nexus.rs` has a `STEAM_DOMAINS` table (Steam appid to
  Nexus domain). It lists Dark Souls III (374320, `darksouls3`) but not
  Dark Souls II.
- Games missing from that table are looked up by title through
  `find_game(title)`. The Steam title is "DARK SOULS II: Scholar of the
  First Sin", which may not match Nexus' name.
- The user's copy is appid **335300** (Scholar of the First Sin). The
  original release is 236430.
- Check the real Nexus domain for Dark Souls II through the API
  (`game_by_domain`). Do not guess it.
- Also check `<data>/nexus-games.json`: a wrong cached result would stick.
- Also check how the UI decides "this game has mod support". It may hide
  the Nexus tab when the lookup fails.

Fix it so that:
- both appids map to the right game;
- Nexus search shows Dark Souls II mods;
- an nxm link for that game lands on the right library game.

Then look for other big modded games with the same problem: Dark Souls
Remastered (570940), Sekiro, Elden Ring is already in the table, Baldur's
Gate 3 is too, and so on. Add a test for the mapping.

## C. Native Steam: open Hearth, press Play, the game opens

Goal: the user opens Hearth (not Steam), presses Play, and the game
starts. They do not want Steam and Hearth both open for nothing (RAM:
Steam client 361 MB plus webhelper 1.47 GB, against about 166 MB for
Hearth).

Read first:
- `.claude/skills/hearth-launcher/reference/native-steam.md`;
- `.claude/skills/hearth-launcher/reference/one-account.md`;
- `docs/steam-native-plan.md`.

Hard limit: games that load `steam_api*.dll` need Valve's Steam client
running. No Steam emulators, no DRM or anti-cheat bypass, no patching of
game binaries. Say this plainly if asked.

Already built (phase 8 and 9.1):
- native sign-in, library, artwork, install, update and verify;
- an ownership check before install and Play;
- direct Play for games without `steam_api`.

Still needed:
1. **Bug to fix first.** The user had Steam open in the background, and a
   Steam game started from Hearth still failed with "failed to connect to
   Steam backend". Find out why (see the Steam log at
   `~/.local/state/steam/steam.log`, and how Hearth starts the game: the
   `steam://rungameid` URL or a direct start). The game must reach the
   running client.
2. **Hidden Steam client on demand (9.2).**
   - Start Steam with `-silent` only when Play needs it (steam_api games).
   - `steam.start_with_hearth = false` by default.
   - Wait until the client is logged in, then start the game.
   - After the last game exits, send `steam://exit`, but only if Hearth
     started Steam (marker file), no game is running and nothing is
     downloading.
   - Never close a Steam the user started.
   - Measure RAM before and after with `scripts/steam-rss.sh`, and ask
     the user before running it.
3. **Steam sign-in for the hidden client.** The client must already be
   logged in (remembered login). If it is not, tell the user once how to
   log in. Never handle the password in Hearth.
4. **Per-game Steam launch options for direct Play.** Read them from
   `userdata/<id>/config/localconfig.vdf`, or make Hearth's own setting
   the documented place.
5. **Play sessions.** Know when the game started and stopped (kqueue
   `EVFILT_PROC`). Close open sessions if Hearth restarts while a game
   runs.
6. **End-to-end test** on a few of the user's games: one DRM-free (direct
   start, no Steam), one steam_api game (hidden Steam starts, game runs,
   Steam stops after), and one Proton game. Report RAM and timings.

## D. Mod management (after A is done)

Where: `crates/hearth-mods/src/lib.rs` (ModStore), `apps/hearth/src/
nexus.rs`, `ui/mods.rs`, `ui/nexus.rs`, `ui/console_hub.rs`.

1. **Script extenders and custom launchers.**
   - Which: SKSE / SKSE VR, F4SE, xNVSE, OBSE, SFSE; ME2 and ME3 (Mod
     Engine) for Dark Souls / Sekiro / Elden Ring; generic, so other
     loaders fit.
   - Detect them when installed. One-click install from the official
     source (check each project's download page and licence first).
   - Play starts the extender's loader instead of the game exe.
   - Compare the game version (exe version) with the version the extender
     was built for, and warn on a mismatch before launch.
2. **Downloads tab.** One place for game installs and updates and mod
   downloads: queue, pause, resume, bandwidth limit. Downloads keep going
   when the window closes (background process the window reattaches to).
3. **Mod updates.** Check installed Nexus mods for new versions, update,
   and allow a FOMOD reinstall with new choices.
4. **Patch-type mods** (for example the DS3 Downpatcher, a `.bps` patch
   for the game exe). Hearth does not patch game binaries (project rule),
   and online play with a patched exe risks a ban. The user decides; until
   then, show a clear "Hearth does not apply exe patches" note instead of
   installing it as a normal mod.
5. **Nexus-level support for more games.**
   - Cyberpunk 2077: root-folder mods, REDmod, archive load order.
   - The Dark Souls series: ME2/ME3 profiles.
   - Each game's mod layout must be checked against how Nexus/Vortex
     installs it (facts, cited).
6. **Other mod sites** (CurseForge-style). Check each site's API and
   terms of service first, and ask the user which site.
7. **Never mod FINAL FANTASY XIV** (ban risk). Hearth may install and
   launch it later (section E), but never offers mods for it.

## E. Later (user roadmap, order decided by the user)

- **Steam tools.** Install Windows software that is on Steam (Creation
  Kit and other tools). Check how tool app ownership shows up;
  `GetOwnedGames` may leave them out.
- **Native Steam store page.** No Chromium. An optional WebKitGTK helper;
  measure its RAM first.
- **FINAL FANTASY XIV** install and login from Square Enix (no mods).
- **Game and app search; Lutris** as a backend (its API and install
  scripts).
- **Battle.net**, then the **EA app**, as launcher-backed providers.
- **Console mode:**
  - the rest of phase 5d (game details, settings, theme editor, battery);
  - 5e session (SDDM entry, gamescope);
  - apps inside console mode;
  - a performance overlay.
- **Older items:**
  - uninstall for Steam games;
  - a folder scanner for non-Steam games;
  - Epic and GOG (phases 6 and 7);
  - gamemode (needs a privileged helper: decide with the user);
  - pre-launch and post-launch commands;
  - smooth scrolling with very large libraries.

Separate from Hearth (only if the user asks): Helldivers 2 and Marvel
Rivals under Proton, using the `proton-freebsd-debug` skill.
