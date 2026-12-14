//! Console mode: the fullscreen, controller-first shell (`hearth --console`).
//!
//! Phase 5a ground work (docs/phase-5-plan.md): the `home_tiles` layout,
//! inspired by console home screens and drawn with original assets only.
//! A row of game tiles (recent first), the focused tile larger, the focused
//! game's hero art as a full-screen backdrop that crossfades on focus
//! change, game info with an action row, and a quick menu.
//!
//! Input is semantic (`Action`); the keyboard maps to actions today, a
//! controller backend (SDL3, phase 5b) will send the same actions. Focus is
//! kept here (not iced widget focus) and moved by pure functions.

use super::{App, Message};
use hearth_core::library::GameRow;
use hearth_core::models::{Category, ProviderId};
use hearth_input::{Button, Event as PadEvent, PadKind};
use iced::keyboard::{self, Key, key::Named};
use iced::widget::{button, column, container, image, row, space, stack, text};
use iced::{Alignment, Background, Border, Color, ContentFit, Element, Length, Shadow, Task, Vector};
use std::path::PathBuf;

#[path = "console_hub.rs"]
pub mod hub;
#[path = "console_osk.rs"]
pub mod osk;
#[path = "console_runes.rs"]
pub mod runes;
use std::time::{Duration, Instant};

/// Tiles shown in the row (the rest come with the library page, phase 5d).
const ROW_TILES: usize = 24;
/// Tiles visible at once; the row slides so focus stays in view.
const VISIBLE: usize = 9;
/// Tiles jumped by the shoulder buttons.
const PAGE: usize = 5;
/// Backdrop crossfade length.
const FADE: Duration = Duration::from_millis(350);

/// Theme colour → iced colour.
pub fn col(c: hearth_theme::Rgba) -> Color {
    Color { r: c.r, g: c.g, b: c.b, a: c.a }
}

/// What the shell understands. Keyboard keys and controller buttons both
/// turn into these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Up,
    Down,
    Left,
    Right,
    Confirm,
    Back,
    /// Quick menu (Guide button / Start).
    Menu,
    /// Shoulder buttons: jump a page of tiles (library: change filter).
    PageLeft,
    PageRight,
    /// The game library grid (Y / Triangle, `L`, F2).
    Library,
    /// Manage the focused game: mods, Wine tools, runner (X / Square, `M`).
    Manage,
    /// The Settings screen (View / Select / Create, `F10`).
    Settings,
}

/// Controller button → action (positions, so a PlayStation pad's Cross and
/// an Xbox pad's A both confirm). Directions arrive already repeated.
pub fn action_for_button(b: Button) -> Option<Action> {
    Some(match b {
        Button::Up => Action::Up,
        Button::Down => Action::Down,
        Button::Left => Action::Left,
        Button::Right => Action::Right,
        Button::South => Action::Confirm,
        Button::East => Action::Back,
        Button::Start | Button::Guide => Action::Menu,
        Button::Select => Action::Settings,
        Button::LeftShoulder | Button::LeftTrigger => Action::PageLeft,
        Button::RightShoulder | Button::RightTrigger => Action::PageRight,
        Button::North => Action::Library,
        Button::West => Action::Manage,
        _ => return None,
    })
}

/// The hint line, in the words of the input in use.
pub fn hints(pad: Option<PadKind>) -> &'static str {
    match pad {
        None => "←→ choose   ↓ actions   Enter play   L library   Tab menu   Esc back",
        Some(PadKind::PlayStation) => "◀▶ choose   ▼ actions   ✕ play   ○ back   △ library   OPTIONS menu   L1/R1 page",
        Some(PadKind::Nintendo) => "◀▶ choose   ▼ actions   B play   A back   X library   + menu   L/R page",
        Some(PadKind::Xbox | PadKind::Generic) => "◀▶ choose   ▼ actions   A play   B back   Y library   ☰ menu   LB/RB page",
    }
}

/// Keyboard → action. Arrows/WASD move, Enter/Space confirm,
/// Escape/Backspace go back, Tab/F1/Home open the quick menu.
pub fn action_for_key(key: &Key) -> Option<Action> {
    match key.as_ref() {
        Key::Named(Named::ArrowUp) => Some(Action::Up),
        Key::Named(Named::ArrowDown) => Some(Action::Down),
        Key::Named(Named::ArrowLeft) => Some(Action::Left),
        Key::Named(Named::ArrowRight) => Some(Action::Right),
        Key::Named(Named::Enter | Named::Space) => Some(Action::Confirm),
        Key::Named(Named::Escape | Named::Backspace) => Some(Action::Back),
        Key::Named(Named::Tab | Named::F1 | Named::Home) => Some(Action::Menu),
        Key::Named(Named::F2) => Some(Action::Library),
        Key::Named(Named::F10) => Some(Action::Settings),
        Key::Named(Named::PageUp) => Some(Action::PageLeft),
        Key::Named(Named::PageDown) => Some(Action::PageRight),
        Key::Character(c) => match c.to_ascii_lowercase().as_str() {
            "w" => Some(Action::Up),
            "s" => Some(Action::Down),
            "a" => Some(Action::Left),
            "d" => Some(Action::Right),
            "l" | "y" => Some(Action::Library),
            "m" => Some(Action::Manage),
            _ => None,
        },
        _ => None,
    }
}

/// Where focus is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// The tile row (which tile: `Console::selected`).
    Tiles,
    /// The action row under the game info, button index.
    Actions(usize),
    /// The quick menu, item index.
    Menu(usize),
    /// The library grid, index into `library_order`.
    Library(usize),
    /// The Manage screen (`Console::hub`).
    Hub,
    /// The Downloads screen, item index.
    Downloads(usize),
    /// The Settings screen (`Console::runes`).
    Settings,
}

/// Which games the library grid shows (shoulder buttons switch).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibFilter {
    #[default]
    All,
    Installed,
}

/// Library grid columns and visible rows.
const LIB_COLS: usize = 7;
const LIB_ROWS: usize = 3;

/// Console mode state (lives in `App` while console mode is on).
pub struct Console {
    /// Focused game (by id, so a library reload keeps focus).
    pub selected: Option<i64>,
    pub focus: Focus,
    backdrop: Option<PathBuf>,
    previous: Option<PathBuf>,
    /// Crossfade progress 0..=1 (1 = done, no frames needed).
    fade: f32,
    last_frame: Option<Instant>,
    clock: String,
    reduce_motion: bool,
    /// Connected controllers: id → (name, glyph family). Hints follow the
    /// pad used last; the keyboard switches them back.
    pub(crate) pads: Vec<(u32, String, PadKind)>,
    pub(crate) last_input: Option<PadKind>,
    lib_filter: LibFilter,
    /// Where Back from the quick menu returns to.
    menu_return: Focus,
    /// The Manage screen's state while it is open.
    pub hub: Option<hub::Hub>,
    /// On-screen keyboard while text is being entered.
    pub osk: Option<osk::Osk>,
    /// The Settings screen's state (kept while console mode is on, so it
    /// opens where you left it).
    pub runes: Option<runes::Runes>,
    /// Why controllers do not work right now (SDL stuck or missing).
    pub pad_note: Option<String>,
    /// A short notice at the bottom ("Controller connected: …") and when
    /// it goes away.
    pub toast: Option<(String, Instant)>,
    /// Raw sticks and triggers per pad (Settings → Controllers → test).
    pub axes: Vec<PadAxes>,
    /// The last button pressed, by name (controller test).
    pub last_button: Option<String>,
    /// The pad that pressed last (the controller test calibrates it).
    pub last_pad: Option<u32>,
    /// `HEARTH_FPS=1`: frames this second, when the second began, the
    /// slowest frame gap in it.
    fps: Option<(u32, Instant, Duration, Option<Instant>)>,
}

/// One pad's raw sticks and triggers: (pad, left x/y, right x/y, LT/RT).
pub type PadAxes = (u32, (i16, i16), (i16, i16), (i16, i16));

/// A left-stick direction (the stick also moves Hearth's focus).
pub fn stick_name(b: Button) -> String {
    match b {
        Button::Up => "Left stick up",
        Button::Down => "Left stick down",
        Button::Left => "Left stick left",
        Button::Right => "Left stick right",
        _ => "Left stick",
    }
    .to_owned()
}

/// A button's name as printed on the pad in use (controller test).
pub fn button_name(b: Button, kind: Option<PadKind>) -> String {
    let face = |xbox: &'static str, ps: &'static str, nin: &'static str| match kind {
        Some(PadKind::PlayStation) => ps,
        Some(PadKind::Nintendo) => nin,
        _ => xbox,
    };
    match b {
        Button::South => face("A", "Cross", "B"),
        Button::East => face("B", "Circle", "A"),
        Button::West => face("X", "Square", "Y"),
        Button::North => face("Y", "Triangle", "X"),
        Button::LeftShoulder => face("LB", "L1", "L"),
        Button::RightShoulder => face("RB", "R1", "R"),
        Button::LeftTrigger => face("LT", "L2", "ZL"),
        Button::RightTrigger => face("RT", "R2", "ZR"),
        Button::Start => face("Menu", "Options", "+"),
        Button::Select => face("View", "Create", "-"),
        Button::Guide => "Guide",
        Button::LeftStick => "Left stick press",
        Button::RightStick => "Right stick press",
        Button::Up => "D-pad up",
        Button::Down => "D-pad down",
        Button::Left => "D-pad left",
        Button::Right => "D-pad right",
    }
    .to_string()
}

/// How long a notice stays.
const TOAST: Duration = Duration::from_secs(4);

/// Hearth's controller calibration from the config, handed to the input
/// thread (it reads it live).
pub fn apply_calibration(cfg: &hearth_core::Config) {
    let c = &cfg.controllers;
    hearth_input::set_calibration(hearth_input::Calibration {
        stick: c.stick_percent.clamp(10, 95) as f32 / 100.0,
        trigger: c.trigger_percent.clamp(5, 95) as f32 / 100.0,
        // A hand-edited centre past the limit would make a direction unreachable.
        left_center: (c.left_center[0].clamp(-runes::CENTRE_LIMIT, runes::CENTRE_LIMIT), c.left_center[1].clamp(-runes::CENTRE_LIMIT, runes::CENTRE_LIMIT)),
    });
}

#[derive(Debug, Clone)]
pub enum Msg {
    Key(keyboard::Event),
    Action(Action),
    /// Mouse/touch: focus this tile (a second click starts it).
    Select(i64),
    /// Mouse/touch in the library grid: focus (a second click starts it).
    LibrarySelect(usize),
    Frame(Instant),
    Clock,
    /// Controller event from `hearth-input`.
    Pad(hearth_input::Event),
    /// Manage screen.
    Hub(hub::HubMsg),
    /// Open the Manage screen for a game.
    OpenHub(i64),
    /// Leave console mode for the Desktop window.
    ToDesktop,
    /// The Downloads screen (from the quick menu).
    OpenDownloads,
    /// The Settings screen (quick menu, View/Select, F10).
    OpenSettings,
    /// Mouse on the Settings screen.
    Runes(runes::Msg),
    /// Time to hide the notice.
    ToastTick,
    /// Login session: ask to confirm a power action, or show the desktops.
    SessionAsk(SessionAsk),
    SessionCancel,
    /// Login session: do it now (confirmed).
    PowerNow(crate::session::Power),
    /// Login session: keep the screens choice on trial (saves it).
    KeepScreens,
    /// Login session: go back to the screens before the trial (the
    /// trial's number: a timer for an older trial does nothing).
    RevertScreens(u64),
    /// Login session: try the screens this way (applied now, saved only
    /// when kept).
    SetScreens(crate::session::Screens),
    /// Login session: this screen is the main one ("" = automatic).
    SetMainScreen(String),
    /// The screens connected now (for the main screen choice).
    ScreenNames(Vec<String>),
    /// Whether the compositor took the screens choice (Err = why not).
    ScreensDone(Result<(), String>),
    /// The system's answer to a power request (Err = why it said no).
    PowerDone(crate::session::Power, Result<(), String>),
    /// Login session: switch to this desktop (session id), remembered.
    SwitchDesktop(String),
    /// Open the on-screen keyboard for something, with its current text.
    OpenOsk(osk::For, String),
    /// Mouse on an on-screen key: (row, column).
    OskKey(usize, usize),
}

impl Console {
    pub fn new(app: &App) -> Self {
        let order = tile_order(&app.games);
        let mut c = Console {
            selected: order.first().map(|g| g.id),
            focus: Focus::Tiles,
            backdrop: None,
            previous: None,
            fade: 1.0,
            last_frame: None,
            clock: clock_text(),
            reduce_motion: app.ctx.config.console.reduce_motion,
            pads: Vec::new(),
            last_input: None,
            lib_filter: LibFilter::All,
            menu_return: Focus::Tiles,
            hub: None,
            runes: None,
            osk: None,
            pad_note: None,
            toast: None,
            axes: Vec::new(),
            last_button: None,
            last_pad: None,
            fps: std::env::var_os("HEARTH_FPS").map(|_| (0, Instant::now(), Duration::ZERO, None)),
        };
        apply_calibration(&app.ctx.config);
        c.backdrop = c.selected.and_then(|id| app.game(id)).and_then(|g| backdrop_for(app, g));
        c
    }
}

/// The tile row: recently played first, then favorites, then installed,
/// then the rest by title. Games and local entries only (no tools); a game
/// owned on two stores shows once (console mode has no store filter).
pub fn tile_order(games: &[GameRow]) -> Vec<&GameRow> {
    let mut v: Vec<&GameRow> =
        hearth_core::library::one_per_title(games.iter().filter(|g| g.category == Category::Game || g.provider == ProviderId::Local).collect());
    // The database returns title order; the sort is stable.
    v.sort_by_key(|g| (std::cmp::Reverse(g.last_played.unwrap_or(0)), !g.favorite, !g.installed_here()));
    v.truncate(ROW_TILES);
    v
}

/// The library grid: every game and local entry (no tools) by title,
/// or only those installed here.
pub fn library_order(games: &[GameRow], filter: LibFilter) -> Vec<&GameRow> {
    hearth_core::library::one_per_title(
        games
            .iter()
            .filter(|g| g.category == Category::Game || g.provider == ProviderId::Local)
            .filter(|g| filter == LibFilter::All || g.installed_here())
            .collect(),
    )
}

/// Moves focus in a grid of `cols` columns; stops at the edges.
pub fn grid_step(index: usize, len: usize, cols: usize, action: Action) -> usize {
    if len == 0 {
        return 0;
    }
    let last_row = (len - 1) / cols;
    match action {
        Action::Left if !index.is_multiple_of(cols) => index - 1,
        Action::Right if index + 1 < len && !(index + 1).is_multiple_of(cols) => index + 1,
        Action::Up if index >= cols => index - cols,
        Action::Down if index / cols < last_row => (index + cols).min(len - 1),
        _ => index,
    }
}

/// Moves the selected tile index; clamps at both ends (no wrap, like a
/// console home row).
pub fn step(index: usize, len: usize, action: Action) -> usize {
    match action {
        Action::Left => index.saturating_sub(1),
        Action::Right if index + 1 < len => index + 1,
        Action::PageLeft => index.saturating_sub(PAGE),
        Action::PageRight => (index + PAGE).min(len.saturating_sub(1)),
        _ => index,
    }
}

/// First visible tile so the focused one stays in view, two tiles from the
/// left edge where possible.
pub fn window_start(index: usize, len: usize) -> usize {
    index.saturating_sub(2).min(len.saturating_sub(VISIBLE))
}

/// One button of the action row or quick menu.
struct Entry {
    label: String,
    on_confirm: Option<Message>,
}

fn game_actions(app: &App, g: &GameRow) -> Vec<Entry> {
    use super::downloads::Msg as D;
    use super::play::Msg as P;
    let mut v = Vec::new();
    if let Some(r) = app.running.get(&g.id) {
        v.push(Entry { label: r.status.clone(), on_confirm: None });
        if r.pgid.is_some() {
            v.push(Entry { label: "Stop".into(), on_confirm: Some(Message::Play(P::Stop(g.id))) });
        }
    } else if let Some(d) = app.downloads.get(&g.id) {
        v.push(Entry { label: format!("Installing {:.0}%", d.fraction() * 100.0), on_confirm: None });
        v.push(Entry { label: "Pause".into(), on_confirm: Some(Message::Downloads(D::Pause(g.id))) });
    } else if g.provider == ProviderId::Steam && g.install.is_none() {
        v.push(Entry { label: "Install".into(), on_confirm: Some(Message::Downloads(D::Start(g.id))) });
    } else if g.provider == ProviderId::Epic && g.install.is_none() {
        v.push(Entry { label: "Not installed".into(), on_confirm: None });
    } else if g.installed_here() {
        v.push(Entry { label: "Play".into(), on_confirm: Some(Message::Play(P::Play(g.id))) });
    } else {
        v.push(Entry { label: "Drive offline".into(), on_confirm: None });
    }
    v.push(Entry { label: "Manage".into(), on_confirm: Some(Message::Console(Msg::OpenHub(g.id))) });
    let fav = if g.favorite { "Unfavorite" } else { "Favorite" };
    v.push(Entry { label: fav.into(), on_confirm: Some(Message::Lib(super::library::Msg::Favorite(g.id, !g.favorite))) });
    v
}

/// Seconds a screens choice stays on trial before Hearth goes back to the
/// screens before it (a choice that shows nothing must undo itself).
pub const SCREENS_TRIAL_SECS: u64 = 15;

/// A screens choice on trial: what to go back to.
#[derive(Debug, Clone)]
pub struct ScreensTrial {
    pub id: u64,
    pub screens: String,
    pub main_screen: String,
}

/// What the login-session part of the menu is asking about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionAsk {
    Power(crate::session::Power),
    ChooseDesktop,
    /// How the console uses more than one screen, and which is main.
    Screens,
}

fn session_entries(app: &App) -> Option<Vec<Entry>> {
    use crate::session::Power;
    let ask = app.session_ask?;
    let mut v = Vec::new();
    if let Some(note) = &app.session_note {
        v.push(Entry { label: note.clone(), on_confirm: None });
    }
    match ask {
        SessionAsk::Power(p) => {
            let what = if p == Power::Off { "Power off" } else { "Restart" };
            let running = app.running.len();
            v.push(Entry { label: if running > 0 { format!("{what} now ({running} game running)") } else { format!("{what} now") }, on_confirm: Some(Message::Console(Msg::PowerNow(p))) });
        }
        SessionAsk::Screens => {
            use crate::session::Screens;
            if app.screens_trial.is_some() {
                v.push(Entry { label: "Keep these screens".into(), on_confirm: Some(Message::Console(Msg::KeepScreens)) });
                let id = app.screens_trial.as_ref().map_or(0, |t| t.id);
                v.push(Entry { label: "Go back to the screens before".into(), on_confirm: Some(Message::Console(Msg::RevertScreens(id))) });
            }
            let now = Screens::parse(&app.ctx.config.console.screens);
            let mark = |on: bool| if on { "● " } else { "○ " };
            for s in [Screens::Mirror, Screens::Extend, Screens::Single] {
                v.push(Entry { label: format!("{}{}", mark(s == now), s.label()), on_confirm: Some(Message::Console(Msg::SetScreens(s))) });
            }
            let main = &app.ctx.config.console.main_screen;
            v.push(Entry { label: format!("{}Main screen: automatic (an external one first)", mark(main.is_empty())), on_confirm: Some(Message::Console(Msg::SetMainScreen(String::new()))) });
            for n in &app.session_screens {
                v.push(Entry { label: format!("{}Main screen: {n}", mark(main == n)), on_confirm: Some(Message::Console(Msg::SetMainScreen(n.clone()))) });
            }
        }
        SessionAsk::ChooseDesktop => {
            let ds = crate::session::desktops();
            if ds.is_empty() {
                v.push(Entry { label: "No desktop installed".into(), on_confirm: None });
            }
            for d in ds {
                if d.switchable() {
                    v.push(Entry { label: format!("Use {}", d.name), on_confirm: Some(Message::Console(Msg::SwitchDesktop(d.id))) });
                } else {
                    // No X server in Hearth's session: X11 desktops start
                    // from the login screen only.
                    v.push(Entry { label: format!("{} (X11: from the login screen)", d.name), on_confirm: None });
                }
            }
        }
    }
    v.push(Entry { label: "Back".into(), on_confirm: Some(Message::Console(Msg::SessionCancel)) });
    Some(v)
}

fn menu_entries(app: &App) -> Vec<Entry> {
    if let Some(v) = session_entries(app) {
        return v;
    }
    let mut v = Vec::new();
    if app.quit_ask {
        let n = app.transfers.active().count();
        v.push(Entry { label: format!("Keep Hearth open ({n} downloads running)"), on_confirm: Some(Message::ExitCancel) });
        v.push(Entry { label: "Quit anyway (downloads stop)".into(), on_confirm: Some(Message::ExitAnyway) });
        return v;
    }
    for (id, r) in &app.running {
        if r.pgid.is_some() {
            let title = app.game(*id).map(|g| g.title.as_str()).unwrap_or("game");
            v.push(Entry { label: format!("Stop {title}"), on_confirm: Some(Message::Play(super::play::Msg::Stop(*id))) });
        }
    }
    v.push(Entry { label: "Game library".into(), on_confirm: Some(Message::Console(Msg::Action(Action::Library))) });
    let busy = app.transfers.active().count();
    v.push(Entry { label: if busy > 0 { format!("Downloads ({busy} now)") } else { "Downloads".into() }, on_confirm: Some(Message::Console(Msg::OpenDownloads)) });
    v.push(Entry { label: "Settings".into(), on_confirm: Some(Message::Console(Msg::OpenSettings)) });
    v.push(Entry { label: "Bigger text".into(), on_confirm: Some(Message::Zoom(1)) });
    v.push(Entry { label: "Smaller text".into(), on_confirm: Some(Message::Zoom(-1)) });
    if crate::session::in_session() {
        // Hearth is the login session: its way out is the system's.
        let chosen = &app.ctx.config.console.desktop_session;
        let desk = crate::session::desktops().into_iter().find(|d| &d.id == chosen && d.switchable());
        match desk {
            Some(d) => {
                v.push(Entry { label: format!("Switch to {}", d.name), on_confirm: Some(Message::Console(Msg::SwitchDesktop(d.id))) });
                v.push(Entry { label: "Change desktop".into(), on_confirm: Some(Message::Console(Msg::SessionAsk(SessionAsk::ChooseDesktop))) });
            }
            None => v.push(Entry { label: "Switch to desktop".into(), on_confirm: Some(Message::Console(Msg::SessionAsk(SessionAsk::ChooseDesktop))) }),
        }
        let screens = crate::session::Screens::parse(&app.ctx.config.console.screens);
        v.push(Entry { label: format!("Screens: {}", screens.label()), on_confirm: Some(Message::Console(Msg::SessionAsk(SessionAsk::Screens))) });
        v.push(Entry { label: "Restart".into(), on_confirm: Some(Message::Console(Msg::SessionAsk(SessionAsk::Power(crate::session::Power::Restart)))) });
        v.push(Entry { label: "Power off".into(), on_confirm: Some(Message::Console(Msg::SessionAsk(SessionAsk::Power(crate::session::Power::Off)))) });
        v.push(Entry { label: "Log out".into(), on_confirm: Some(Message::Exit) });
    } else {
        v.push(Entry { label: "Desktop mode".into(), on_confirm: Some(Message::Console(Msg::ToDesktop)) });
        v.push(Entry { label: "Exit Hearth".into(), on_confirm: Some(Message::Exit) });
    }
    v
}

/// Art of a game for the shell: colour when installed, else the grey copy
/// (made in the background; until then the colour art, dimmed).
pub fn art(app: &App, g: &GameRow, path: &PathBuf) -> (PathBuf, f32) {
    if g.installed_here() {
        return (path.clone(), 1.0);
    }
    match app.grey.get(path) {
        Some(grey) => (grey.clone(), 0.9),
        None => (path.clone(), 0.45),
    }
}

/// Backdrop picture: the hero art, else the capsule (stretched, dimmed).
/// The backdrop for a focused game, by the theme's background mode:
/// the game's hero art (else the theme picture), always the theme picture,
/// or none (plain background colour).
fn backdrop_for(app: &App, g: &GameRow) -> Option<PathBuf> {
    use hearth_theme::Background;
    let theme_image = || app.theme.background_image();
    match app.theme.theme.console.background {
        Background::Color => None,
        Background::Image => theme_image(),
        Background::PerGame => g.art.hero.as_ref().or(g.art.capsule.as_ref()).map(|p| art(app, g, p).0).or_else(theme_image),
    }
}

/// Every console message, then Hearth's sound in step with what changed
/// (music pauses for games, a new theme's sounds, the Audio page's reads).
pub fn update(app: &mut App, m: Msg) -> Task<Message> {
    let t = update_inner(app, m);
    let mut tasks = vec![t, super::audio::sync(app)];
    // The Audio page shows the sound server live (read every few seconds).
    let on_audio = app.console.as_ref().is_some_and(|c| c.focus == Focus::Settings && c.runes.as_ref().is_some_and(|r| r.view == runes::View::Book && r.focus == runes::AUDIO_PAGE));
    if on_audio {
        tasks.push(super::audio::refresh_if_stale(app));
    }
    Task::batch(tasks)
}

/// A note on the Settings page (why a sound change did not happen).
pub fn runes_note(app: &mut App, why: String) {
    runes::note(app, why);
}

/// The interface sound for a controller / keyboard action.
fn sound_for(a: Action) -> hearth_audio::Sfx {
    use hearth_audio::Sfx;
    match a {
        Action::Up | Action::Down | Action::Left | Action::Right => Sfx::Move,
        Action::Confirm | Action::Library | Action::Manage => Sfx::Select,
        Action::Back => Sfx::Back,
        Action::PageLeft | Action::PageRight => Sfx::Page,
        Action::Menu | Action::Settings => Sfx::Open,
    }
}

fn update_inner(app: &mut App, m: Msg) -> Task<Message> {
    // The on-screen keyboard takes typed text; arrows still move on it.
    if let Msg::Key(keyboard::Event::KeyPressed { key, text, .. }) = &m
        && let Some(o) = app.console.as_mut().and_then(|c| c.osk.as_mut())
    {
        match key.as_ref() {
            Key::Named(Named::Enter) => {
                let done = osk::Outcome::Done(o.text.trim().to_owned());
                return osk_outcome(app, done);
            }
            Key::Named(Named::Escape) => return osk_outcome(app, osk::Outcome::Cancel),
            Key::Named(Named::Backspace) => {
                o.back();
                return Task::none();
            }
            Key::Named(Named::ArrowUp | Named::ArrowDown | Named::ArrowLeft | Named::ArrowRight) => {}
            _ => {
                if let Some(t) = text.as_ref().filter(|t| t.chars().all(|c| !c.is_control())) {
                    o.type_str(t);
                    return Task::none();
                }
            }
        }
    }
    let Some(c) = app.console.as_mut() else { return Task::none() };
    match m {
        Msg::Key(keyboard::Event::KeyPressed { key, .. }) => {
            c.last_input = None;
            if let Some(a) = action_for_key(&key) {
                return update(app, Msg::Action(a));
            }
        }
        Msg::Key(_) => {}
        Msg::Pad(e) => match e {
            PadEvent::Ready => {
                // Pads known from before (a game held them meanwhile) are
                // re-announced now; forget the old list.
                c.pads.clear();
                c.axes.clear();
                c.pad_note = None;
            }
            PadEvent::Connected { pad, name, kind } => {
                tracing::info!("console: controller connected: {name}");
                let fresh = !c.pads.iter().any(|p| p.0 == pad);
                c.pads.retain(|p| p.0 != pad);
                c.pads.push((pad, name.clone(), kind));
                c.last_input = Some(kind);
                c.pad_note = None;
                if fresh {
                    c.toast = Some((format!("Controller connected: {name}"), Instant::now()));
                }
            }
            PadEvent::Disconnected { pad } => {
                let name = c.pads.iter().find(|p| p.0 == pad).map(|p| p.1.clone()).unwrap_or_else(|| "controller".into());
                tracing::info!("console: controller unplugged: {name}");
                c.pads.retain(|p| p.0 != pad);
                c.axes.retain(|a| a.0 != pad);
                if c.pads.is_empty() {
                    c.last_input = None;
                }
                c.toast = Some((format!("Controller unplugged: {name}"), Instant::now()));
            }
            PadEvent::Press { pad, button, stick, .. } => {
                c.last_input = c.pads.iter().find(|p| p.0 == pad).map(|p| p.2).or(Some(PadKind::Generic));
                c.last_pad = Some(pad);
                c.last_button = Some(if stick { stick_name(button) } else { button_name(button, c.last_input) });
                if let Some(a) = action_for_button(button) {
                    return update(app, Msg::Action(a));
                }
            }
            PadEvent::Release { .. } => {}
            PadEvent::Axes { pad, left, right, triggers } => {
                c.axes.retain(|a| a.0 != pad);
                c.axes.push((pad, left, right, triggers));
            }
            PadEvent::Stuck(why) => {
                tracing::warn!("console: controllers: {why}");
                c.toast = Some((why.clone(), Instant::now()));
                c.pad_note = Some(why);
            }
            PadEvent::Unavailable(why) => {
                tracing::info!("no controller support: {why}");
                c.pad_note = Some(format!("No controller support: {why}"));
            }
        },
        Msg::ToastTick => {
            if c.toast.as_ref().is_some_and(|t| t.1.elapsed() >= TOAST) {
                c.toast = None;
            }
        }
        Msg::Clock => c.clock = clock_text(),
        Msg::Frame(now) => {
            let dt = c.last_frame.map_or(Duration::ZERO, |t| now - t);
            if let Some((n, since, worst, last)) = c.fps.as_mut() {
                // Frame meter: frames per second and the slowest frame, once
                // a second, while anything animates.
                *n += 1;
                if let Some(l) = *last {
                    *worst = (*worst).max(now.saturating_duration_since(l));
                }
                *last = Some(now);
                let span = now.saturating_duration_since(*since);
                if span >= Duration::from_secs(1) {
                    let line = format!("fps {:.1}  slowest frame {:.1} ms", *n as f32 / span.as_secs_f32(), worst.as_secs_f32() * 1000.0);
                    tracing::info!("{line}");
                    eprintln!("{line}");
                    (*n, *since, *worst) = (0, now, Duration::ZERO);
                }
            }
            c.last_frame = Some(now);
            c.fade = (c.fade + dt.as_secs_f32() / FADE.as_secs_f32()).min(1.0);
            if c.fade >= 1.0 {
                c.previous = None;
                c.last_frame = None;
            }
        }
        Msg::Select(id) => {
            if c.selected == Some(id) && c.focus == Focus::Tiles {
                return update(app, Msg::Action(Action::Confirm));
            }
            c.focus = Focus::Tiles;
            return select(app, Some(id));
        }
        Msg::Hub(m) => return hub::update(app, m),
        Msg::OpenSettings => return runes::open(app),
        Msg::Runes(m) => return runes::update(app, m),
        Msg::OpenOsk(purpose, text) => c.osk = Some(osk::Osk::new(purpose, text)),
        Msg::OskKey(r, k) => {
            if let Some(o) = c.osk.as_mut() {
                o.row = r;
                o.col = k;
                let out = o.press();
                return osk_outcome(app, out);
            }
        }
        Msg::OpenHub(id) => return hub::open(app, id),
        Msg::LibrarySelect(i) => {
            if c.focus == Focus::Library(i) {
                return act_library(app, i, Action::Confirm);
            }
            focus_library(app, i);
        }
        Msg::OpenDownloads => {
            if let Some(c) = app.console.as_mut() {
                c.focus = Focus::Downloads(0);
            }
            return Task::none();
        }
        Msg::SessionAsk(a) => {
            app.session_ask = Some(a);
            app.session_note = None;
            if a == SessionAsk::Screens {
                return Task::perform(async { tokio::task::spawn_blocking(crate::session::screen_names).await.unwrap_or_default() }, |n| Message::Console(Msg::ScreenNames(n)));
            }
            return Task::none();
        }
        Msg::ScreenNames(n) => {
            app.session_screens = n;
            return Task::none();
        }
        Msg::SetScreens(choice) => {
            let trial = start_screens_trial(app);
            app.ctx.config.console.screens = choice.config().to_owned();
            return Task::batch([screens_changed(app), trial]);
        }
        Msg::SetMainScreen(name) => {
            let trial = start_screens_trial(app);
            app.ctx.config.console.main_screen = name;
            return Task::batch([screens_changed(app), trial]);
        }
        Msg::KeepScreens => {
            app.screens_trial = None;
            if let Err(e) = app.ctx.save_config() {
                tracing::warn!("saving the screens choice: {e}");
            }
            app.session_note = Some("Screens kept".into());
            return Task::none();
        }
        Msg::RevertScreens(id) => {
            let Some(t) = app.screens_trial.take_if(|t| t.id == id) else { return Task::none() };
            tracing::info!("session: screens trial {id} not kept; back to {:?} main {:?}", t.screens, t.main_screen);
            app.ctx.config.console.screens = t.screens;
            app.ctx.config.console.main_screen = t.main_screen;
            let task = screens_changed(app);
            app.session_note = Some("Back to the screens before".into());
            return task;
        }
        Msg::ScreensDone(r) => {
            app.session_note = Some(match r {
                Ok(()) if app.screens_trial.is_some() => format!("Screens changed. Keep them? Going back in {SCREENS_TRIAL_SECS} s otherwise"),
                Ok(()) => "Screens changed".into(),
                Err(e) => format!("Screens: {e}"),
            });
            return Task::none();
        }
        Msg::SessionCancel => {
            app.session_ask = None;
            app.session_note = None;
            return Task::none();
        }
        Msg::PowerNow(p) => {
            // Asked of the system off the UI thread (it may take a while to
            // answer); the menu stays open and says what is happening.
            app.session_ask = Some(SessionAsk::Power(p));
            app.session_note = Some(if p == crate::session::Power::Off { "Powering off…".into() } else { "Restarting…".into() });
            tracing::warn!("session: {p:?} requested");
            return Task::perform(
                async move { tokio::task::spawn_blocking(move || crate::session::power(p).map_err(|e| e.to_string())).await.unwrap_or_else(|e| Err(e.to_string())) },
                move |r| Message::Console(Msg::PowerDone(p, r)),
            );
        }
        Msg::PowerDone(p, r) => {
            match r {
                // The system is shutting down and will close Hearth.
                Ok(()) => tracing::warn!("session: {p:?} accepted by the system"),
                Err(e) => {
                    tracing::warn!("session: {p:?} refused: {e}");
                    let what = if p == crate::session::Power::Off { "power off" } else { "restart" };
                    app.session_note = Some(format!("Could not {what}: {e}"));
                    app.session_ask = Some(SessionAsk::Power(p));
                }
            }
            return Task::none();
        }
        Msg::SwitchDesktop(id) => {
            app.session_ask = None;
            let Some(d) = crate::session::desktops().into_iter().find(|d| d.id == id) else { return Task::none() };
            if app.ctx.config.console.desktop_session != d.id {
                app.ctx.config.console.desktop_session = d.id.clone();
                if let Err(e) = app.ctx.save_config() {
                    tracing::warn!("saving the desktop choice: {e}");
                }
            }
            match crate::session::request_desktop(&d) {
                Ok(()) => {
                    tracing::warn!("session: switching to {} ({})", d.name, d.id);
                    return super::quit();
                }
                Err(e) => {
                    tracing::warn!("switching to {}: {e}", d.name);
                    app.session_note = Some(format!("Could not switch to {}: {e}", d.name));
                    app.session_ask = Some(SessionAsk::ChooseDesktop);
                }
            }
            return Task::none();
        }
        Msg::ToDesktop => {
            app.console = None;
            app.fullscreen = false;
            return iced::window::latest().and_then(|id| {
                Task::batch([
                    iced::window::set_mode(id, iced::window::Mode::Windowed),
                    iced::window::resize(id, iced::Size::new(1180.0, 760.0)),
                ])
            });
        }
        Msg::Action(a) => return act(app, a),
    }
    Task::none()
}

/// Starts (or restarts) the trial for a new screens choice: remembers the
/// screens before the first untried choice and goes back to them after
/// [`SCREENS_TRIAL_SECS`] unless kept. Nothing is saved until kept, so the
/// next login also uses the screens that worked.
fn start_screens_trial(app: &mut App) -> Task<Message> {
    let id = app.screens_trial.as_ref().map_or(1, |t| t.id + 1);
    let (screens, main_screen) = match app.screens_trial.take() {
        Some(t) => (t.screens, t.main_screen),
        None => (app.ctx.config.console.screens.clone(), app.ctx.config.console.main_screen.clone()),
    };
    app.screens_trial = Some(ScreensTrial { id, screens, main_screen });
    Task::perform(tokio::time::sleep(std::time::Duration::from_secs(SCREENS_TRIAL_SECS)), move |_| Message::Console(Msg::RevertScreens(id)))
}

/// Asks the compositor to use the screens choice now (off the UI thread);
/// the menu stays open and says how it went. Saving is the caller's.
fn screens_changed(app: &mut App) -> Task<Message> {
    app.session_ask = Some(SessionAsk::Screens);
    app.session_note = Some("Changing screens…".into());
    let (screens, main) = (crate::session::Screens::parse(&app.ctx.config.console.screens), app.ctx.config.console.main_screen.clone());
    Task::perform(
        async move { tokio::task::spawn_blocking(move || crate::session::apply_screens(screens, &main)).await.unwrap_or_else(|e| Err(e.to_string())) },
        |r| Message::Console(Msg::ScreensDone(r)),
    )
}

/// Opens the library grid on the focused game (or the first one).
fn open_library(app: &mut App) -> Task<Message> {
    let Some(c) = app.console.as_ref() else { return Task::none() };
    let order = library_order(&app.games, c.lib_filter);
    let i = c.selected.and_then(|id| order.iter().position(|g| g.id == id)).unwrap_or(0);
    if let Some(c) = app.console.as_mut() {
        c.focus = Focus::Library(i);
    }
    focus_library(app, i);
    Task::none()
}

/// Shows the backdrop of the grid's focused game.
fn focus_library(app: &mut App, i: usize) {
    let Some(c) = app.console.as_ref() else { return };
    let target = library_order(&app.games, c.lib_filter).get(i).and_then(|g| backdrop_for(app, g));
    if let Some(c) = app.console.as_mut() {
        c.focus = Focus::Library(i);
        set_backdrop(c, target);
    }
}

fn act_library(app: &mut App, i: usize, a: Action) -> Task<Message> {
    let Some(c) = app.console.as_ref() else { return Task::none() };
    let order = library_order(&app.games, c.lib_filter);
    let game = order.get(i).map(|g| g.id);
    let len = order.len();
    match a {
        Action::Back | Action::Library => {
            if let Some(c) = app.console.as_mut() {
                c.focus = Focus::Tiles;
            }
            // Back on the home row; its own game's backdrop again.
            refresh(app);
        }
        Action::Confirm => {
            if let Some(m) = game.and_then(|id| app.game(id)).and_then(|g| game_actions(app, g).into_iter().find_map(|e| e.on_confirm)) {
                return Task::done(m);
            }
        }
        Action::PageLeft | Action::PageRight => {
            if let Some(c) = app.console.as_mut() {
                c.lib_filter = match c.lib_filter {
                    LibFilter::All => LibFilter::Installed,
                    LibFilter::Installed => LibFilter::All,
                };
            }
            // Keep the same game focused if it is still listed.
            let filter = app.console.as_ref().map_or(LibFilter::All, |c| c.lib_filter);
            let j = game.and_then(|id| library_order(&app.games, filter).iter().position(|g| g.id == id)).unwrap_or(0);
            focus_library(app, j);
        }
        Action::Up | Action::Down | Action::Left | Action::Right => focus_library(app, grid_step(i, len, LIB_COLS, a)),
        Action::Settings => return runes::open(app),
        Action::Menu | Action::Manage => {}
    }
    Task::none()
}

fn act(app: &mut App, a: Action) -> Task<Message> {
    super::audio::play(app, sound_for(a));
    // A FOMOD installer waiting for choices takes the controller.
    if !app.fomod.is_empty() {
        return super::fomod::act(app, a);
    }
    if let Some(o) = app.console.as_mut().and_then(|c| c.osk.as_mut()) {
        let out = o.act(a);
        return osk_outcome(app, out);
    }
    let Some(c) = app.console.as_ref() else { return Task::none() };
    let (focus, selected) = (c.focus, c.selected);
    let order: Vec<i64> = tile_order(&app.games).iter().map(|g| g.id).collect();
    let index = selected.and_then(|id| order.iter().position(|&x| x == id)).unwrap_or(0);
    let game = order.get(index).and_then(|&id| app.game(id));
    let n_actions = game.map_or(0, |g| game_actions(app, g).len());
    let set_focus = |app: &mut App, f: Focus| {
        if let Some(c) = app.console.as_mut() {
            c.focus = f;
        }
    };
    match (focus, a) {
        (_, Action::Menu) if !matches!(focus, Focus::Menu(_)) => {
            if let Some(c) = app.console.as_mut() {
                c.menu_return = focus;
            }
            set_focus(app, Focus::Menu(0));
        }
        (Focus::Menu(_), Action::Menu | Action::Back) => {
            let back = app.console.as_ref().map_or(Focus::Tiles, |c| c.menu_return);
            set_focus(app, back);
        }
        (Focus::Hub, _) => return hub::act(app, a),
        (Focus::Settings, _) => return runes::act(app, a),
        (_, Action::Settings) => return runes::open(app),
        (Focus::Downloads(i), Action::Up) => set_focus(app, Focus::Downloads(i.saturating_sub(1))),
        (Focus::Downloads(i), Action::Down) => set_focus(app, Focus::Downloads((i + 1).min(download_items(app).len().saturating_sub(1)))),
        (Focus::Downloads(i), Action::Confirm) => {
            if let Some(m) = download_items(app).into_iter().nth(i).and_then(|x| x.2) {
                return Task::done(m);
            }
        }
        (Focus::Downloads(_), Action::Back) => set_focus(app, Focus::Tiles),
        (Focus::Downloads(_), Action::Left | Action::Right | Action::PageLeft | Action::PageRight) => {}
        (Focus::Library(i), Action::Manage) => {
            let id = library_order(&app.games, app.console.as_ref().map_or(LibFilter::All, |c| c.lib_filter)).get(i).map(|g| g.id);
            if let Some(id) = id {
                return hub::open(app, id);
            }
        }
        (Focus::Library(i), _) => return act_library(app, i, a),
        (_, Action::Manage) => {
            if let Some(id) = selected {
                return hub::open(app, id);
            }
        }
        (_, Action::Library) => return open_library(app),
        (Focus::Menu(i), Action::Up) => set_focus(app, Focus::Menu(i.saturating_sub(1))),
        (Focus::Menu(i), Action::Down) => set_focus(app, Focus::Menu((i + 1).min(menu_entries(app).len() - 1))),
        (Focus::Menu(i), Action::Confirm) => {
            let msg = menu_entries(app).into_iter().nth(i).and_then(|e| e.on_confirm);
            set_focus(app, Focus::Tiles);
            if let Some(m) = msg {
                return Task::done(m);
            }
        }
        (Focus::Tiles, Action::Left | Action::Right | Action::PageLeft | Action::PageRight) => {
            let next = step(index, order.len(), a);
            return select(app, order.get(next).copied());
        }
        (Focus::Tiles, Action::Down) if n_actions > 0 => set_focus(app, Focus::Actions(0)),
        (Focus::Tiles, Action::Confirm) => {
            // Confirm on a tile = the game's main action (Play / Install).
            if let Some(m) = game.and_then(|g| game_actions(app, g).into_iter().find_map(|e| e.on_confirm)) {
                return Task::done(m);
            }
        }
        (Focus::Actions(i), Action::Left) => set_focus(app, Focus::Actions(i.saturating_sub(1))),
        (Focus::Actions(i), Action::Right) => set_focus(app, Focus::Actions((i + 1).min(n_actions.saturating_sub(1)))),
        (Focus::Actions(_), Action::Up | Action::Back) => set_focus(app, Focus::Tiles),
        (Focus::Actions(i), Action::Confirm) => {
            if let Some(m) = game.and_then(|g| game_actions(app, g).into_iter().nth(i)).and_then(|e| e.on_confirm) {
                return Task::done(m);
            }
        }
        _ => {}
    }
    Task::none()
}

/// Focuses a game: starts the backdrop crossfade and fetches its hero art
/// if it is not cached yet.
fn select(app: &mut App, id: Option<i64>) -> Task<Message> {
    // Only tiles of the row can be focused.
    let Some(id) = id.filter(|id| tile_order(&app.games).iter().any(|g| g.id == *id)) else { return Task::none() };
    let target = app.game(id).and_then(|g| backdrop_for(app, g));
    let need_art = app.game(id).is_some_and(|g| g.provider == ProviderId::Steam && (g.art.hero.is_none() || g.art.logo.is_none()));
    let Some(c) = app.console.as_mut() else { return Task::none() };
    if c.selected == Some(id) {
        return Task::none();
    }
    c.selected = Some(id);
    c.focus = Focus::Tiles;
    set_backdrop(c, target);
    if need_art {
        let paths = app.ctx.paths.clone();
        return Task::perform(
            async move { crate::library_sync::fetch_page_art(paths, id).await.map_err(|e| e.to_string()) },
            Message::PageArt,
        );
    }
    Task::none()
}

fn set_backdrop(c: &mut Console, target: Option<PathBuf>) {
    if c.backdrop == target {
        return;
    }
    c.previous = std::mem::replace(&mut c.backdrop, target);
    c.fade = if c.reduce_motion || c.previous.is_none() { 1.0 } else { 0.0 };
    c.last_frame = None;
}

/// The focused game if it is in the tile row, else the first tile (a
/// reload can drop a game from the row).
fn resolve(selected: Option<i64>, order: &[&GameRow]) -> Option<i64> {
    selected.filter(|id| order.iter().any(|g| g.id == *id)).or_else(|| order.first().map(|g| g.id))
}

/// After the library reloads (new hero art, install finished, grey copies
/// ready): keep focus on a tile that exists and show its backdrop.
pub fn refresh(app: &mut App) {
    let Some(c) = app.console.as_ref() else { return };
    if let Focus::Library(i) = c.focus {
        let len = library_order(&app.games, c.lib_filter).len();
        focus_library(app, i.min(len.saturating_sub(1)));
        return;
    }
    let selected = resolve(c.selected, &tile_order(&app.games));
    let target = selected.and_then(|id| app.game(id)).and_then(|g| backdrop_for(app, g));
    if let Some(c) = app.console.as_mut() {
        c.selected = selected;
        set_backdrop(c, target);
    }
}

pub fn subscription(app: &App) -> iced::Subscription<Message> {
    let Some(c) = &app.console else { return iced::Subscription::none() };
    let mut subs = vec![
        keyboard::listen().map(|e| Message::Console(Msg::Key(e))),
        iced::time::every(Duration::from_secs(10)).map(|_| Message::Console(Msg::Clock)),
    ];
    if c.toast.is_some() {
        subs.push(iced::time::every(Duration::from_millis(500)).map(|_| Message::Console(Msg::ToastTick)));
    }
    let in_settings = c.focus == Focus::Settings || matches!((c.focus, c.menu_return), (Focus::Menu(_), Focus::Settings));
    let settings_moving = in_settings && c.runes.as_ref().is_some_and(|r| runes::animating(app, r));
    if c.fade < 1.0 || settings_moving {
        subs.push(iced::window::frames().map(|t| Message::Console(Msg::Frame(t))));
    }
    // Only while no game from Hearth runs: the game needs the pads (one
    // process at a time can open a USB pad here). Back when it exits.
    if app.running.is_empty() {
        subs.push(iced::Subscription::run(pad_events).map(|e| Message::Console(Msg::Pad(e))));
    }
    iced::Subscription::batch(subs)
}

/// Controller events while console mode is open. The input thread stops
/// (and closes SDL) when this stream is dropped.
fn pad_events() -> impl iced::futures::Stream<Item = PadEvent> {
    use iced::futures::{SinkExt, StreamExt};
    iced::stream::channel(64, async |mut out: iced::futures::channel::mpsc::Sender<PadEvent>| {
        let (tx, mut rx) = iced::futures::channel::mpsc::unbounded();
        // Dropped with this stream: stops the thread and frees the pads.
        let Some(_input) = hearth_input::spawn(move |e| tx.unbounded_send(e).is_ok()) else { return };
        while let Some(e) = rx.next().await {
            if out.send(e).await.is_err() {
                break;
            }
        }
    })
}

/// Local time as HH:MM.
fn clock_text() -> String {
    // SAFETY: time(NULL) and localtime_r with valid pointers.
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return String::new();
        }
        format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
    }
}

/// Theme values the view needs, copied out so styles can be `'static`.
#[derive(Clone, Copy)]
struct Look {
    accent: Color,
    surface: Color,
    text: Color,
    text_dim: Color,
    ring: Color,
    button: Color,
    button_focused: Color,
    button_text_focused: Color,
    background: Color,
    tile: (f32, f32),
    focused_tile: (f32, f32),
    spacing: f32,
    glow: f32,
    radius: f32,
    dim: f32,
    scale: f32,
}

impl Look {
    fn of(app: &App) -> Look {
        let t = &app.theme.theme;
        let c = &t.console;
        Look {
            accent: col(t.colors.accent),
            surface: col(t.colors.surface),
            text: col(t.colors.text),
            text_dim: col(t.colors.text_dim),
            ring: col(t.colors.focus_ring),
            button: col(t.colors.button),
            button_focused: col(t.colors.button_focused),
            button_text_focused: col(t.colors.button_text_focused),
            background: col(t.colors.background),
            tile: (c.tile_width, c.tile_height),
            focused_tile: (c.tile_width * c.focus_scale, c.tile_height * c.focus_scale),
            spacing: c.tile_spacing,
            glow: c.focus_glow,
            radius: c.corner_radius,
            dim: c.backdrop_dim,
            scale: t.typography.scale,
        }
    }

    /// Text size scaled by the theme.
    fn sz(&self, px: f32) -> f32 {
        px * self.scale
    }
}

fn panel_style(look: Look, strength: f32) -> impl Fn(&iced::Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(Color { a: look.surface.a * strength, ..look.surface })),
        border: Border { radius: look.radius.into(), ..Border::default() },
        text_color: Some(look.text),
        ..container::Style::default()
    }
}

fn pill<'a>(look: Look, label: &str, focused: bool, on: Option<Message>) -> Element<'a, Message> {
    let b = button(text(label.to_owned()).size(look.sz(20.0))).padding([12, 28]).style(move |_, status| {
        let hover = matches!(status, button::Status::Hovered);
        button::Style {
            background: Some(Background::Color(if focused {
                look.button_focused
            } else if hover {
                Color { a: (look.button.a * 2.0).min(1.0), ..look.button }
            } else {
                look.button
            })),
            text_color: if focused { look.button_text_focused } else { look.text },
            border: Border { radius: 24.0.into(), ..Border::default() },
            ..button::Style::default()
        }
    });
    match on {
        Some(m) => b.on_press(m).into(),
        None => b.into(),
    }
}

fn tile<'a>(app: &'a App, look: Look, g: &'a GameRow, focused: bool, on_press: Msg) -> Element<'a, Message> {
    let (w, h) = if focused { look.focused_tile } else { look.tile };
    let pic: Element<'a, Message> = match &g.art.capsule {
        Some(p) => {
            let (path, opacity) = art(app, g, p);
            image(image::Handle::from_path(path))
                .width(w)
                .height(h)
                .content_fit(ContentFit::Cover)
                .border_radius((look.radius - 2.0).max(0.0))
                .opacity(opacity)
                .into()
        }
        None => container(text(&g.title).size(look.sz(14.0)).align_x(Alignment::Center))
            .center_x(w)
            .center_y(h)
            .padding(8)
            .style(panel_style(look, if g.installed_here() { 0.8 } else { 0.45 }))
            .into(),
    };
    let ring = container(pic).padding(3).style(move |_| container::Style {
        border: Border { color: if focused { look.ring } else { Color::TRANSPARENT }, width: 3.0, radius: (look.radius + 1.0).into() },
        shadow: if focused && look.glow > 0.0 {
            Shadow { color: Color { a: 0.6 * look.ring.a, ..look.ring }, offset: Vector::ZERO, blur_radius: look.glow }
        } else {
            Shadow::default()
        },
        ..container::Style::default()
    });
    button(ring).padding(0).style(button::text).on_press(Message::Console(on_press)).into()
}

fn top_bar(app: &App, look: Look, c: &Console) -> Element<'static, Message> {
    let mut r = row![text("Hearth").size(look.sz(22.0))].spacing(24).align_y(Alignment::Center);
    r = r.push(space::horizontal());
    if let Some((id, run)) = app.running.iter().next() {
        let title = app.game(*id).map(|g| g.title.clone()).unwrap_or_default();
        r = r.push(text(format!("● {title}: {}", run.status)).size(look.sz(16.0)).color(look.accent));
    }
    if !app.downloads.is_empty() {
        r = r.push(text(format!("⬇ {}", app.downloads.len())).size(look.sz(16.0)));
    }
    let pads = match (c.pads.len(), &c.pad_note) {
        (0, Some(_)) => "Controller not answering".to_owned(),
        (0, None) if !app.running.is_empty() => "Controllers with the game".to_owned(),
        (0, None) => "No controller".to_owned(),
        (1, _) => c.pads[0].1.clone(),
        (n, _) => format!("{n} controllers"),
    };
    r = r.push(text(format!("◉ {pads}")).size(look.sz(16.0)).color(if c.pads.is_empty() { look.text_dim } else { look.text }));
    if let Some(name) = super::steam::account_name(&app.steam) {
        r = r.push(text(name).size(look.sz(16.0)));
    }
    if app.theme.theme.console.show_clock {
        r = r.push(text(c.clock.clone()).size(look.sz(22.0)));
    }
    container(r).padding([18, 40]).width(Length::Fill).into()
}

fn info<'a>(app: &'a App, look: Look, c: &Console, g: &'a GameRow) -> Element<'a, Message> {
    let title: Element<'a, Message> = match &g.art.logo {
        Some(p) => {
            let (path, opacity) = art(app, g, p);
            image(image::Handle::from_path(path)).height(110).content_fit(ContentFit::Contain).opacity(opacity).into()
        }
        None => text(&g.title).size(look.sz(46.0)).into(),
    };
    let mut facts = Vec::new();
    if !g.installed_here() {
        facts.push(match &g.install {
            Some(i) if i.offline => "Drive offline".to_owned(),
            _ => "Not installed".to_owned(),
        });
    }
    let played = super::library::playtime(g.playtime_minutes);
    if !played.is_empty() {
        facts.push(format!("Played {played}"));
    }
    if let Some(t) = g.last_played {
        facts.push(format!("Last played {}", super::game::ago(t)));
    }
    let mut actions = row![].spacing(14);
    for (i, e) in game_actions(app, g).into_iter().enumerate() {
        actions = actions.push(pill(look, &e.label, c.focus == Focus::Actions(i), e.on_confirm));
    }
    column![title, text(facts.join("   ·   ")).size(look.sz(18.0)).color(look.text_dim), actions]
        .spacing(18)
        .into()
}

fn quick_menu<'a>(app: &'a App, look: Look, c: &Console) -> Element<'a, Message> {
    let mut list = column![text("Quick menu").size(look.sz(26.0))].spacing(12).width(360);
    for (i, e) in menu_entries(app).into_iter().enumerate() {
        list = list.push(pill(look, &e.label, c.focus == Focus::Menu(i), e.on_confirm));
    }
    container(container(list).padding(28).style(panel_style(look, 1.0))).center(Length::Fill).into()
}

/// The console screen with a notice on top when one is showing.
pub fn view<'a>(app: &'a App, c: &'a Console) -> Element<'a, Message> {
    let screen = view_screen(app, c);
    let Some((msg, _)) = &c.toast else { return screen };
    let look = Look::of(app);
    let note = container(text(msg.clone()).size(look.sz(17.0)).color(look.text)).padding([12, 22]).style(move |_| container::Style {
        background: Some(Background::Color(Color { a: 0.88, ..Color::from_rgb8(0x14, 0x10, 0x0c) })),
        border: Border { color: Color { a: 0.5, ..look.accent }, width: 1.0, radius: 12.0.into() },
        ..container::Style::default()
    });
    let layer = container(note).width(Length::Fill).height(Length::Fill).align_x(Alignment::Center).align_y(Alignment::End).padding([96, 40]);
    stack![screen, layer].width(Length::Fill).height(Length::Fill).into()
}

fn view_screen<'a>(app: &'a App, c: &'a Console) -> Element<'a, Message> {
    let look = Look::of(app);
    let shell = &app.theme.theme.console;
    // Backdrop: previous picture fading out under the new one.
    let mut back = stack![container(space::horizontal()).width(Length::Fill).height(Length::Fill).style(move |_| container::Style {
        background: Some(Background::Color(look.background)),
        ..container::Style::default()
    })];
    let layer = |p: &PathBuf, a: f32| -> Element<'a, Message> {
        image(image::Handle::from_path(p)).width(Length::Fill).height(Length::Fill).content_fit(ContentFit::Cover).opacity(a).into()
    };
    if let Some(p) = &c.previous {
        back = back.push(layer(p, 1.0 - c.fade));
    }
    if let Some(p) = &c.backdrop {
        back = back.push(layer(p, c.fade));
    }
    back = back.push(container(space::horizontal()).width(Length::Fill).height(Length::Fill).style(move |_| container::Style {
        background: Some(Background::Color(Color { a: look.dim, ..Color::BLACK })),
        ..container::Style::default()
    }));

    if let Some(f) = app.fomod.first() {
        return fomod_screen(app, look, c, f, back);
    }
    let in_hub = c.focus == Focus::Hub || matches!((c.focus, c.menu_return), (Focus::Menu(_), Focus::Hub));
    if in_hub && let Some(h) = &c.hub {
        return hub::view(app, look, c, h, back);
    }
    let in_settings = c.focus == Focus::Settings || matches!((c.focus, c.menu_return), (Focus::Menu(_), Focus::Settings));
    if in_settings && let Some(r) = &c.runes {
        let mut screen = stack![runes::view(app, c, r)].width(Length::Fill).height(Length::Fill);
        if matches!(c.focus, Focus::Menu(_)) {
            screen = screen.push(quick_menu(app, look, c));
        }
        return screen.into();
    }
    let in_downloads = matches!(c.focus, Focus::Downloads(_)) || matches!((c.focus, c.menu_return), (Focus::Menu(_), Focus::Downloads(_)));
    if in_downloads {
        return downloads_screen(app, look, c, back);
    }
    let in_library = matches!(c.focus, Focus::Library(_)) || matches!((c.focus, c.menu_return), (Focus::Menu(_), Focus::Library(_)));
    if in_library {
        return library_screen(app, look, c, back);
    }
    let order = tile_order(&app.games);
    let index = c.selected.and_then(|id| order.iter().position(|g| g.id == id)).unwrap_or(0);
    let start = window_start(index, order.len());
    let mut tiles = row![].spacing(look.spacing).align_y(Alignment::Start).height(look.focused_tile.1 + 8.0);
    for (i, g) in order.iter().enumerate().skip(start).take(VISIBLE) {
        let focused = i == index && matches!(c.focus, Focus::Tiles | Focus::Actions(_));
        tiles = tiles.push(tile(app, look, g, focused, Msg::Select(g.id)));
    }
    let focused_title: Element<'a, Message> = match order.get(index) {
        Some(g) => text(&g.title).size(look.sz(20.0)).into(),
        None => text("Your library is empty. Open Desktop mode from the quick menu (Tab) to add games.").size(look.sz(20.0)).into(),
    };
    let mut body = column![].spacing(10);
    if shell.show_top_bar {
        body = body.push(top_bar(app, look, c));
    } else {
        body = body.push(space::vertical().height(24));
    }
    body = body.push(container(column![tiles, focused_title].spacing(10)).padding([10, 40]));
    body = body.push(space::vertical().height(Length::Fill));
    if let Some(g) = order.get(index) {
        body = body.push(container(info(app, look, c, g)).padding([0, 40]));
    }
    if let Some(e) = &app.theme_error {
        // A broken theme keeps the last good one; say why, in place.
        let warn = col(app.theme.theme.colors.warning);
        body = body.push(container(text(format!("Theme not applied: {e}")).size(look.sz(14.0)).color(warn)).padding([4, 40]));
    }
    if shell.show_hints {
        let hint = hints(c.last_input);
        body = body.push(container(text(hint).size(look.sz(14.0)).color(look.text_dim)).padding([24, 40]));
    } else {
        body = body.push(space::vertical().height(24));
    }

    let mut screen = stack![back, body].width(Length::Fill).height(Length::Fill);
    if matches!(c.focus, Focus::Menu(_)) {
        screen = screen.push(quick_menu(app, look, c));
    }
    container(screen).style(move |_| container::Style { text_color: Some(look.text), ..container::Style::default() }).into()
}

/// Closes the keyboard when done/cancelled and hands the text over.
fn osk_outcome(app: &mut App, out: osk::Outcome) -> Task<Message> {
    let Some(c) = app.console.as_mut() else { return Task::none() };
    let purpose = match (&out, c.osk.as_ref()) {
        (osk::Outcome::Typing, _) | (_, None) => return Task::none(),
        (_, Some(o)) => o.purpose,
    };
    c.osk = None;
    let osk::Outcome::Done(text) = out else { return Task::none() };
    match purpose {
        osk::For::NexusSearch => hub::update(app, hub::HubMsg::SetQuery(text)),
        osk::For::NewProfile if !text.is_empty() => hub::update(app, hub::HubMsg::Profile(text)),
        osk::For::NewProfile => Task::none(),
        osk::For::Rule | osk::For::NewGroup => hub::update(app, hub::HubMsg::OskText(text)),
    }
}

/// The on-screen keyboard panel (bottom of the screen).
fn osk_view<'a>(look: Look, o: &'a osk::Osk, kind: Option<PadKind>) -> Element<'a, Message> {
    let mut keys = column![].spacing(8).align_x(Alignment::Center);
    for (r, row_keys) in o.rows().into_iter().enumerate() {
        let mut line = row![].spacing(8);
        for (k, key) in row_keys.into_iter().enumerate() {
            let focused = (r, k) == (o.row, o.col);
            let wide = !matches!(key, osk::Key::Char(_));
            let active = key == osk::Key::Shift && o.shift;
            let label = text(osk::Osk::label(key)).size(look.sz(20.0)).color(if focused { look.button_text_focused } else { look.text });
            line = line.push(
                button(container(label).center_x(Length::Fill))
                    .width(if wide { 150.0 } else { 58.0 })
                    .padding([10, 4])
                    .on_press(Message::Console(Msg::OskKey(r, k)))
                    .style(move |_, _| button::Style {
                        background: Some(Background::Color(if focused {
                            look.button_focused
                        } else if active {
                            look.accent
                        } else {
                            look.button
                        })),
                        border: Border { radius: 10.0.into(), ..Border::default() },
                        text_color: look.text,
                        ..button::Style::default()
                    }),
            );
        }
        keys = keys.push(line);
    }
    let hint = match kind {
        None => "type or use the keys · Enter done · Esc cancel",
        Some(PadKind::PlayStation) => "✕ key   □ space   ○ delete   L1/R1 shift   OPTIONS done",
        Some(_) => "A key   X space   B delete   LB/RB shift   Start done",
    };
    let panel = column![
        text(o.purpose.title()).size(look.sz(16.0)).color(look.text_dim),
        text(format!("{}▏", o.text)).size(look.sz(28.0)),
        keys,
        text(hint).size(look.sz(13.0)).color(look.text_dim),
    ]
    .spacing(12)
    .align_x(Alignment::Center);
    container(container(panel).padding(24).style(panel_style(look, 1.6)))
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::End)
        .padding(40)
        .into()
}

/// A FOMOD installer's step: options on the left (a window around the
/// focus), the focused option's picture and description on the right.
fn fomod_screen<'a>(app: &'a App, look: Look, c: &'a Console, f: &'a super::fomod::Chooser, back: iced::widget::Stack<'a, Message>) -> Element<'a, Message> {
    let title = app.game(f.game_id).map(|g| g.title.as_str()).unwrap_or("game");
    let steps = f.steps();
    let rows = f.rows();
    let mut list = column![].spacing(6);
    if let Some(si) = f.step() {
        const ROWS: usize = 10;
        let start = f.focus.saturating_sub(ROWS / 2).min(rows.len().saturating_sub(ROWS));
        let mut last_group = usize::MAX;
        for (i, &(gi, oi)) in rows.iter().enumerate().skip(start).take(ROWS) {
            let g = &f.pending.installer.steps[si].groups[gi];
            if gi != last_group {
                last_group = gi;
                list = list.push(text(format!("{}  ·  {}", g.name, g.kind.hint())).size(look.sz(14.0)).color(look.text_dim));
            }
            let focused = i == f.focus;
            let usable = f.kind(si, gi, oi) != hearth_mods::fomod::OptType::NotUsable;
            let fg = if focused { look.button_text_focused } else if usable { look.text } else { look.text_dim };
            list = list.push(
                container(text(super::fomod::row_label(f, si, gi, oi)).size(look.sz(20.0)).color(fg))
                    .padding([8, 16])
                    .width(Length::Fill)
                    .style(move |_| container::Style {
                        background: Some(Background::Color(if focused { look.button_focused } else { look.button })),
                        border: Border { radius: 12.0.into(), ..Border::default() },
                        ..container::Style::default()
                    }),
            );
        }
    }
    let mut detail = column![].spacing(10).width(Length::FillPortion(2));
    if let (Some(si), Some(&(gi, oi))) = (f.step(), rows.get(f.focus)) {
        let o = &f.pending.installer.steps[si].groups[gi].options[oi];
        if let Some(p) = f.image(si, gi, oi).map(std::path::Path::to_path_buf).or_else(|| f.module_image()) {
            detail = detail.push(image(image::Handle::from_path(p)).width(Length::Fill).height(300).content_fit(ContentFit::Contain));
        }
        detail = detail.push(text(o.name.clone()).size(look.sz(22.0)));
        let desc = if o.description.is_empty() { "No description.".to_owned() } else { o.description.clone() };
        detail = detail.push(text(desc).size(look.sz(15.0)).color(look.text_dim));
    }
    let panel = container(row![container(list).width(Length::FillPortion(3)), detail].spacing(24)).width(Length::Fill).padding(16).style(panel_style(look, 1.0));
    let mut body = column![].spacing(10);
    if app.theme.theme.console.show_top_bar {
        body = body.push(top_bar(app, look, c));
    }
    let step_name = f.step().map(|si| f.pending.installer.steps[si].name.clone()).unwrap_or_default();
    body = body.push(container(column![
        text(format!("Install {} for {title}", f.pending.name)).size(look.sz(30.0)),
        text(format!("Step {} of {}: {step_name}", f.at + 1, steps.len().max(1))).size(look.sz(18.0)).color(look.text_dim),
    ].spacing(4)).padding([0, 40]));
    body = body.push(container(panel).padding([10, 40]).height(Length::Fill));
    let mut status = column![].spacing(4);
    if f.busy {
        status = status.push(text("Installing…").size(look.sz(18.0)).color(look.accent));
    }
    if let Some(e) = &f.error {
        status = status.push(text(e.clone()).size(look.sz(16.0)).color(col(app.theme.theme.colors.error)));
    }
    if app.fomod.len() > 1 {
        status = status.push(text(format!("{} more installers wait after this one", app.fomod.len() - 1)).size(look.sz(14.0)).color(look.text_dim));
    }
    body = body.push(container(status).padding([0, 40]));
    if app.theme.theme.console.show_hints {
        let next = if f.is_last() { "install" } else { "next step" };
        let first = f.at == 0;
        let back = if first { "cancel" } else { "previous step" };
        let hint = match c.last_input {
            None => format!("↑↓ choose   Enter select   → {next}   ← previous   Esc {back}"),
            Some(PadKind::PlayStation) => format!("✕ select   ▶/R1 {next}   ◀/L1 previous   ○ {back}"),
            Some(_) => format!("A select   ▶/RB {next}   ◀/LB previous   B {back}"),
        };
        body = body.push(container(text(hint).size(look.sz(14.0)).color(look.text_dim)).padding([24, 40]));
    }
    let screen = stack![back, body].width(Length::Fill).height(Length::Fill);
    container(screen).style(move |_| container::Style { text_color: Some(look.text), ..container::Style::default() }).into()
}

/// The library grid screen: filter pills, a window of `LIB_ROWS` rows
/// around the focused tile, and the focused game's info.
fn library_screen<'a>(app: &'a App, look: Look, c: &'a Console, back: iced::widget::Stack<'a, Message>) -> Element<'a, Message> {
    let i = match (c.focus, c.menu_return) {
        (Focus::Library(i), _) | (Focus::Menu(_), Focus::Library(i)) => i,
        _ => 0,
    };
    let order = library_order(&app.games, c.lib_filter);
    let all = library_order(&app.games, LibFilter::All).len();
    let installed = library_order(&app.games, LibFilter::Installed).len();
    let filter_pill = |label: String, on: bool| -> Element<'a, Message> {
        container(text(label).size(look.sz(16.0)).color(if on { look.button_text_focused } else { look.text }))
            .padding([6, 16])
            .style(move |_| container::Style {
                background: Some(Background::Color(if on { look.button_focused } else { look.button })),
                border: Border { radius: 16.0.into(), ..Border::default() },
                ..container::Style::default()
            })
            .into()
    };
    let header = row![
        text("Game library").size(look.sz(30.0)),
        filter_pill(format!("All  {all}"), c.lib_filter == LibFilter::All),
        filter_pill(format!("Installed  {installed}"), c.lib_filter == LibFilter::Installed),
    ]
    .spacing(18)
    .align_y(Alignment::Center);
    // Rows window: the focused row stays visible, one row of context above.
    let row_of = i / LIB_COLS;
    let rows_total = order.len().div_ceil(LIB_COLS);
    let first_row = row_of.saturating_sub(1).min(rows_total.saturating_sub(LIB_ROWS));
    let mut grid = column![].spacing(look.spacing);
    for r in first_row..(first_row + LIB_ROWS).min(rows_total) {
        let mut line = row![].spacing(look.spacing);
        for (j, g) in order.iter().enumerate().skip(r * LIB_COLS).take(LIB_COLS) {
            line = line.push(tile(app, look, g, j == i && matches!(c.focus, Focus::Library(_)), Msg::LibrarySelect(j)));
        }
        grid = grid.push(line);
    }
    let mut body = column![].spacing(10);
    if app.theme.theme.console.show_top_bar {
        body = body.push(top_bar(app, look, c));
    }
    body = body.push(container(column![header, grid].spacing(20)).padding([10, 40]));
    body = body.push(space::vertical().height(Length::Fill));
    match order.get(i) {
        Some(g) => {
            let facts = format!("{}{}", g.title, if g.installed_here() { "" } else { "   ·   not installed" });
            body = body.push(container(text(facts).size(look.sz(22.0))).padding([0, 40]));
        }
        None => body = body.push(container(text("No games here.").size(look.sz(22.0))).padding([0, 40])),
    }
    if app.theme.theme.console.show_hints {
        let hint = match c.last_input {
            None => "arrows move   Enter play   PgUp/PgDn filter   Esc back",
            Some(PadKind::PlayStation) => "✕ play   L1/R1 all / installed   ○ back",
            Some(PadKind::Nintendo) => "B play   L/R all / installed   A back",
            Some(_) => "A play   LB/RB all / installed   B back",
        };
        body = body.push(container(text(hint).size(look.sz(14.0)).color(look.text_dim)).padding([24, 40]));
    }
    let mut screen = stack![back, body].width(Length::Fill).height(Length::Fill);
    if matches!(c.focus, Focus::Menu(_)) {
        screen = screen.push(quick_menu(app, look, c));
    }
    container(screen).style(move |_| container::Style { text_color: Some(look.text), ..container::Style::default() }).into()
}

/// Rows of the Downloads screen: (label, detail, what A does). Running
/// and waiting first, then the history, then "Clear history".
fn download_items(app: &App) -> Vec<(String, String, Option<Message>)> {
    use super::downloads::Msg as D;
    use hearth_core::downloads::{Again, State};
    let mut v = Vec::new();
    for e in app.transfers.active().chain(app.transfers.history().take(40)) {
        let pct = e.progress.filter(|_| e.state.active()).map(|p| format!("  {:.0}%", p * 100.0)).unwrap_or_default();
        let (state, on): (String, Option<Message>) = match &e.state {
            State::Waiting(w) => (format!("waiting: {w}"), e.url.clone().map(|u| Message::Nexus(super::nexus::Msg::AskOpen(format!("Open {u} in {}?", app.nexus.browser_name()), u)))),
            State::Paused => ("paused · A resumes".into(), Some(Message::Downloads(D::Again(e.id)))),
            State::Failed(why) if e.again.is_some() => (format!("failed: {why} · A tries again"), Some(Message::Downloads(D::Again(e.id)))),
            State::Failed(why) => (format!("failed: {why}"), None),
            State::Downloading | State::Queued | State::Installing if matches!(e.again, Some(Again::Steam { .. } | Again::Epic { .. })) => {
                let word = match e.state {
                    State::Queued => "queued",
                    State::Installing => "installing",
                    _ => "downloading",
                };
                (format!("{word}{pct} · A pauses"), Some(Message::Downloads(D::PauseEntry(e.id))))
            }
            State::Downloading => (format!("downloading{pct}"), None),
            State::Queued => ("queued".into(), None),
            State::Installing => ("installing".into(), None),
            State::Done => (if e.note.is_empty() { "done".into() } else { format!("done · {}", e.note) }, None),
            State::Cancelled => ("cancelled".into(), None),
        };
        let mark = if e.state.active() { "⬇" } else if e.state == State::Done { "✓" } else { "✗" };
        let game = e.game.as_ref().map(|(_, t)| format!(" · {t}")).unwrap_or_default();
        v.push((format!("{mark}  {}{game}", e.title), format!("{} · from {} · {state}", e.kind.label(), e.source), on));
    }
    if app.transfers.history().next().is_some() {
        v.push(("Clear history".into(), "finished downloads leave this list".into(), Some(Message::Downloads(D::ClearHistory))));
    }
    v
}

fn downloads_screen<'a>(app: &'a App, look: Look, c: &'a Console, back: iced::widget::Stack<'a, Message>) -> Element<'a, Message> {
    let i = match (c.focus, c.menu_return) {
        (Focus::Downloads(i), _) | (Focus::Menu(_), Focus::Downloads(i)) => i,
        _ => 0,
    };
    let items = download_items(app);
    let now = app.transfers.active().count();
    let mut list = column![row![text("Downloads").size(look.sz(30.0)), text(format!("{now} now")).size(look.sz(18.0)).color(look.text_dim)].spacing(18).align_y(Alignment::Center)].spacing(10);
    if items.is_empty() {
        list = list.push(text("Nothing downloaded yet. Game installs, mods and tools show up here.").size(look.sz(18.0)));
    }
    // A window of rows that keeps the focused one visible.
    const ROWS: usize = 8;
    let first = i.saturating_sub(2).min(items.len().saturating_sub(ROWS));
    for (j, (label, detail, _)) in items.iter().enumerate().skip(first).take(ROWS) {
        let focused = j == i && matches!(c.focus, Focus::Downloads(_));
        let row_el = container(column![text(label.clone()).size(look.sz(20.0)).color(if focused { look.button_text_focused } else { look.text }), text(detail.clone()).size(look.sz(14.0)).color(if focused { look.button_text_focused } else { look.text_dim })].spacing(2))
            .padding([10, 20])
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(Background::Color(if focused { look.button_focused } else { look.button })),
                border: Border { radius: look.radius.into(), ..Border::default() },
                ..container::Style::default()
            });
        list = list.push(row_el);
    }
    let mut body = column![].spacing(10);
    if app.theme.theme.console.show_top_bar {
        body = body.push(top_bar(app, look, c));
    }
    body = body.push(container(list).padding([10, 40]));
    body = body.push(space::vertical().height(Length::Fill));
    if app.theme.theme.console.show_hints {
        let hint = match c.last_input {
            None => "arrows move   Enter pause / resume / try again   Esc back",
            Some(PadKind::PlayStation) => "✕ pause / resume / try again   ○ back",
            Some(PadKind::Nintendo) => "B pause / resume / try again   A back",
            Some(_) => "A pause / resume / try again   B back",
        };
        body = body.push(container(text(hint).size(look.sz(14.0)).color(look.text_dim)).padding([24, 40]));
    }
    let mut screen = stack![back, body].width(Length::Fill).height(Length::Fill);
    if matches!(c.focus, Focus::Menu(_)) {
        screen = screen.push(quick_menu(app, look, c));
    }
    container(screen).style(move |_| container::Style { text_color: Some(look.text), ..container::Style::default() }).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hearth_core::library::{ArtPaths, InstallInfo};

    #[test]
    fn library_grid_moves_by_rows_and_stops_at_edges() {
        // 7 columns, 16 games: rows 0-6, 7-13, 14-15.
        assert_eq!(grid_step(0, 16, 7, Action::Left), 0);
        assert_eq!(grid_step(6, 16, 7, Action::Right), 6);
        assert_eq!(grid_step(3, 16, 7, Action::Down), 10);
        // Down into a short last row lands on its last tile.
        assert_eq!(grid_step(12, 16, 7, Action::Down), 15);
        assert_eq!(grid_step(15, 16, 7, Action::Down), 15);
        assert_eq!(grid_step(15, 16, 7, Action::Up), 8);
        assert_eq!(grid_step(2, 16, 7, Action::Up), 2);
        assert_eq!(grid_step(0, 0, 7, Action::Right), 0);
        assert_eq!(action_for_button(Button::North), Some(Action::Library));
    }

    #[test]
    fn controller_buttons_map_by_position() {
        assert_eq!(action_for_button(Button::South), Some(Action::Confirm));
        assert_eq!(action_for_button(Button::East), Some(Action::Back));
        assert_eq!(action_for_button(Button::Start), Some(Action::Menu));
        assert_eq!(action_for_button(Button::Guide), Some(Action::Menu));
        assert_eq!(action_for_button(Button::RightShoulder), Some(Action::PageRight));
        assert_eq!(action_for_button(Button::West), Some(Action::Manage));
        assert_eq!(action_for_button(Button::LeftStick), None);
        assert!(hints(Some(PadKind::PlayStation)).contains('✕'));
        assert!(hints(None).contains("Enter"));
    }

    #[test]
    fn shoulder_buttons_page_and_clamp() {
        assert_eq!(step(0, 24, Action::PageRight), 5);
        assert_eq!(step(21, 24, Action::PageRight), 23);
        assert_eq!(step(3, 24, Action::PageLeft), 0);
        assert_eq!(step(0, 0, Action::PageRight), 0);
    }

    fn g(id: i64, played: i64, fav: bool, installed: bool, cat: Category) -> GameRow {
        GameRow {
            id,
            provider: ProviderId::Steam,
            provider_game_id: id.to_string(),
            title: format!("Game {id}"),
            sort_key: format!("game {id}"),
            category: cat,
            favorite: fav,
            owned: true,
            playtime_minutes: 0,
            last_played: (played > 0).then_some(played),
            install: installed.then(|| InstallInfo { path: "/x".into(), size_bytes: None, offline: false }),
            target: None,
            art: ArtPaths::default(),
            tag: None,
        }
    }

    #[test]
    fn tiles_put_recent_then_favorites_then_installed_first() {
        let games = vec![
            g(1, 0, false, false, Category::Game),
            g(2, 0, false, true, Category::Game),
            g(3, 0, true, false, Category::Game),
            g(4, 50, false, false, Category::Game),
            g(5, 90, false, true, Category::Game),
            g(6, 99, false, true, Category::Tool),
        ];
        let ids: Vec<i64> = tile_order(&games).iter().map(|g| g.id).collect();
        assert_eq!(ids, [5, 4, 3, 2, 1], "tools are left out");
    }

    #[test]
    fn row_focus_clamps_and_window_follows() {
        assert_eq!(step(0, 5, Action::Left), 0);
        assert_eq!(step(0, 5, Action::Right), 1);
        assert_eq!(step(4, 5, Action::Right), 4);
        assert_eq!(step(2, 5, Action::Up), 2);
        assert_eq!(window_start(0, 30), 0);
        assert_eq!(window_start(5, 30), 3);
        assert_eq!(window_start(29, 30), 30 - VISIBLE);
        assert_eq!(window_start(3, 4), 0, "short rows never scroll");
    }

    #[test]
    fn focus_falls_back_to_the_first_tile() {
        let games = vec![g(1, 9, false, true, Category::Game), g(2, 0, false, true, Category::Game)];
        let order = tile_order(&games);
        assert_eq!(resolve(Some(2), &order), Some(2));
        assert_eq!(resolve(Some(77), &order), Some(1), "not in the row");
        assert_eq!(resolve(None, &order), Some(1));
        assert_eq!(resolve(Some(1), &[]), None);
    }

    #[test]
    fn keys_map_to_actions() {
        assert_eq!(action_for_key(&Key::Named(Named::ArrowLeft)), Some(Action::Left));
        assert_eq!(action_for_key(&Key::Named(Named::Enter)), Some(Action::Confirm));
        assert_eq!(action_for_key(&Key::Named(Named::Escape)), Some(Action::Back));
        assert_eq!(action_for_key(&Key::Named(Named::Tab)), Some(Action::Menu));
        assert_eq!(action_for_key(&Key::Character("D".into())), Some(Action::Right));
        assert_eq!(action_for_key(&Key::Character("x".into())), None);
    }
}
