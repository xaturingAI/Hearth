//! Controller input for console mode.
//!
//! A backend thread (SDL3 today) turns gamepads into [`Event`]s: which pad
//! connected, and button presses in our own names. Directions (d-pad and
//! left stick) repeat while held, with a first delay and a faster repeat
//! after a while, so holding Right scrolls the tile row like a console.
//! The UI maps these events to its actions; nothing here knows about iced.

use std::time::{Duration, Instant};

#[cfg(feature = "sdl")]
mod sdl;

/// Buttons by position (Xbox names in brackets, PlayStation in comments).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Button {
    /// Bottom face button (A / Cross).
    South,
    /// Right face button (B / Circle).
    East,
    /// Left face button (X / Square).
    West,
    /// Top face button (Y / Triangle).
    North,
    Up,
    Down,
    Left,
    Right,
    /// Start / Options / Menu.
    Start,
    /// Back / Select / View / Create / Share.
    Select,
    /// The logo button (Xbox / PS); some desktops grab it.
    Guide,
    LeftShoulder,
    RightShoulder,
    LeftTrigger,
    RightTrigger,
    LeftStick,
    RightStick,
}

/// Which family of glyphs to draw for the pad's buttons (our own drawings).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PadKind {
    Xbox,
    PlayStation,
    Nintendo,
    #[default]
    Generic,
}

/// What the backend reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Connected { pad: u32, name: String, kind: PadKind },
    Disconnected { pad: u32 },
    /// A button went down, or a held direction repeated (`repeat`).
    Press { pad: u32, button: Button, repeat: bool },
    Release { pad: u32, button: Button },
    /// The backend could not start (no libSDL3, init failed).
    Unavailable(String),
}

/// Running input thread. Dropping it stops the thread within ~16 ms and
/// closes SDL, which releases the controllers: on FreeBSD SDL opens USB
/// pads through libusb, and only one process can hold a pad at a time, so
/// Hearth must let go before a game starts (Wine's winebus opens it too).
pub struct InputHandle {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for InputHandle {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Starts the input thread; `send` is called for every event, from that
/// thread, until it returns false or the handle is dropped. Returns `None`
/// when no backend is built in.
pub fn spawn(send: impl FnMut(Event) -> bool + Send + 'static) -> Option<InputHandle> {
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    #[cfg(feature = "sdl")]
    {
        sdl::spawn(send, stop.clone());
        Some(InputHandle { stop })
    }
    #[cfg(not(feature = "sdl"))]
    {
        let _ = (send, stop);
        None
    }
}

/// Held direction → repeats. First repeat after `delay`, then every
/// `interval`, and every `fast` once it has been held for `accelerate`.
#[derive(Debug, Clone)]
pub struct Repeater {
    pub delay: Duration,
    pub interval: Duration,
    pub fast: Duration,
    pub accelerate: Duration,
    held: Option<(Button, Instant, Instant)>,
}

impl Default for Repeater {
    fn default() -> Self {
        Repeater {
            delay: Duration::from_millis(380),
            interval: Duration::from_millis(120),
            fast: Duration::from_millis(60),
            accelerate: Duration::from_millis(1500),
            held: None,
        }
    }
}

impl Repeater {
    /// Feeds the direction held now (None = released). Returns the press
    /// to emit, if any: `(button, repeat)`.
    pub fn update(&mut self, held: Option<Button>, now: Instant) -> Option<(Button, bool)> {
        match (held, self.held) {
            (None, _) => {
                self.held = None;
                None
            }
            (Some(b), Some((h, since, last))) if b == h => {
                let gap = if now.duration_since(since) >= self.accelerate { self.fast } else { self.interval };
                let due = if last == since { since + self.delay } else { last + gap };
                if now >= due {
                    self.held = Some((h, since, now));
                    Some((b, true))
                } else {
                    None
                }
            }
            (Some(b), _) => {
                self.held = Some((b, now, now));
                Some((b, false))
            }
        }
    }

    /// The direction currently held.
    pub fn held(&self) -> Option<Button> {
        self.held.map(|(b, _, _)| b)
    }
}

/// Left stick → direction, with hysteresis so it does not flicker at the
/// edge: a direction starts past `ON` and stays until below `OFF`.
/// Axis values are SDL's -32768..=32767 (y grows downwards).
pub fn stick_direction(x: i16, y: i16, current: Option<Button>) -> Option<Button> {
    const ON: i32 = 20_000;
    const OFF: i32 = 12_000;
    let (x, y) = (x as i32, y as i32);
    let dir = |x: i32, y: i32, t: i32| {
        if x.abs() >= y.abs() {
            if x >= t {
                Some(Button::Right)
            } else if x <= -t {
                Some(Button::Left)
            } else {
                None
            }
        } else if y >= t {
            Some(Button::Down)
        } else if y <= -t {
            Some(Button::Up)
        } else {
            None
        }
    };
    match current {
        Some(c) if dir(x, y, OFF) == Some(c) => Some(c),
        _ => dir(x, y, ON),
    }
}

/// Triggers report an axis; past this they count as a button press.
pub const TRIGGER_PRESS: i16 = 16_000;

pub fn is_direction(b: Button) -> bool {
    matches!(b, Button::Up | Button::Down | Button::Left | Button::Right)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeats_after_delay_then_faster() {
        let mut r = Repeater::default();
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        assert_eq!(r.update(Some(Button::Right), t0), Some((Button::Right, false)));
        assert_eq!(r.update(Some(Button::Right), ms(200)), None);
        assert_eq!(r.update(Some(Button::Right), ms(380)), Some((Button::Right, true)));
        assert_eq!(r.update(Some(Button::Right), ms(450)), None);
        assert_eq!(r.update(Some(Button::Right), ms(500)), Some((Button::Right, true)));
        // After 1.5 s the repeat is every 60 ms.
        let mut last = 500;
        let mut t = 500;
        while t < 1500 {
            t += 10;
            if r.update(Some(Button::Right), ms(t)).is_some() {
                last = t;
            }
        }
        assert_eq!(r.update(Some(Button::Right), ms(last + 60)), Some((Button::Right, true)));
        // Release, then a new direction is an immediate press.
        assert_eq!(r.update(None, ms(2000)), None);
        assert_eq!(r.update(Some(Button::Down), ms(2001)), Some((Button::Down, false)));
        // Changing direction while held starts over.
        assert_eq!(r.update(Some(Button::Up), ms(2002)), Some((Button::Up, false)));
    }

    #[test]
    fn stick_has_dead_zone_and_hysteresis() {
        assert_eq!(stick_direction(5000, -3000, None), None);
        assert_eq!(stick_direction(25_000, 1000, None), Some(Button::Right));
        // Easing off a little keeps the direction...
        assert_eq!(stick_direction(15_000, 0, Some(Button::Right)), Some(Button::Right));
        // ...but not if it was not held already.
        assert_eq!(stick_direction(15_000, 0, None), None);
        assert_eq!(stick_direction(0, -30_000, Some(Button::Right)), Some(Button::Up));
        assert_eq!(stick_direction(0, 30_000, None), Some(Button::Down));
        assert_eq!(stick_direction(-21_000, 0, None), Some(Button::Left));
    }
}
