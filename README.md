# Hearth

**A native game launcher and Steam client for the BSDs, written in Rust.**

Hearth signs in to Steam, shows your library, downloads your games from
Valve's servers and starts them, all without the Steam client. It's built
for FreeBSD first, with NetBSD and OpenBSD next, and aims to run on other
systems too. It does more than Steam: Epic Games, mods from Nexus Mods,
load-order sorting, Wine tools, and a console mode made for the couch and a
controller.

> **Very early in development.** Hearth runs real games every day on its
> developer's FreeBSD machine, but expect bugs and missing pieces.
> Hearth is light on purpose. It doesn't use Chromium, and console mode uses
> about 170 MB of RAM.

---

## What Hearth can do today

### Steam, without the Steam client
- **Sign in** with a QR code from the Steam mobile app or with your password
  and Steam Guard. Sign-in is remembered.
- **Library** of everything you own, with cover art, grid and list views,
  search, and per-store filters.
- **Install, update, verify and resume** games straight from Valve's content
  servers. Hearth writes a normal `appmanifest`, so the real Steam client
  sees those installs too.
- **Hearth's own Steam client library** (`hearth-steamclient`): games that
  need `steam_api` start without Steam running. Valve still checks ownership
  and DLC at every start, games get Valve's signed tickets (online login
  works), and stats and achievements come from Valve.
- Games protected by anti-cheat stay on the real Steam client unless you
  choose otherwise for that game.

### Epic Games Store
- Sign in through your browser, see your Epic library, and install, update,
  verify and uninstall games with Hearth's own downloader.
- Reuse a copy already on disk (from Heroic, Legendary or the Epic launcher)
  after Hearth checks it file by file.
- A game you own on both Steam and Epic shows up once.
- Unreal Engine and Fab content is hidden by default.

### Playing games
- Windows games run through **[Proton-CachyOS for FreeBSD](https://github.com/xaturingAI/proton-cachyos-freebsd)**,
  a native FreeBSD port of CachyOS's Proton, or through any Wine or Proton
  build you add.
- Play and Stop from Hearth, with one Wine prefix per game.
- **Wine tools**: a built-in winetricks/protontricks manager, Wine settings,
  and "run a program in this game's prefix".
- **Runner downloads** come from FreeBSD package repos, so only builds made
  for your OS are offered.
- Other stores' launchers run inside Wine. Battle.net and World of Warcraft
  work, and the EA app is next.
- Games found on any drive, including drives you plug in later.

### Mods
- **Nexus Mods**: sign in with your API key, then download straight into
  Hearth ("Mod manager download" links work too).
- Install, enable, disable and remove mods, with profiles, FOMOD installers
  and Nexus collections.
- **Load-order sorting** for Bethesda games, written from scratch to behave
  like LOOT. It uses LOOT's public masterlists, and on test sets its order
  matches LOOT's more than 99 % of the time.
- **Script extenders** (SKSE, F4SE, SFSE) installed in one click, plus the
  **me3** mod loader for FromSoftware games.

### Downloads
- One Downloads page for games, mods and tools, showing where each one comes
  from and what it's for. Downloads can be paused and resumed.
- **Gentle by default**: an optional speed limit, a choice of how many pieces
  download at once, and a "gentle on slow disks" mode, so a big download
  never makes the rest of the system crawl.

### Console mode
- A full-screen, controller-first home for the TV or couch. It's a cozy,
  firelit look you can theme and rice.
- **Hearth Runes**, the settings screen: ten rune stones around a glowing
  hearth, with each page drawn as an open spellbook.
- **Controllers**: Xbox and other pads through SDL, with stick and trigger
  calibration and an on-screen keyboard.
- **Audio**: interface sounds, theme music, an output device picker, a
  5-band equalizer (with PipeWire it applies to every program) and a
  microphone test.
- **Its own login session**: pick "Hearth (console)" at the login screen and
  get only Hearth, like a console. You can switch to your desktop from its
  menu.
- Themes: *Embers* (default), *Cherry Blossom* and *Winter Ice*.

### Command line
Almost everything also works from a terminal:

```sh
hearth --doctor                      # check the system: runners, Steam, folders
hearth steam status|relogin|logout
hearth steam install|verify <appid>  # install, update or repair a Steam game
hearth epic status|login|...       # Epic account, installs and updates
hearth nexus ...                   # Nexus Mods account, search, downloads
hearth library sync|list
hearth launch <game>
hearth mods <game> ...             # list, install, sort, remove mods
hearth tricks <game> ...           # winetricks in a game's prefix
hearth runners ...
```

---

## Not there yet

- Steam store pages, friends and chat, Steam Cloud saves, Remote Play,
  broadcasting, and the workshop
- GOG, Ubisoft and Rockstar stores
- NetBSD and OpenBSD builds (FreeBSD comes first)
- Some games still need fixes in the Proton port. See
  [`docs/game-issues.md`](docs/game-issues.md).

---

## Building

You need FreeBSD 15 (amd64) and Rust 1.99 or newer. SDL3 is needed for
controllers.

```sh
git clone https://github.com/xaturingAI/Hearth.git
cd Hearth
cargo build --release
./target/release/hearth --doctor   # tells you what is missing
./target/release/hearth            # the window
```

To install it for your user (no root needed):

```sh
cargo install --locked --path apps/hearth --root ~/.local
```

To run Windows games, install the
[Proton-CachyOS FreeBSD port](https://github.com/xaturingAI/proton-cachyos-freebsd)
or add your own Wine or Proton build in Hearth.

**Theme music** isn't in this repository, because its licence doesn't allow
hosting the tracks for download. Each theme folder's `CREDITS.txt` says
which free soundimage.org tracks to drop in. Hearth works fine without them.

### Where Hearth keeps things
| What | Where |
|---|---|
| Settings | `~/.config/hearth/config.toml` |
| Library, art, tools | `~/.local/share/hearth/` |
| Logs | `~/.local/state/hearth/logs/` |
| Passwords and tokens | your system keyring, never in plain files |

---

## Project layout

```
apps/hearth/            the app: window, console mode, command line
crates/hearth-core/     library database, config, downloads, paths
crates/providers/       hearth-steam, hearth-epic, hearth-nexus
crates/hearth-steamclient/  Hearth's own steamclient library for games
crates/hearth-mods/     mod installs, FOMOD, load-order sorting
crates/hearth-runners/  Wine/Proton builds and their downloads
crates/hearth-audio/    sound, music, equalizer
crates/hearth-input/    controllers
crates/hearth-theme/    themes
crates/hearth-art/      cover art cache
crates/hearth-secrets/  keyring access
themes/                 Embers, Cherry Blossom, Winter Ice
docs/                   plans, notes, and how each part works
```

## Licence

Hearth is under the **BSD 2-Clause** licence (see [`LICENSE`](LICENSE)).
Fonts are under the SIL Open Font License; their licence files are next to
them. Theme music credits are in each theme's `CREDITS.txt`.

Hearth isn't affiliated with Valve, Epic Games or Nexus Mods. Steam is a
trademark of Valve Corporation.
