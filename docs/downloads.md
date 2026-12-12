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
