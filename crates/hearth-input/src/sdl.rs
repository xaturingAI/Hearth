//! SDL3 backend. SDL is used only for its gamepad subsystem (no video):
//! its mapping database, hotplug and HIDAPI drivers. Everything SDL runs on
//! one thread, as SDL requires.

use crate::{Button, Event, PadKind, Repeater, is_direction, stick_direction_cal, trigger_press};
use sdl3::event::Event as SdlEvent;
use sdl3::gamepad::{Axis, Button as SdlButton, Gamepad, GamepadType};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Per open pad: the SDL handle (closing it on drop) and direction state.
struct Pad {
    _handle: Gamepad,
    dpad: Vec<Button>,
    stick: Option<Button>,
    stick_xy: (i16, i16),
    right_xy: (i16, i16),
    trigger_raw: (i16, i16),
    triggers: (bool, bool),
    /// When the last `Axes` report went out (about 30 a second).
    reported: Option<Instant>,
    repeat: Repeater,
}

/// What the SDL thread tells the forwarding thread.
enum Note {
    Event(Event),
    /// SDL is up.
    Started,
    /// The loop is alive (every second).
    Beat,
}

/// Seconds without a word from SDL before the user is told it is stuck.
const STUCK_AFTER: Duration = Duration::from_secs(8);

pub fn spawn(mut send: impl FnMut(Event) -> bool + Send + 'static, stop: Arc<AtomicBool>) {
    let (tx, rx) = std::sync::mpsc::channel::<Note>();
    let sdl_stop = stop.clone();
    // SDL runs on its own thread. It can block inside the kernel on a USB
    // device that never answers, so a second thread forwards its events and
    // says so when it goes quiet, instead of Hearth silently seeing no pads.
    let spawned = std::thread::Builder::new().name("hearth-input".into()).spawn(move || {
        let mut out = |e: Event| tx.send(Note::Event(e)).is_ok();
        let mut note = |n: Note| tx.send(n).is_ok();
        if let Err(e) = run(&mut out, &mut note, &sdl_stop) {
            tracing::warn!("controller input: {e}");
            let _ = tx.send(Note::Event(Event::Unavailable(e)));
        }
    });
    if let Err(e) = spawned {
        tracing::warn!("controller input thread: {e}");
        return;
    }
    let forward = std::thread::Builder::new().name("hearth-input-watch".into()).spawn(move || {
        let mut started = false;
        let mut stuck = false;
        loop {
            match rx.recv_timeout(STUCK_AFTER) {
                Ok(n) => {
                    if stuck {
                        stuck = false;
                        tracing::info!("controller input answers again");
                    }
                    let e = match n {
                        Note::Event(e) => e,
                        Note::Started => {
                            started = true;
                            Event::Ready
                        }
                        Note::Beat => continue,
                    };
                    if !send(e) {
                        stop.store(true, Ordering::Relaxed);
                        return;
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    if !stuck {
                        stuck = true;
                        let why = if started {
                            "A controller stopped answering. Unplug it and plug it in again."
                        } else {
                            "Controllers are not answering. Unplug the controller and plug it in again."
                        };
                        tracing::warn!("controller input: no answer from SDL for {} s ({})", STUCK_AFTER.as_secs(), if started { "running" } else { "starting" });
                        if !send(Event::Stuck(why.into())) {
                            stop.store(true, Ordering::Relaxed);
                            return;
                        }
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    });
    if let Err(e) = forward {
        tracing::warn!("controller input watch thread: {e}");
    }
}

/// Keeps SDL's USB pass away from mice and keyboards (see
/// `non_controllers_from_usbconfig`).
fn ignore_non_controllers() {
    #[cfg(target_os = "freebsd")]
    {
        let Ok(out) = std::process::Command::new("/usr/sbin/usbconfig").args(["dump_device_desc", "dump_curr_config_desc"]).output() else { return };
        let list = crate::non_controllers_from_usbconfig(&String::from_utf8_lossy(&out.stdout));
        if !list.is_empty() {
            let mut hint = crate::ignore_hint(&list);
            // Keep what the user set themselves.
            if let Ok(user) = std::env::var("SDL_HIDAPI_IGNORE_DEVICES")
                && !user.trim().is_empty()
            {
                hint = format!("{user},{hint}");
            }
            tracing::info!("controller input: SDL leaves these USB devices alone: {hint}");
            sdl3::hint::set("SDL_HIDAPI_IGNORE_DEVICES", &hint);
        }
    }
}

fn run(send: &mut impl FnMut(Event) -> bool, note: &mut impl FnMut(Note) -> bool, stop: &AtomicBool) -> Result<(), String> {
    // Hint names from SDL_hints.h (SDL 3.4). SDL must not install its own
    // SIGINT/SIGTERM handlers in Hearth's process, and must deliver pad
    // events although no SDL window has focus (Hearth's window is iced's).
    sdl3::hint::set("SDL_NO_SIGNAL_HANDLERS", "1");
    sdl3::hint::set("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1");
    ignore_non_controllers();
    let ctx = sdl3::init().map_err(|e| e.to_string())?;
    let gamepads = ctx.gamepad().map_err(|e| e.to_string())?;
    let mut pump = ctx.event_pump().map_err(|e| e.to_string())?;
    tracing::info!("controller input: SDL {}", sdl3::version::version());
    let mut pads: HashMap<u32, Pad> = HashMap::new();
    if !note(Note::Started) {
        return Ok(());
    }
    let mut beat = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        if beat.elapsed() >= Duration::from_secs(1) {
            beat = Instant::now();
            if !note(Note::Beat) {
                return Ok(());
            }
        }
        // Wake at least every 16 ms so held directions repeat on time.
        let first = pump.wait_event_timeout(Duration::from_millis(16));
        let events: Vec<SdlEvent> = first.into_iter().chain(pump.poll_iter()).collect();
        for ev in events {
            let out = match ev {
                SdlEvent::GamepadAdded { which, .. } => match gamepads.open(which) {
                    Ok(p) => {
                        let id = which.raw();
                        let name = p.name().unwrap_or_else(|| "Controller".into());
                        let kind = kind_of(p.r#type());
                        tracing::info!("controller connected: {name} ({kind:?})");
                        pads.insert(
                            id,
                            Pad {
                                _handle: p,
                                dpad: Vec::new(),
                                stick: None,
                                stick_xy: (0, 0),
                                right_xy: (0, 0),
                                trigger_raw: (0, 0),
                                triggers: (false, false),
                                reported: None,
                                repeat: Repeater::default(),
                            },
                        );
                        vec![Event::Connected { pad: id, name, kind }]
                    }
                    Err(e) => {
                        tracing::warn!("opening controller: {e}");
                        vec![]
                    }
                },
                SdlEvent::GamepadRemoved { which, .. } => {
                    pads.remove(&which.raw());
                    vec![Event::Disconnected { pad: which.raw() }]
                }
                SdlEvent::GamepadButtonDown { which, button, .. } => {
                    let id = which.raw();
                    match (map_button(button), pads.get_mut(&id)) {
                        (Some(b), Some(p)) if is_direction(b) => {
                            p.dpad.retain(|&d| d != b);
                            p.dpad.push(b);
                            vec![]
                        }
                        (Some(b), _) => vec![Event::Press { pad: id, button: b, repeat: false, stick: false }],
                        _ => vec![],
                    }
                }
                SdlEvent::GamepadButtonUp { which, button, .. } => {
                    let id = which.raw();
                    match (map_button(button), pads.get_mut(&id)) {
                        (Some(b), Some(p)) if is_direction(b) => {
                            p.dpad.retain(|&d| d != b);
                            vec![]
                        }
                        (Some(b), _) => vec![Event::Release { pad: id, button: b }],
                        _ => vec![],
                    }
                }
                SdlEvent::GamepadAxisMotion { which, axis, value, .. } => {
                    let id = which.raw();
                    let Some(p) = pads.get_mut(&id) else { continue };
                    axis_motion(id, p, axis, value)
                }
                // SDL posts a Quit event on its own (signals, no windows);
                // Hearth's window decides when to quit, so it is ignored.
                _ => vec![],
            };
            for e in out {
                if !send(e) {
                    return Ok(());
                }
            }
        }
        // Held directions: the newest d-pad button wins over the stick.
        let now = Instant::now();
        for (&id, p) in pads.iter_mut() {
            let held = p.dpad.last().copied().or(p.stick);
            let stick = p.dpad.is_empty() && p.stick.is_some();
            if let Some((button, repeat)) = p.repeat.update(held, now)
                && !send(Event::Press { pad: id, button, repeat, stick })
            {
                return Ok(());
            }
        }
    }
    tracing::info!("controller input stopped (pads released)");
    Ok(())
}

fn axis_motion(id: u32, p: &mut Pad, axis: Axis, value: i16) -> Vec<Event> {
    let cal = crate::calibration();
    let mut out = Vec::new();
    match axis {
        Axis::LeftX => p.stick_xy.0 = value,
        Axis::LeftY => p.stick_xy.1 = value,
        Axis::RightX => p.right_xy.0 = value,
        Axis::RightY => p.right_xy.1 = value,
        Axis::TriggerLeft => p.trigger_raw.0 = value,
        Axis::TriggerRight => p.trigger_raw.1 = value,
    }
    match axis {
        Axis::LeftX | Axis::LeftY => p.stick = stick_direction_cal(p.stick_xy.0, p.stick_xy.1, p.stick, &cal),
        Axis::TriggerLeft | Axis::TriggerRight => {
            let left = axis == Axis::TriggerLeft;
            let was = if left { &mut p.triggers.0 } else { &mut p.triggers.1 };
            let now = value >= trigger_press(&cal);
            if now != *was {
                *was = now;
                let button = if left { Button::LeftTrigger } else { Button::RightTrigger };
                out.push(if now { Event::Press { pad: id, button, repeat: false, stick: false } } else { Event::Release { pad: id, button } });
            }
        }
        _ => {}
    }
    if crate::reporting_axes() && p.reported.is_none_or(|t| t.elapsed() >= Duration::from_millis(33)) {
        p.reported = Some(Instant::now());
        out.push(Event::Axes { pad: id, left: p.stick_xy, right: p.right_xy, triggers: p.trigger_raw });
    }
    out
}

fn map_button(b: SdlButton) -> Option<Button> {
    Some(match b {
        SdlButton::South => Button::South,
        SdlButton::East => Button::East,
        SdlButton::West => Button::West,
        SdlButton::North => Button::North,
        SdlButton::DPadUp => Button::Up,
        SdlButton::DPadDown => Button::Down,
        SdlButton::DPadLeft => Button::Left,
        SdlButton::DPadRight => Button::Right,
        SdlButton::Start => Button::Start,
        SdlButton::Back => Button::Select,
        SdlButton::Guide => Button::Guide,
        SdlButton::LeftShoulder => Button::LeftShoulder,
        SdlButton::RightShoulder => Button::RightShoulder,
        SdlButton::LeftStick => Button::LeftStick,
        SdlButton::RightStick => Button::RightStick,
        // PS touchpad click: same job as Select in the shell.
        SdlButton::Touchpad => Button::Select,
        _ => return None,
    })
}

fn kind_of(t: GamepadType) -> PadKind {
    match t {
        GamepadType::Xbox360 | GamepadType::XboxOne => PadKind::Xbox,
        GamepadType::PS3 | GamepadType::PS4 | GamepadType::PS5 => PadKind::PlayStation,
        GamepadType::NintendoSwitchPro
        | GamepadType::NintendoSwitchJoyconLeft
        | GamepadType::NintendoSwitchJoyconRight
        | GamepadType::NintendoSwitchJoyconPair => PadKind::Nintendo,
        _ => PadKind::Generic,
    }
}
