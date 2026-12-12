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

## Not done yet

- Battery level, rumble on confirm, a controller test screen inside Hearth
  (the example above is the stand-in), glyph drawings (the hint line uses
  text symbols), custom mappings (`SDL_GAMECONTROLLERCONFIG` works already,
  SDL reads it).
- Raw evdev fallback: not needed so far, since SDL covered every pad tested.
  Revisit only if a pad works in `evtest` but not in SDL.
