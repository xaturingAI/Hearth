# Nexus Mods in Hearth

User goal (2026-12-10): find, download and manage mods without leaving
Hearth (Desktop and console), Mod Organizer 2 / Vortex-style but built in
and BSD-first. Sources for every endpoint: `crates/providers/hearth-nexus/src/lib.rs`.

## Sign-in
- **API key (works now):** Manage → Mods → Sign in → "Get my API key"
  asks, then opens the API Access page in the user's default browser
  (`xdg-settings get default-web-browser` → desktop file `Name=`), then
  "Paste the key from the clipboard" (console) or the key field (Desktop
  Accounts). Checked with `/v1/users/validate`, stored in hearth-secrets
  (`nexus:api-key`), never logged. CLI: `hearth nexus login <key>`.
- **"Sign in with Nexus" (SSO):** built (`hearth_nexus::sso`,
  `wss://sso.nexusmods.com`, protocol 2) but off until Nexus Mods staff
  issue Hearth an application id → `[nexus] sso_application = "<id>"`.
  Per the API acceptable use policy, a public release must be registered
  with Nexus (support@nexusmods.com); personal keys are fine in testing.

## Downloads
- Browse (GraphQL v2, no login): most endorsed mods, search (keyboard),
  a mod's files (main first), collections and their file lists.
- Premium: `/v1/.../download_link.json` directly. Free: Hearth asks, opens
  the file's page (`?tab=files&file_id=..&nmm=1`), the user presses
  "Mod Manager Download", the site calls `hearth --nxm <link>` (handler:
  `~/.local/share/applications/hearth-nxm.desktop` + `xdg-mime default`),
  which hands the link to the running Hearth over
  `$XDG_RUNTIME_DIR/hearth.sock`, or handles it itself if none runs.
- One download at a time; each finished file is unpacked as a mod, turned
  on and deployed (later, if the game is running). Collections queue their
  required files; free accounts get one browser page after another.

## Mod management (hearth-mods)
Profiles (each its own on/off set and order; new profile = all off), all
mods off / back on, priority with LB/RB, vanilla restore, Plugins.txt.

## Collections: the curator's instructions (built 2026-12-10)

Installing a collection first downloads the collection's own archive
(GraphQL `collectionRevision.downloadLink` → GET it on api.nexusmods.com
with the key → `download_links[].URI`, node-nexus-api
`getCollectionDownloadLink`) and reads `collection.json` from it (Vortex
collections extension `ICollection.ts`). Hearth then queues the required
files phase by phase, gives each FOMOD its saved choices (installed
without asking), saves the curator's plugin order (`plugin-order.json`),
and lists mods that are not on Nexus (other sites, "manual") with the
curator's notes in the banner / console status. If the archive cannot be
read (e.g. Nexus refuses it for the account), the files are still queued
and installers ask the player.

## FOMOD installers (built 2026-12-10)

`crates/hearth-mods/src/fomod.rs`: ModuleConfig.xml v5 (schema:
github.com/GandaG/fomod-schema), UTF-8/UTF-16, steps with `visible`
conditions, the five group types, Required/Recommended/NotUsable/
CouldBeUsable (also flag/file-dependent types), condition flags,
conditional file installs, priorities, case-insensitive paths. Choices
are stored per mod in Vortex's `installerChoices` format. UI: console
(controller: A select, ▶/RB next, ◀/LB previous, B back/cancel) and a
Desktop page; one chooser at a time, the rest queue. C# script
installers are not supported; game/FOMM version checks count as met.

## Load order: Hearth's LOOT-style sort (built 2026-12-10)

`crates/hearth-mods/src/loot/` (BSD-2-Clause), written from LOOT's
documentation only (libloot `docs/api/sorting.rst`, `docs/metadata/*`),
never from libloot's GPL code:
- **Masterlist**: LOOT's community masterlists (CC0-1.0,
  github.com/loot/<game>, branch `v0.29`) + `loot/prelude`, downloaded at
  most daily to `~/.cache/hearth/loot/<repo>/`, cached copy used offline.
  Parsed only while sorting (yaml-rust2 + regex, approved 2026-12-10):
  Skyrim SE list (3,172 entries) in ~0.26 s.
- **Conditions**: the documented language (`file`, `active`, `many`,
  `is_master`, `checksum`, `version`, `product_version` from the exe's
  VS_FIXEDFILEINFO, ...), three-valued: unknown counts as false.
- **Sort**: masters / non-masters separately; hard rules (masters, `req`,
  `after`; a cycle aborts with a readable message), groups (cycle-safe),
  record overlap (plugin records scanned; more overrides loads first),
  asset overlap (BSA v103–105 / BA2 asset paths of the archives each
  plugin loads: Skyrim `<p>.bsa` + `<p> - Textures.bsa`, Oblivion/FO3/NV
  BSAs starting with the plugin name, Fallout 4 `<p> - *.ba2`; the
  plugin with more assets loads first when records do not decide),
  then a stable topological sort that keeps the current order. Base game
  + Creation Club plugins from `Skyrim.ccc`/`Fallout4.ccc` are fixed.
- **Messages**: missing masters/requirements, incompatibilities, dirty
  plugins (CRC-32, cached by size+mtime), conditional masterlist messages.
- **Your rules**: `hearth-rules.yaml` in the game's mod folder (LOOT
  userlist format: group + load after); a LOOT `userlist.yaml` placed
  there is read too. Edited from the Desktop Load order tab and console
  Mods → Load order → plugin → Group / Load after… / Clear.
- CLI: `hearth mods <game> sort [--offline]`.

Checked: real Skyrim SE Data read-only (groups, dirty CC/DLC data, game +
SKSE version messages correct); scratch game with 6 test mods (masters,
groups, overlap, user rules beating overlap). Cached sort 0.58 s, peak
125 MB for the whole CLI process, freed after sorting.

Asset overlap checked 2026-12-10: all 23 real Skyrim SE BSAs read
(6–73 ms each); scratch mods sharing an archive path sorted by asset
count. BA2 reader tested with a built archive only (no Fallout 4 here).

Finished 2026-12-10 (after the user hit "Cross-device link" with the
game on /mnt/tank and Hearth's data in ~):
- Game files replaced by mods are backed up on the game's filesystem
  (`<game>/.hearth-backup/`, a rename); Plugins.txt/loadorder.txt backups
  are copied (keeping mtimes) when the filesystems differ.
- Load order files per game (libloadorder book): Skyrim SE/Fallout 4
  `*` lines (official + Creation Club plugins not listed, off = no `*`),
  Skyrim `plugins.txt` + `loadorder.txt`, Oblivion/Fallout 3/NV plugin
  modification times (restored on undeploy) + plain `plugins.txt`;
  Windows-1252 encoding (unrepresentable names skipped).
- Plugins installed outside Hearth (e.g. FNIS.esp) are kept with their
  on/off state and sorted too; the user's files come back byte-for-byte.
- Masters: `.esm`/`.esl` only count in Skyrim SE/Fallout 4; flag only in
  older games. Missing masters reported for active plugins only.
- Tie-break: a plugin only moves earlier when a rule demands it (LOOT's
  pinning idea), everything else keeps its order.
- Bash Tags suggestions (add/remove, conditions) shown per plugin.
Checked end-to-end with the game on ZFS and Hearth's data on tmpfs.

Also finished (same day): Morrowind (TES3 plugins from UESP's format
pages, records compared by type+ID with overrides counted against the
masters, `Data Files`, `[Game Files]` in Morrowind.ini edited in place
and restored, plugin times), plugin limits (254/255 full, 4096 light),
light plugins with records outside their range (LOOT changelog ranges),
"verified clean" notes, masterlist `url`s (Nexus links open the mod's
files inside Hearth, also for missing requirements), undo last sort
(`hearth mods <g> sort --undo`, Desktop and console buttons).

LOOT feature parity (2026-12-10, round 3): sort shows the result first
with Apply / Discard (CLI `sort` previews, `--apply` writes, `--undo`,
`--update` re-downloads the masterlist); masterlist status line and
"Update masterlist"; per-plugin on/off (plugins installed outside Hearth
and single plugins of a mod), ghosted `.ghost` plugins un-ghosted while
on and re-ghosted on undeploy; full user rules (group, load after,
requires, incompatible, notes with level, Bash Tags, each removable,
clear all) and a groups editor (own groups + what they load after), in
Desktop and console (on-screen keyboard for text); masterlist messages in
the user's language (LC_ALL/LC_MESSAGES/LANG, LOOT's matching rules);
plugin version/CRC/type shown; search box. OpenMW: `openmw.cfg`
(`data=` folders, `content=` order kept with `.omwscripts`), no forced
master order, Morrowind masterlist; library entries whose program is
`openmw` use it.

Round 4: your own dirty/clean records (CRC of the installed version,
tool and counts: "SSEEdit 4.1.5 itm 3 udr 2 nav 0"), download links and
group descriptions (all in `hearth-rules.yaml`, LOOT userlist format);
custom masterlist source per game and custom prelude (`[loot]` in
config.toml: web address cached and re-fetched when it changes, or a local
file read as is; `hearth mods <g> masterlist-source <url|file|default>`,
Desktop "Masterlist source", console Load order → Masterlist source).
A failed download falls back to the saved copy from the same address.

Round 5: more games (Skyrim VR 611670, Fallout 4 VR 611660, Enderal
933480, Enderal SE 976620, Nehrim 1014940 with its NehrimFiles folder,
Oblivion Remastered 2623190 with plugins.txt/loadorder.txt in
OblivionRemastered/Content/Dev/ObvData/Data), LOOT's masterlist choice
for each; store-specific AppData folders (GOG/Epic/Microsoft Store,
Enderal by "Enderal Launcher.exe"); Oblivion's bUseMyGamesDirectory=0;
Skyrim hardcodes only Skyrim.esm (fixed: Update.esm was wrongly fixed);
LOOT's minimum header version warning (values from LOOT
game_settings.cpp). Facts from LOOT/libloadorder sources (app ids, folder
names, version numbers), behaviour code not copied.

Round 6 (exact LOOT parity, Starfield): checked by differential testing
against libloot built separately as a reference (never linked; scratch
harness + generated plugins). Matching now: LOOT's validation (rules
making a master load after a non-master, or anything after a blueprint
master, stop the sort), overlap edges tried in LOOT's order with its
asset rule (assets decide only when archives share files; a plugin with
no overrides and no assets is skipped), and LOOT's documented tie-break
(walk the current order, pin plugins that must move, add tie-break edges
only when not implied). Results: 1,000/1,000 small cases, 399/400 large
with rules, 395/400 large without, Starfield 597/600; the rest differ only
in which of two equally short paths the search takes (both orders valid).
Real Morrowind installed by Hearth: same result as LOOT, exact restore.

Starfield (1716740): light flag 0x100 / .esl (not with update flag
0x200), medium 0x400, blueprint 0x800 (facts from esplugin); FormIDs
resolved by the masters' scales; blueprint masters sort last and keep
their order through file times; blueprint and BlueprintShips plugins are
not written to plugins.txt; BlueprintShips-X.esm is active with X;
Starfield.ccc in My Games wins over the game folder's; hardcoded plugins
as libloadorder lists them; masterlist "starfield". Not tested on a real
install (not owned).

Starfield (earlier note, now superseded): not supported on purpose. Its official plugin list, medium and
blueprint plugin types, implicit BlueprintShips activation and sTestFile
ordering changed with game patches through 2025 (libloot changelog), the
flag values are not in documentation Hearth may use, and the user does
not own the game, so nothing could be tested.

Round 7 (2026-12-11, sorting parity rework): a scratch harness again
(libloot 0.29.8 built separately, called as a black box; its trace log
used as an oracle; generated plugins with random group graphs). Found
and fixed: group edges now follow LOOT's documented depth-first search
(groups in byte order, first pass skips `default` plugins, last pass from
`default`); tie-break per LOOT's trace: the current->next edge is added
even when implied (only skipped if that edge exists, or when next is
already placed), the first pair's path starts the order, pinned paths
exclude `current` (which then joins the end), no extra pin of the last
vertex, result = topological sort; the base-game stand-in only links to
plugins that have it as a master. Results: 591/600 big group-heavy cases
(old 548), 600/600 small (old 592), real Fallout 4 + real masterlist 5/5.
`HEARTH_LOOT_LL=1` makes Hearth print its tie-break steps in libloot's
own log wording for step-by-step diffs. Remaining: which path the search
picks in some pinning steps.

Round 7b (2026-12-11, remaining 1.5%): user chose Hearth's own code only
(no reading libloot source). Black-box findings so far:
- The 9 remaining big-case failures split into (A) overlap edges Hearth
  adds that libloot never adds, and (B) a different plugin pinned in the
  tie-break (path choice).
- (A): group edges match libloot line for line (`HEARTH_LOOT_LL=1` now
  also logs group and overlap edges in libloot's wording). libloot adds
  an overlap edge even when the order is already implied, and in small
  isolated tests it adds every overlap Hearth does. A shrunk 9-plugin
  case (docs/loot-repro/overlap-skip-500516, groups: P5/P11 gamma, P14
  eps) shows libloot silently not adding P1 -> P20 while it skips
  P21 -> P6 for a cycle; removing P21 brings P1 -> P20 back. So one
  overlap cycle affects other overlap edges in libloot (batch-like);
  the exact rule is the next thing to pin down.
- Shrunk further to 5 plugins (docs/loot-repro/README.md): whether libloot
  even considers the overlap edge P1 -> P20 depends on the ORDER of its
  earlier group-edge cycle checks (same checks, same graph relation, only
  the order differs). That is internal search state not described in
  LOOT's docs; matching it black-box would mean guessing its code.

Round 7c (2026-12-11): two more rules matched (black box): each group
search start uses its own visited set (a group reached again from another
start is searched again; finished groups are not starts again), and the
first tie-break pair always gets its current->next edge while later pairs
with an unplaced current skip it when the order is already implied.
Results: 593/600 and 595/600 big group-heavy sets, 600/600 x2 small, real
Fallout 4 5/5. What is left behaves like hidden search state in libloot
(same graph, different answer depending on the order of earlier checks);
tried and ruled out: skipping implied overlap edges, extra masters,
loading before masters, light plugins, remembered path answers.
