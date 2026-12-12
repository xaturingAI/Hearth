//! SDL3 backend. SDL is used only for its gamepad subsystem (no video):
//! its mapping database, hotplug and HIDAPI drivers. Everything SDL runs on
//! one thread, as SDL requires.

use crate::{Button, Event, PadKind, Repeater, TRIGGER_PRESS, is_direction, stick_direction};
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
    triggers: (bool, bool),
    repeat: Repeater,
}

pub fn spawn(mut send: impl FnMut(Event) -> bool + Send + 'static, stop: Arc<AtomicBool>) {
    let spawned = std::thread::Builder::new().name("hearth-input".into()).spawn(move || {
        if let Err(e) = run(&mut send, &stop) {
            tracing::warn!("controller input: {e}");
            send(Event::Unavailable(e));
        }
    });
    if let Err(e) = spawned {
        tracing::warn!("controller input thread: {e}");
    }
}

fn run(send: &mut impl FnMut(Event) -> bool, stop: &AtomicBool) -> Result<(), String> {
    // Hint names from SDL_hints.h (SDL 3.4). SDL must not install its own
    // SIGINT/SIGTERM handlers in Hearth's process, and must deliver pad
    // events although no SDL window has focus (Hearth's window is iced's).
    sdl3::hint::set("SDL_NO_SIGNAL_HANDLERS", "1");
    sdl3::hint::set("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1");
    let ctx = sdl3::init().map_err(|e| e.to_string())?;
    let gamepads = ctx.gamepad().map_err(|e| e.to_string())?;
    let mut pump = ctx.event_pump().map_err(|e| e.to_string())?;
    tracing::info!("controller input: SDL {}", sdl3::version::version());
    let mut pads: HashMap<u32, Pad> = HashMap::new();
    while !stop.load(Ordering::Relaxed) {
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
                                triggers: (false, false),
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
                        (Some(b), _) => vec![Event::Press { pad: id, button: b, repeat: false }],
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
            if let Some((button, repeat)) = p.repeat.update(held, now)
                && !send(Event::Press { pad: id, button, repeat })
            {
                return Ok(());
            }
        }
    }
    tracing::info!("controller input stopped (pads released)");
    Ok(())
}

fn axis_motion(id: u32, p: &mut Pad, axis: Axis, value: i16) -> Vec<Event> {
    match axis {
        Axis::LeftX | Axis::LeftY => {
            if axis == Axis::LeftX {
                p.stick_xy.0 = value;
            } else {
                p.stick_xy.1 = value;
            }
            p.stick = stick_direction(p.stick_xy.0, p.stick_xy.1, p.stick);
            vec![]
        }
        Axis::TriggerLeft | Axis::TriggerRight => {
            let left = axis == Axis::TriggerLeft;
            let was = if left { &mut p.triggers.0 } else { &mut p.triggers.1 };
            let now = value >= TRIGGER_PRESS;
            if now == *was {
                return vec![];
            }
            *was = now;
            let button = if left { Button::LeftTrigger } else { Button::RightTrigger };
            if now {
                vec![Event::Press { pad: id, button, repeat: false }]
            } else {
                vec![Event::Release { pad: id, button }]
            }
        }
        _ => vec![],
    }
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
