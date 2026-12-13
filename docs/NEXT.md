# Hearth: prompt for the next session

You are continuing work on **Hearth**, a BSD-first game launcher in Rust
(iced UI) in `/home/nohearth/Projects/Hearth/launcher`. It is meant to be
a native Steam client for BSD that uses little RAM, with built-in mod
management (Nexus, LOOT-style load order sorting). It works both in a
desktop window and in a controller-driven console mode.

## Read first, in this order
0. `docs/PICK-UP-HERE.md`: where things stand right now and what is open.
1. Load the `hearth-launcher` skill. Then read
   `.claude/skills/hearth-launcher/reference/status.md` and
   `reference/mods.md`.
2. `docs/WHAT-NEXT.md`: the work list, the order, and what "done" means.
3. `docs/nexus.md`: how the mod and LOOT side was built (rounds 1–6).
4. Before any Steam work: `reference/native-steam.md` and
   `docs/steam-native-plan.md`.

## How we work
- **One thing at a time.** Work on one item until it is 100% done:
  built, tested on this machine (real data where safe), shown working,
  recorded and reported. Only then move on, and ask the user before
  starting the next item. Groundwork for later items is fine, but never
  leave the current one half done.
- Check the build first: `cargo test --workspace`, then
  `cargo clippy --workspace --all-targets -- -D warnings`. Reinstall after
  changes with
  `cargo install --locked --path apps/hearth --root ~/.local`.
- Hard rules:
  - Claude cannot use sudo; give the user the commands.
  - Keep the user's details private.
  - No DRM or anti-cheat bypass, no Steam emulators, and never patch game
    binaries.
  - Never link or copy GPL code (libloot, esplugin, libloadorder); facts
    and black-box tests only.
  - Show the plan for any new dependency before adding it.
  - Test on scratch copies first.
  - Don't leave test processes running.

## Your task now
Start on **section A of `docs/WHAT-NEXT.md`: what is left for the LOOT
side.** Work through its "Left to check or finish" list one item at a
time. Ask the user before anything that touches their real game files or
needs a download.

Then **report back to the user**:
- what now works, with test results;
- what is still missing or untested for the LOOT side to be fully
  working;
- what you suggest doing next.

Keep the report short and in plain words.

Also in the list, for after the LOOT side (do not start them without the
user's OK):
- B: the Dark Souls II Nexus bug. Hearth shows no mod support for it,
  but Nexus has mods for it.
- C: native Steam, so that opening Hearth and pressing Play starts the
  game.
- D: mod management.
