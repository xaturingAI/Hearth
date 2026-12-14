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
    /// `stick`: the direction came from the left stick, not the d-pad
    /// (both navigate; the controller test tells them apart).
    Press { pad: u32, button: Button, repeat: bool, stick: bool },
    Release { pad: u32, button: Button },
    /// The backend could not start (no libSDL3, init failed).
    Unavailable(String),
    /// The backend is up; the pads connected now follow as `Connected`
    /// (forget any pads known from before).
    Ready,
    /// The backend has not answered for a while: SDL is waiting on a USB
    /// device that does not reply (a pad a game left in a bad state, or a
    /// mouse SDL should not have asked). The text says what to do.
    Stuck(String),
    /// Raw stick and trigger positions (only while [`report_axes`] is on,
    /// for the controller test): left/right stick x,y and the triggers,
    /// SDL's -32768..=32767 (triggers 0..=32767), before calibration.
    Axes { pad: u32, left: (i16, i16), right: (i16, i16), triggers: (i16, i16) },
}

/// How Hearth reads sticks and triggers (its own menus; games read pads
/// themselves).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Calibration {
    /// How far (0..1 of full tilt) the left stick must go to count as a
    /// direction; it lets go below 60 % of that.
    pub stick: f32,
    /// How far (0..1) a trigger must go to count as pressed.
    pub trigger: f32,
    /// Where the left stick rests (subtracted first; fixes a drifting stick).
    pub left_center: (i16, i16),
}

impl Default for Calibration {
    fn default() -> Self {
        Calibration { stick: 0.61, trigger: 0.49, left_center: (0, 0) }
    }
}

static CALIBRATION: std::sync::Mutex<Calibration> = std::sync::Mutex::new(Calibration { stick: 0.61, trigger: 0.49, left_center: (0, 0) });
static REPORT_AXES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Uses this calibration from now on (the input thread reads it live).
pub fn set_calibration(c: Calibration) {
    if let Ok(mut g) = CALIBRATION.lock() {
        *g = c;
    }
}

pub fn calibration() -> Calibration {
    CALIBRATION.lock().map(|g| *g).unwrap_or_default()
}

/// Sends [`Event::Axes`] (about 30 a second while sticks move) or stops.
pub fn report_axes(on: bool) {
    REPORT_AXES.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn reporting_axes() -> bool {
    REPORT_AXES.load(std::sync::atomic::Ordering::Relaxed)
}

/// USB devices SDL must not ask about: anything with a boot keyboard or
/// mouse interface (HID protocol 1 or 2). SDL's libusb pass reads every
/// HID device's strings, and some mice never answer (a Corsair Scimitar
/// here), which blocks SDL's start for good. Pads never have boot
/// interfaces; Valve's Steam Controller does (keyboard/mouse emulation), so
/// Valve devices are kept. Input: `usbconfig dump_device_desc
/// dump_curr_config_desc` (FreeBSD). Output: (vendor, product).
pub fn non_controllers_from_usbconfig(text: &str) -> Vec<(u16, u16)> {
    let mut out = Vec::new();
    let mut dev: Option<(Option<u16>, Option<u16>, bool)> = None;
    let hex = |line: &str| line.split('=').nth(1).and_then(|v| u16::from_str_radix(v.split_whitespace().next()?.trim_start_matches("0x"), 16).ok());
    let mut class_hid = false;
    let finish = |d: Option<(Option<u16>, Option<u16>, bool)>, out: &mut Vec<(u16, u16)>| {
        if let Some((Some(v), Some(p), true)) = d
            && v != 0x28de
            && !out.contains(&(v, p))
        {
            out.push((v, p));
        }
    };
    for line in text.lines() {
        let t = line.trim();
        if line.starts_with("ugen") {
            finish(dev.take(), &mut out);
            dev = Some((None, None, false));
            class_hid = false;
        } else if let Some(d) = dev.as_mut() {
            if t.starts_with("idVendor") {
                d.0 = hex(t);
            } else if t.starts_with("idProduct") {
                d.1 = hex(t);
            } else if t.starts_with("bInterfaceClass") {
                class_hid = hex(t) == Some(3);
            } else if t.starts_with("bInterfaceProtocol") && class_hid && matches!(hex(t), Some(1 | 2)) {
                d.2 = true;
            }
        }
    }
    finish(dev, &mut out);
    out
}

/// The list for SDL's `SDL_HIDAPI_IGNORE_DEVICES` hint ("0xVVVV/0xPPPP,...").
pub fn ignore_hint(devices: &[(u16, u16)]) -> String {
    devices.iter().map(|(v, p)| format!("0x{v:04x}/0x{p:04x}")).collect::<Vec<_>>().join(",")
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
/// edge: a direction starts past 61 % of full tilt and stays until below
/// 37 %. Axis values are SDL's -32768..=32767 (y grows downwards).
pub fn stick_direction(x: i16, y: i16, current: Option<Button>) -> Option<Button> {
    stick_direction_cal(x, y, current, &Calibration::default())
}

/// [`stick_direction`] with a calibration: the rest position is taken off
/// first, then `stick` (and 60 % of it to let go) are the thresholds.
pub fn stick_direction_cal(x: i16, y: i16, current: Option<Button>, cal: &Calibration) -> Option<Button> {
    let on = (cal.stick.clamp(0.1, 0.95) * 32767.0) as i32;
    #[allow(non_snake_case)]
    let (ON, OFF) = (on, on * 3 / 5);
    let (x, y) = (x as i32 - cal.left_center.0 as i32, y as i32 - cal.left_center.1 as i32);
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

/// The trigger threshold of a calibration, in SDL units.
pub fn trigger_press(cal: &Calibration) -> i16 {
    (cal.trigger.clamp(0.05, 0.95) * 32767.0) as i16
}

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
    fn calibration_moves_thresholds_and_centre() {
        let touchy = Calibration { stick: 0.3, ..Calibration::default() };
        assert_eq!(stick_direction_cal(12_000, 0, None, &touchy), Some(Button::Right));
        assert_eq!(stick_direction_cal(12_000, 0, None, &Calibration::default()), None);
        // A stick resting at +9000 x with no centre set drifts right on a
        // touchy setting; with its centre stored it rests.
        let drift = Calibration { stick: 0.25, ..Calibration::default() };
        assert_eq!(stick_direction_cal(9_000, 0, None, &drift), Some(Button::Right));
        let fixed = Calibration { left_center: (9_000, 0), ..drift };
        assert_eq!(stick_direction_cal(9_000, 0, None, &fixed), None);
        assert_eq!(trigger_press(&Calibration { trigger: 0.25, ..Calibration::default() }), 8191);
        set_calibration(touchy);
        assert_eq!(calibration(), touchy);
        set_calibration(Calibration::default());
    }

    #[test]
    fn mice_and_keyboards_are_kept_from_sdl() {
        let dump = "ugen0.3: <Elite Keyboard HP, Inc> at usbus0\n  idVendor = 0x03f0 \n  idProduct = 0x034a \n    Interface 0\n      bInterfaceClass = 0x0003  <HID device>\n      bInterfaceProtocol = 0x0001 \n\
ugen0.5: <Corsair Mouse> at usbus0\n  idVendor = 0x1b1c \n  idProduct = 0x1b3e \n    Interface 0\n      bInterfaceClass = 0x0003  <HID device>\n      bInterfaceProtocol = 0x0002 \n    Interface 1\n      bInterfaceClass = 0x0003  <HID device>\n      bInterfaceProtocol = 0x0000 \n\
ugen0.4: <Xbox One Controller> at usbus0\n  idVendor = 0x045e \n  idProduct = 0x02ea \n    Interface 0\n      bInterfaceClass = 0x00ff  <Vendor specific>\n      bInterfaceProtocol = 0x00d0 \n\
ugen0.6: <DualSense> at usbus0\n  idVendor = 0x054c \n  idProduct = 0x0ce6 \n    Interface 3\n      bInterfaceClass = 0x0003  <HID device>\n      bInterfaceProtocol = 0x0000 \n\
ugen0.7: <Steam Controller> at usbus0\n  idVendor = 0x28de \n  idProduct = 0x1102 \n    Interface 0\n      bInterfaceClass = 0x0003  <HID device>\n      bInterfaceProtocol = 0x0001 \n";
        let got = non_controllers_from_usbconfig(dump);
        assert_eq!(got, vec![(0x03f0, 0x034a), (0x1b1c, 0x1b3e)]);
        assert_eq!(ignore_hint(&got), "0x03f0/0x034a,0x1b1c/0x1b3e");
        // A protocol line under a non-HID interface does not count.
        assert!(non_controllers_from_usbconfig("ugen0.1: <x>\n  idVendor = 0x1234 \n  idProduct = 0x0001 \n      bInterfaceClass = 0x00ff \n      bInterfaceProtocol = 0x0001 \n").is_empty());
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
