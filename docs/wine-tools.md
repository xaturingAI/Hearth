# Wine tools (built-in winetricks / protontricks)

User request 2026-12-10: manage Wine games and apps from inside Hearth.

## What it does

For a Steam game (Proton prefix) or a local Windows program, Hearth finds
the game's prefix and the Wine build that owns it, then runs:

- **winetricks verbs** (`--unattended`), from a searchable, categorised list
  (dlls, fonts, settings, apps, benchmarks, prefix); installed verbs come
  from `<pfx>/winetricks.log`.
- **Wine tools:** winecfg, regedit, control panel, file manager, "run a
  program or installer in this prefix" (`wine start /wait /unix <file>`),
  and "stop all Wine programs" (`wineserver -k`).

Window: game page → **Wine tools**. Terminal:

    hearth tricks <game> info | verbs [word] | install <verbs…> |
                         winecfg | regedit | control | run <exe> | kill

Output goes to the screen and to `~/.local/state/hearth/logs/<id>.tricks.log`.

## How (same as protontricks)

| Game | Prefix | Wine |
|---|---|---|
| Steam | `<library>/steamapps/compatdata/<appid>/pfx` | proton-cachyos `files/bin/wine` + `wineserver` |
| Local | the prefix Play uses (`launch::local_compat`) | the runner Play uses |

Environment: `WINEPREFIX`, `WINE`, `WINELOADER`, `WINESERVER`,
`WINEDEBUG=-all`, and for Proton `WINEDLLPATH=files/lib/vkd3d:files/lib/wine`
(as the proton script sets it) with `files/bin` first in `PATH`. Code:
`crates/hearth-runners/src/tricks.rs`, `apps/hearth/src/tricks.rs`,
`ui/tricks.rs`.

## Rules

- A Proton prefix must be created by Proton (first Play); Hearth refuses to
  run tools on a missing Proton prefix instead of creating a foreign one.
- DXVK/VKD3D verbs are hidden and refused for Proton prefixes: Proton
  copies its own DLLs at every launch.
- Verbs are checked (`[A-Za-z0-9_.=-]`, not starting with `-`) so nothing is
  passed as an option.
- Nothing runs in a prefix while its game runs from Hearth (except "stop").

## Verified on FreeBSD 15.1 (winetricks 20260125, proton-cachyos 11)

- `winetricks list-all` with Proton's Wine: 550 verbs in 2 s, cached
  (`~/.cache/hearth/winetricks-verbs.txt`, refreshed when winetricks changes).
- `fontsmooth=rgb` on a new scratch prefix: 19 s, ntsync active; `win10`
  through `hearth tricks`: 7 s, logged in `winetricks.log`.
- Not yet tried on a real game prefix or a downloading verb (vcrun2022,
  corefonts): the connection here is slow; test with the user.

## Next

Console-mode Wine tools page (controller), per-game "recommended verbs"
from protonfixes, a download progress bar for verbs that fetch files.
