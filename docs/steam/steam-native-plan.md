# Steam-native Hearth: plan (2026-12-10)

The user's goal: **Hearth replaces the Steam app on BSD** — same account,
library, installs and Play button, without running a second launcher and
without paying 1.8 GB of RAM for two UIs. This plan says what can be done,
what cannot, and the order we build it in.

Read `.claude/skills/hearth-launcher/reference/native-steam.md` for the
facts and the ownership rules. This doc is the work plan.

## 1. What "replace Steam" can mean

| Layer | Owner after this plan |
|---|---|
| Sign-in, Steam Guard, QR | Hearth (steam-vent) |
| Owned library, artwork, app info | Hearth (CM + PICS) |
| Install / update / verify / uninstall | Hearth (depot downloader) |
| Launch DRM-free games | Hearth (Proton-CachyOS direct) |
| Launch Steamworks / CEG / anti-cheat games | **Valve's client, hidden and on demand** |
| Steam UI (library, store, chat) | Hearth |
| Purchases | user in a browser; Hearth never automates them |

There is no legal/technical route to launch Steamworks or CEG titles without
a real Steam client: their `steam_api` needs Valve's `steamclient`, and the
anti-cheat handshake expects the real client. Emulating it is DRM/anti-cheat
bypass and is forbidden. So we make the client **invisible and temporary**,
not pretend it is gone.

## 2. RAM budget on this machine (measured 2026-12-10)

| State | RSS |
|---|---|
| Steam open with store/library page | client 361 MB + webhelper 1,466 MB = **~1.8 GB** |
| Hearth (idle window) | to be measured; UI only, no Steam |
| Steam hidden, no UI (target) | measure with `scripts/steam-rss.sh` |
| Steam stopped, DRM-free game | 0 MB Steam |

The `steamwebhelper` CEF tree is the target. Do not kill it as a guess: test
whether `-silent` even creates it, then whether killing it keeps the game
alive and whether Steam respawns it. Only then decide if trimming is a
default or an opt-in.

## 3. Work phases

### 9.1 Ownership gate (built 2026-12-10)

- `hearth-steam`: `library::owns_now` using
  `CMsgClientGetAppOwnershipTicket` (message 857; reply 858), sent with
  `conn.job` so the reply is matched by job id.
- Install/update/verify: `steam_install::run_inner` refuses an app not in
  `GetOwnedGames` before downloading; the existing DLC-depot filter stays.
- Direct launch (no client): `launch::run` calls `ensure_owned` before
  spawning; live ticket wins, offline falls back to the cached `games.owned`
  row (allow only if true).
- Through-Steam launch: not blocked on the cache (family sharing is
  legitimate); Steam checks.
- Tests: `direct_launch_needs_a_live_licence` covers owned/unowned/offline.
- Acceptance: a random unowned appid cannot be installed or direct-launched;
  an owned app still installs and launches; a through-Steam shared game is
  not blocked by us.

### 9.2 Stop paying for Steam when it is idle

- Config defaults: `steam.start_with_hearth = false`,
  `steam.stop_when_idle = true`.
- Remove the startup `start_steam_silently` call and the 30 s keep-alive from
  the default path (keep the option for users who want a warm client).
- `send_steam_url` starts `-silent` on Play. A marker file records that
  Hearth started it.
- After the last Steam game exits, `maybe_stop_steam` checks: marker exists,
  no app running in `console_log.txt`, no `steamapps/downloading` entries in
  any library, then sends `steam://exit` and deletes the marker.
- Never stop a Steam the user started (no marker).
- Acceptance: Hearth open + idle = no Steam process; Play a Steamworks game =
  client starts hidden; exit the game = client exits within a few seconds;
  Play again = it starts again. A user-started Steam is untouched.

### 9.3 Finish the no-client loop

- Uninstall (ask, remove the install dir and ACF, rescan).
- Download queue, pause/resume, bandwidth limit, and a detached background
  service so installs survive closing the window (NEXT.md 1-3).
- Adopt open play sessions on Hearth restart (NEXT.md 4).
- Per-game Steam launch options for direct play (NEXT.md 6), or document
  Hearth's field as the source of truth.
- Acceptance: install a game, close Hearth, reopen: progress is still there
  or the install finished; uninstall leaves no ACF; a direct launch picks up
  the same args the user set in Hearth.

### 9.4 Measure and trim the hidden client

- `scripts/steam-rss.sh`: total RSS for the Steam tree and webhelper count.
- Test matrix: `steam -silent` (no window), open main once, game running,
  after `steam://exit`.
- If killing `steamwebhelper` keeps the game and the client recovers, add
  `steam.trim_webhelper = true` as an **opt-in** with a UI note. If it
  respawns or breaks, document "not viable" and move on.
- Acceptance: a table of measured MB before/after; no claim without it.

### 9.5 Steam features that make it feel native

Priority after the loop works:
- Playtime/presence report to Steam (`CMsgClientGamesPlayed`) so the profile
  shows the game and hours move.
- Cloud saves (UFS/Cloud service) for games Hearth installs directly.
- Optional: friends/chat over CM (read-only first), not the overlay.
- Do not build: store checkout, trading, market, workshop publishing.

## 4. What else Hearth needs to be a good BSD launcher

From `docs/NEXT.md`, in the order that matters for a "daily driver":
1. Downloads that survive the window, queue, bandwidth limit.
2. Uninstall + free-space handling.
3. Open-session recovery; one place to see "what is running".
4. Gamemode helper (root step agreed with the user), pre/post-launch hooks.
5. Phase 5 console shell + controller (SDL3, focus nav, on-screen keyboard).
6. Folder scanner + SteamGridDB art for non-Steam games.
7. Epic and GOG providers.
8. Packaging: FreeBSD port skeleton, then pkgsrc/OpenBSD when those Wine
   ports are usable.
9. Platform paths: move `/usr/local` constants into `hearth-platform` with
   `cfg` per BSD; keep `/proc` out of native code.

## 5. Non-goals / hard limits

- No Steam emulator, Goldberg, Steamless, CEG key extraction, anti-cheat
  bypass or game binary patching.
- No purchases, trading, market or key resale automation.
- No claim that a Steamworks game runs "without Steam" on NetBSD/OpenBSD;
  those platforms have no client, so those titles are unsupported.
- No killing a Steam client the user started.

## 6. Verification

```
cd ~/Projects/Hearth/launcher
cargo test
/usr/local/bin/cargo-clippy clippy --workspace --all-targets -- -D warnings
cargo install --locked --path apps/hearth --root ~/.local
hearth --doctor
```

Live checks to run with the user:
1. `hearth library sync`; pick a game the account does not own and confirm
   install/launch refuses with a clear message.
2. Quit Steam; open Hearth; `pgrep -fl steam` must be empty.
3. Play a Steamworks title (Farlight 84): Steam starts hidden, game runs.
4. Quit the game: `steam://exit` runs, `pgrep -fl steam` empty, Hearth's
   playtime row closed.
5. Play a DRM-free installed game (Class of '09): no Steam process at all.
