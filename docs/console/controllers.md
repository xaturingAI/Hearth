# Controllers on FreeBSD (Hearth console mode)

Hearth reads gamepads through **SDL3** (`crates/hearth-input`, pkg `sdl3`,
linked as `libSDL3.so`). SDL is used only for its gamepad subsystem: the
controller mapping database, hotplug and its HIDAPI drivers.

## Test your controller

    cd launcher && cargo run -p hearth-input --example pads

It prints `Connected { name, kind }` and every press. `kind` picks the button
names in the hint line (Xbox, PlayStation, Nintendo, generic). In console
mode the connected pad's name is shown in the top bar.

## How pads are reached here

| Pad | Path on FreeBSD 15.1 | Notes |
|---|---|---|
| Xbox One / Series (USB) | vendor-class USB device (`ugen`), opened by SDL's HIDAPI driver through **libusb** | `/dev/usb/*` is `root:operator 0660`; the user must be in `operator` (nohearth is). Verified 2026-12-10 with an Xbox One S pad. |
| HID pads (PlayStation, generic) | `/dev/hidraw*` (`hidraw(4)`, `usbhid(4)`) | SDL finds them through devd/udev discovery |
| Xbox 360 (USB) | `xb360gp(4)` → `/dev/input/event*` | evdev; `/dev/input/*` is `root:input`: add the user to `input` |
| PlayStation 4 | `ps4dshock(4)` → evdev, or hidraw | as above |

Group changes (`pw groupmod input -m nohearth`) take effect at next login.

## One program at a time

A USB pad opened through libusb can be held by **one process**. Wine's
`winebus.sys` (in `winedevice.exe`) opens it while a game runs, so:

- Hearth's console mode **closes SDL and releases the pads while a game
  started from Hearth runs**, and opens them again when it exits.
- A game started from somewhere else (Steam) while Hearth's console is open
  may not see the pad. Leave console mode or start games from Hearth.

Seen 2026-12-10: after Silent Hill f (through Steam) had used the Xbox pad,
SDL could no longer open it, also from a plain SDL test program, until the
pad was re-plugged (still being confirmed). If the pad does not show up,
unplug and plug it in again, then rerun the test above.

## A mouse can block every controller (found 2026-12-13)

SDL's libusb pass asks every USB HID device for its strings. The Corsair
Scimitar mouse here (`1b1c:1b3e`) never answers, and SDL's start blocked in
the kernel (`usbd_do_request_flags`), so Hearth saw no pads at all. Hearth now
reads `usbconfig dump_device_desc dump_curr_config_desc` before starting SDL
and puts every device with a boot keyboard/mouse interface (HID protocol 1
or 2; Valve devices kept) into `SDL_HIDAPI_IGNORE_DEVICES`. A watchdog thread
reports "not answering" when SDL is silent for 8 s (a pad a game left in a
bad state: unplug and plug it in again; `usbconfig reset` needs root).

Console mode shows controllers: the top bar names the pad (or "No
controller" / "Controller not answering"), and a notice appears when a pad
is plugged in or unplugged. Settings → Controllers has stick sensitivity,
trigger point and **Test and calibrate** (live sticks/triggers; A stores the
left stick's rest position as its centre, X resets). These change Hearth's
menus only; games read pads themselves.

Owner-confirmed 2026-12-13 (Xbox One S, USB, Corsair mouse plugged in): sticks, d-pad, buttons and trigger pressure all show correctly in Settings → Controllers → Test and calibrate.

## Not done yet

- Battery level, rumble on confirm, a controller test screen inside Hearth
  (the example above is the stand-in), glyph drawings (the hint line uses
  text symbols), custom mappings (`SDL_GAMECONTROLLERCONFIG` works already,
  SDL reads it).
- Raw evdev fallback: not needed so far, since SDL covered every pad tested.
  Revisit only if a pad works in `evtest` but not in SDL.
