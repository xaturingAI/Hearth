# Downloads tab (WHAT-NEXT D2)

Started 2026-12-11 (user: "start on the Download tab").

## Built

- `hearth-core::downloads`: one list of everything Hearth downloads
  (Game, Mod, Collection, Tool; Package reserved for system packages).
  Each entry: title, game it is for, source ("Steam", "Nexus Mods",
  "GitHub") and detail (app id; domain · mod · file; repo · asset), page
  link, state (waiting / queued / downloading / installing / paused / done
  / failed / cancelled), progress and bytes, start/end time, the file, and
  how to start it again (`Again`). Saved in `<data>/downloads.json` on
  state changes; running work is marked "stopped when Hearth closed" at the
  next start; paused work stays paused; 500 finished entries kept; a
  success removes earlier failed tries of the same thing.
- Hooked in: Steam installs/updates/verifies (`ui/downloads.rs`, resume
  continues the same entry), Nexus downloads (`ui/nexus.rs` `enqueue` +
  `set_state`; script extenders count as Tools; links from the website get
  the mod's real name from Nexus v1 `/games/{domain}/mods/{id}.json`, fixes
  mods named by UUID archive names), me3 (`downloads::me3_install`, with
  byte progress).
- Desktop: sidebar "Downloads" (• while busy) with up to 3 live items;
  page with filters (All/Games/Mods/Tools), Now and Finished sections,
  Pause / Resume / Try again / Open its page (asks first) / Remove / Clear
  history.
- Console: quick menu "Downloads (n now)" → screen; A pauses / resumes /
  tries again / opens the waiting page.
- Quitting (window close button, Exit) while something downloads asks
  "Keep Hearth open / Quit anyway" (desktop banner, console quick menu).

## Tested

Unit tests (lifecycle, restart, cap, retry cleanup); scratch: a real me3
download from GitHub (progress, done 7.4 MB, history after restart,
interrupted entries with Try again), console screen, quit question.

## Not yet

- Downloads continuing with the window closed (needs a background
  process: design decision for the user).
- Pause/cancel for Nexus and tool downloads (Steam has pause/resume).
- Speed/limit settings; collection archive itself as an entry; system
  packages (planned).

## How hard downloads go (`[downloads]`, 2026-12-18)

Added after a 50 GB Steam download onto a 5400 rpm USB disk over ath10k
wifi made the system crawl (and the wifi firmware crash took the kernel down).

| Key | Default | What it does |
|---|---|---|
| `parallel` | 8 (was 24 for Steam) | pieces fetched at once, Steam and Epic |
| `limit_mb` | 0 (none) | one speed limit, MB/s, shared by every running download; changes apply at once |
| `gentle_disk` | true | `fdatasync` each file every 64 MB written, so the download slows to the disk's speed instead of piling up dirty data |

Set on the Downloads page (window) and the console's Network rune.
Code: `hearth_core::pace` (limiter + `Pace`), used by
`hearth-steam/src/content/install.rs` and `hearth-epic/src/install.rs`.
Steam resume also skips reading the never-written parts of a file
(`SEEK_DATA`/`SEEK_HOLE`, measured before the file is touched).
