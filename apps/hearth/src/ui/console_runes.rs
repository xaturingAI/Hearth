//! The console Settings screen, "Hearth Runes" (spec: the `hearth-runes`
//! skill, docs/hearth-runes-build-prompt.md).
//!
//! Two views: the Circle (ten rune stones around a glowing hearth) and the
//! Grimoire (one spellbook page of settings rows per rune). Everything is
//! drawn on one canvas in 1280×720 design units, scaled to the window
//! (`console_runes_draw.rs`); glows are cached sprites
//! (`console_runes_art.rs`).
//!
//! Rows tell the truth: each row is bound to a key of Hearth's config (or
//! to live state, read-only), or it is a visible `TODO(settings): <key>`
//! stub. What a row shows is read from the config every frame, and a change
//! is written to the config and saved at once; the binding logic below is
//! plain functions over `Config` so it is tested without a window.

use super::super::{App, Message};
use super::{Action, Focus, Msg as ConsoleMsg};
use hearth_core::Config;
use hearth_theme::{GlowStrength, Rgba};
use iced::Task;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

#[path = "console_runes_art.rs"]
pub mod art;
#[path = "console_runes_draw.rs"]
mod draw;

pub use draw::view;

/// What a row looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Text ending in ›; A opens a picker page (or does the action).
    Value,
    Toggle,
    Slider,
    Swatches,
}

/// What a row is bound to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bind {
    /// `[console] screens`: mirror / extend / single.
    Screens,
    /// `[console] main_screen`.
    MainScreen,
    /// `[ui] scale`.
    Scale,
    /// Live: controllers connected now (read-only).
    Pads,
    /// `[controllers] stick_percent`.
    StickSensitivity,
    /// `[controllers] trigger_percent`.
    TriggerPoint,
    /// Opens the live controller test; A there stores the stick centre
    /// (`[controllers] left_center`).
    PadTest,
    /// `scan_roots` (read-only here; edited in Desktop mode).
    ScanFolders,
    /// `[runners] default`.
    DefaultRunner,
    /// Live: the Steam sign-in (read-only here).
    Steam,
    /// Live: the Epic sign-in (read-only here).
    Epic,
    /// `[epic] install_root` (read-only here).
    InstallTo,
    /// `[downloads] limit_mb` (picker; applies to running downloads too).
    DownloadLimit,
    /// `[downloads] parallel` (picker).
    DownloadsAtOnce,
    /// `[downloads] gentle_disk`.
    GentleDisk,
    /// `[runes] glow`.
    Glow,
    /// `[runes] glow_strength`.
    GlowStrength,
    /// `[runes] flicker`.
    Flicker,
    /// `[runes] ink`.
    Ink,
    /// `[console] theme`.
    Backdrop,
    /// `[console] compositor`.
    Compositor,
    /// Live: whether the login-screen entry is installed (read-only).
    LoginSession,
    /// Action: leave for the desktop.
    ReturnToDesktop,
    /// Action: quit Hearth (asks first).
    Quit,
    /// Live: the sound server's default output (picker).
    AudioOutput,
    /// Live: the default output's volume (A mutes).
    Volume,
    /// `[audio] ui_sounds`.
    UiSounds,
    /// `[audio] sound_pack` (picker; plays each pack while choosing).
    SoundPack,
    /// `[audio] music`.
    Music,
    /// Opens the equalizer page (shows `[audio] eq` and its preset).
    Equalizer,
    /// Opens the microphone test (shows the default input).
    Microphone,
    /// `[audio] eq` (equalizer page).
    EqOn,
    /// `[audio] eq_gains` set from a preset (equalizer page).
    EqPreset,
    /// `[audio] eq_gains[n]` (equalizer page).
    EqBand(u8),
    /// Live: the default input (microphone page, picker).
    MicInput,
    /// Live: the default input's volume.
    MicVolume,
    /// Live: hear the microphone (microphone page; not saved).
    MicMonitor,
    /// Action: a chime left, then right.
    SpeakerTest,
    /// Not built yet: shown as `TODO(settings): <key>`.
    Todo(&'static str),
}

#[derive(Debug, Clone, Copy)]
pub struct RowDef {
    pub label: &'static str,
    /// The spec's control for the row. Built rows must draw as it (tested);
    /// stubs keep it for when they are built.
    #[cfg_attr(not(test), allow(dead_code))]
    pub kind: Kind,
    pub bind: Bind,
}

const fn r(label: &'static str, kind: Kind, bind: Bind) -> RowDef {
    RowDef { label, kind, bind }
}

/// One rune: a settings page.
pub struct Rune {
    pub name: &'static str,
    pub summary: &'static str,
    pub flavor: &'static str,
    /// SVG path on a 40×40 grid (original glyphs, see the spec).
    pub path: &'static str,
    pub rows: &'static [RowDef],
}

use Bind::*;
use Kind::*;

pub const RUNES: [Rune; 10] = [
    Rune {
        name: "Display",
        summary: "Screens, scaling, two-display layout",
        flavor: "How the shell meets your screens: which one holds the console, and how large everything reads from the couch.",
        path: "M20 4 L32 20 L20 36 L8 20 Z M20 4 V36",
        rows: &[
            r("Display layout", Value, Screens),
            r("Console shows on", Value, MainScreen),
            r("Interface scale", Value, Scale),
            r("Refresh rate", Value, Todo("display.refresh_rate")),
            r("HDR", Toggle, Todo("display.hdr")),
            r("Night warmth", Value, Todo("display.night_warmth")),
        ],
    },
    Rune {
        name: "Audio",
        summary: "Output device, UI sounds, music",
        flavor: "The crackle of the fire and the click of each rune. Turn the hearth up, or let it burn quietly.",
        path: "M12 6 V34 M12 12 L28 6 M12 20 L28 14 M28 6 V26",
        rows: &[
            r("Output device", Value, AudioOutput),
            r("Interface sounds", Toggle, UiSounds),
            r("Sound pack", Value, SoundPack),
            r("Background music", Toggle, Music),
            r("Master volume", Slider, Volume),
            r("Equalizer", Value, Equalizer),
            r("Microphone", Value, Microphone),
        ],
    },
    Rune {
        name: "Controllers",
        summary: "Pads, mappings, glyphs, rumble",
        flavor: "Every pad that finds its way to the fire. Teach Hearth its buttons, and choose which symbols it wears.",
        path: "M8 12 L20 28 L32 12 M20 28 V36 M14 5 H26",
        rows: &[
            r("Connected pads", Value, Pads),
            r("Stick sensitivity", Slider, StickSensitivity),
            r("Trigger point", Slider, TriggerPoint),
            r("Test and calibrate", Value, PadTest),
            r("Button glyphs", Value, Todo("controllers.glyphs")),
            r("Remap buttons", Value, Todo("controllers.remap")),
            r("Rumble", Toggle, Todo("controllers.rumble")),
        ],
    },
    Rune {
        name: "Library",
        summary: "Drives, folders, sorting, collections",
        flavor: "Where your games and apps live, across every drive, and how the shelves are kept in order.",
        path: "M10 6 V34 M30 6 V34 M10 20 H30 M14 6 H26",
        rows: &[
            r("Library drives", Value, Todo("library.drives")),
            r("Scan folders", Value, ScanFolders),
            r("Sort by", Value, Todo("library.sort")),
            r("Show apps and tools", Toggle, Todo("library.show_apps")),
            r("Collections", Value, Todo("library.collections")),
        ],
    },
    Rune {
        name: "Runners",
        summary: "Wine, Proton builds, prefixes, DXVK",
        flavor: "The old magic that lets Windows games walk on BSD. Choose your Wine, and give each game a room of its own.",
        path: "M20 4 V36 M8 12 L20 20 L32 12 M8 28 L20 20 L32 28",
        rows: &[
            r("Default runner", Value, DefaultRunner),
            r("One prefix per game", Toggle, Todo("runners.prefix_per_game")),
            r("DXVK", Value, Todo("runners.dxvk")),
            r("Manage runners", Value, Todo("runners.manage")),
            r("Winetricks", Value, Todo("runners.winetricks")),
        ],
    },
    Rune {
        name: "Accounts",
        summary: "Steam, Epic and GOG sign-ins",
        flavor: "The stores that know your name. Sign in once and their libraries join the shelves.",
        path: "M20 4 V36 M20 10 L30 16 L20 22",
        rows: &[
            r("Steam", Value, Steam),
            r("Epic Games", Value, Epic),
            r("GOG", Value, Todo("accounts.gog")),
            r("Sign out everywhere", Value, Todo("accounts.sign_out_all")),
        ],
    },
    Rune {
        name: "Network",
        summary: "Downloads, bandwidth, offline mode",
        flavor: "How gifts arrive at the door: download speed, where they land, and whether the door stays shut.",
        path: "M6 20 H34 M20 6 V34 M10 10 L30 30",
        rows: &[
            r("Download limit", Value, DownloadLimit),
            r("Pieces at once", Value, DownloadsAtOnce),
            r("Gentle on slow disks", Toggle, GentleDisk),
            r("Install to", Value, InstallTo),
            r("Offline mode", Toggle, Todo("network.offline")),
            r("Check for updates", Value, Todo("network.check_updates")),
        ],
    },
    Rune {
        name: "Rice",
        summary: "Colors, backdrops, runes, glow",
        flavor: "Colors, backdrops, and the runes that mark each page. Change them here and the whole shell follows.",
        path: "M20 4 L34 32 H6 Z M20 16 V26",
        rows: &[
            r("Rune glow", Toggle, Glow),
            r("Glow strength", Slider, GlowStrength),
            r("Candle flicker", Toggle, Flicker),
            r("Ink color", Swatches, Ink),
            r("Page-turn sound", Toggle, Todo("rice.page_turn_sound")),
            r("Shell backdrop", Value, Backdrop),
        ],
    },
    Rune {
        name: "Session",
        summary: "Desktop login, compositor, displays",
        flavor: "What happens when you sit down: start at the fire, or at the desk, and how the compositor lays the room.",
        path: "M8 8 L32 32 M32 8 L8 32 M20 4 V12 M20 28 V36",
        rows: &[
            r("Start in console mode", Toggle, Todo("session.start_in_console")),
            r("Login session", Value, LoginSession),
            r("Compositor", Value, Compositor),
            r("Display arrangement", Value, Screens),
            r("Autostart apps", Value, Todo("session.autostart")),
        ],
    },
    Rune {
        name: "Power",
        summary: "Sleep, restart Hearth, quit",
        flavor: "Bank the fire for the night, or let it go out.",
        path: "M14 6 V34 M26 6 V34 M14 6 L26 34",
        rows: &[
            r("Sleep", Value, Todo("power.sleep")),
            r("Restart Hearth", Value, Todo("power.restart_hearth")),
            r("Return to desktop", Value, ReturnToDesktop),
            r("Quit Hearth", Value, Quit),
        ],
    },
];

/// The Audio rune's place in `RUNES`.
pub const AUDIO_PAGE: usize = 1;

/// A page inside a rune's page (Audio → Equalizer, Audio → Microphone).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sub {
    Eq,
    Mic,
}

impl Sub {
    pub fn title(self) -> &'static str {
        match self {
            Sub::Eq => "Equalizer",
            Sub::Mic => "Microphone",
        }
    }

    /// The row of the rune's page that opens it (focus returns there).
    pub fn opener(self) -> Bind {
        match self {
            Sub::Eq => Equalizer,
            Sub::Mic => Microphone,
        }
    }
}

use hearth_audio::eq::BANDS;

pub const EQ_ROWS: [RowDef; 7] = [
    r("Equalizer", Toggle, EqOn),
    r("Preset", Slider, EqPreset),
    r(BANDS[0].1, Slider, EqBand(0)),
    r(BANDS[1].1, Slider, EqBand(1)),
    r(BANDS[2].1, Slider, EqBand(2)),
    r(BANDS[3].1, Slider, EqBand(3)),
    r(BANDS[4].1, Slider, EqBand(4)),
];

pub const MIC_ROWS: [RowDef; 4] = [r("Microphone", Value, MicInput), r("Input volume", Slider, MicVolume), r("Hear yourself", Toggle, MicMonitor), r("Test speakers", Value, SpeakerTest)];

pub fn sub_rows(sub: Sub) -> &'static [RowDef] {
    match sub {
        Sub::Eq => &EQ_ROWS,
        Sub::Mic => &MIC_ROWS,
    }
}

/// The rows on the right page now: a sub-page's, else the rune's.
pub fn rows_of(page: usize, sub: Option<Sub>) -> &'static [RowDef] {
    match sub {
        Some(s) => sub_rows(s),
        None => RUNES[page.min(RUNES.len() - 1)].rows,
    }
}

/// Volume steps on the sliders (percent).
const VOLUME_STEP: u8 = 5;

/// The ink colours offered on the Rice page.
pub const INKS: [&str; 4] = ["#8a4316", "#2b1f15", "#2f5d57", "#5b2a4a"];

/// Stick sensitivity steps: (percent of full tilt to move, name).
pub const STICK_STEPS: [(u8, &str); 5] = [(80, "Very low"), (70, "Low"), (61, "Medium"), (50, "High"), (40, "Very high")];
/// Trigger point steps: (percent pressed to count, name).
pub const TRIGGER_STEPS: [(u8, &str); 5] = [(15, "Light"), (30, "Soft"), (49, "Medium"), (65, "Firm"), (80, "Very firm")];

fn nearest(steps: &[(u8, &str)], v: u8) -> usize {
    steps.iter().enumerate().min_by_key(|(_, s)| (s.0 as i32 - v as i32).abs()).map_or(0, |(i, _)| i)
}

/// Interface scales offered on the Display page.
const SCALES: [f32; 7] = [0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 2.0];

/// Parsed glyphs, in `RUNES` order.
pub static GLYPHS: LazyLock<Vec<Vec<art::Seg>>> =
    LazyLock::new(|| RUNES.iter().map(|r| art::parse_path(r.path).unwrap_or_default()).collect());

/// Roman chapter numbers.
pub const ROMAN: [&str; 10] = ["I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X"];

// ---------------------------------------------------------------------------
// Binding: plain functions over the config and what Hearth knows right now.

/// What Hearth knows right now, besides the config (read from `App`).
#[derive(Debug, Clone, Default)]
pub struct Env {
    pub in_session: bool,
    /// Screens connected (login session only).
    pub screens: Vec<String>,
    pub pads: Vec<String>,
    /// Why controllers do not work right now.
    pub pad_note: Option<String>,
    pub steam: Option<String>,
    pub epic: Option<String>,
    /// Theme folders installed (besides "default").
    pub themes: Vec<String>,
    pub login_entry: bool,
    /// The theme's defaults for the glow and ink rows.
    pub theme_glow: bool,
    pub theme_strength: Option<GlowStrength>,
    pub theme_ink: String,
    /// The theme's ink swatches (hex); empty: the spec's warm four.
    pub theme_inks: Vec<String>,
    pub desktop: Option<String>,
    /// The sound server as last read (None: not read yet).
    pub audio: Option<hearth_audio::Status>,
    /// Sound packs offered: (label, `[audio] sound_pack` value).
    pub packs: Vec<(String, String)>,
    /// The theme's own sound pack's name.
    pub theme_pack: String,
    /// The microphone test plays you back.
    pub mic_monitor: bool,
}

/// What a row shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Shown {
    /// A value that A changes (picker or action).
    Value(String),
    /// Live or read-only text (A does nothing).
    Info(String),
    Toggle(bool),
    Slider { at: usize, of: usize, label: String },
    Swatches { colors: Vec<String>, at: Option<usize> },
    /// An action; A asks or does it.
    Action(String),
    Todo(&'static str),
}

/// What the screen must do after a change.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Save the config.
    Save,
    /// Save, then reload the theme.
    Theme,
    /// Login session: try this screens layout (the session menu's 15 s
    /// trial; saved only when kept).
    TryScreens(crate::session::Screens),
    TryMainScreen(String),
    /// Save and hand the new calibration to the input thread.
    Controllers,
    /// Ask first, then quit.
    AskQuit,
    /// Leave for the desktop (asks first).
    AskDesktop,
    /// Save, then bring Hearth's sound in step (pack, music, equalizer).
    SaveAudio,
    /// Tell the sound server (live; nothing is saved by Hearth).
    Audio(super::super::audio::Do),
    None,
}

/// Effective glow: your choice, else the theme's; strength "off" is off.
pub fn glow_on(cfg: &Config, env: &Env) -> bool {
    cfg.runes.glow.unwrap_or(env.theme_glow) && strength(cfg, env) != GlowStrength::Off
}

pub fn strength(cfg: &Config, env: &Env) -> GlowStrength {
    GlowStrength::parse(&cfg.runes.glow_strength).or(env.theme_strength).unwrap_or(GlowStrength::Warm)
}

pub fn flicker_on(cfg: &Config) -> bool {
    cfg.runes.flicker.unwrap_or(true)
}

/// The page ink in use (your choice, else the theme's).
pub fn ink(cfg: &Config, env: &Env) -> String {
    // A saved ink counts only while the theme offers it (an ink picked in
    // another theme falls back to this theme's own), so the row marks the
    // ink the page really uses.
    let offered = inks(env);
    if Rgba::parse(&cfg.runes.ink).is_ok() && offered.iter().any(|i| i.eq_ignore_ascii_case(&cfg.runes.ink)) { cfg.runes.ink.clone() } else { env.theme_ink.clone() }
}

/// The ink swatches of the theme in use.
pub fn inks(env: &Env) -> Vec<String> {
    if env.theme_inks.is_empty() { INKS.iter().map(|s| s.to_string()).collect() } else { env.theme_inks.clone() }
}

fn screens_label(s: &str) -> &'static str {
    crate::session::Screens::parse(s).label()
}

fn scale_label(s: f32) -> String {
    format!("{:.0} %", s * 100.0)
}

fn path_label(p: &std::path::Path) -> String {
    let s = p.display().to_string();
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() && s.starts_with(&h) => format!("~{}", &s[h.len()..]),
        _ => s,
    }
}

pub fn shown(cfg: &Config, env: &Env, b: Bind) -> Shown {
    match b {
        Screens => Shown::Value(screens_label(&cfg.console.screens).to_owned()),
        MainScreen => Shown::Value(if cfg.console.main_screen.is_empty() { "Automatic".into() } else { cfg.console.main_screen.clone() }),
        Scale => Shown::Value(scale_label(cfg.ui.scale)),
        Pads => Shown::Info(match env.pads.len() {
            0 if env.pad_note.is_some() => "Not answering: plug it in again".into(),
            0 => "None connected".into(),
            1 => env.pads[0].clone(),
            n => format!("{n} pads"),
        }),
        StickSensitivity => {
            let at = nearest(&STICK_STEPS, cfg.controllers.stick_percent);
            Shown::Slider { at, of: STICK_STEPS.len(), label: STICK_STEPS[at].1.into() }
        }
        TriggerPoint => {
            let at = nearest(&TRIGGER_STEPS, cfg.controllers.trigger_percent);
            Shown::Slider { at, of: TRIGGER_STEPS.len(), label: TRIGGER_STEPS[at].1.into() }
        }
        PadTest => Shown::Value(if cfg.controllers.left_center == [0, 0] { "Open".into() } else { "Centre set".into() }),
        ScanFolders => Shown::Info(match cfg.scan_roots.len() {
            0 => "None (Desktop mode adds them)".into(),
            1 => path_label(&cfg.scan_roots[0]),
            n => format!("{n} folders"),
        }),
        DefaultRunner => Shown::Value(cfg.runners.default.as_deref().map_or("Automatic".into(), |p| p.file_name().map_or_else(|| path_label(p), |n| n.to_string_lossy().into_owned()))),
        Steam => Shown::Info(env.steam.as_ref().map_or("Signed out".into(), |a| format!("Signed in as {a}"))),
        Epic => Shown::Info(env.epic.as_ref().map_or("Signed out".into(), |a| format!("Signed in as {a}"))),
        InstallTo => Shown::Info(format!("Epic: {}", cfg.epic.install_root.as_deref().map_or("~/Games/Epic".into(), path_label))),
        DownloadLimit => Shown::Value(super::super::downloads::limit_label(cfg.downloads.limit_mb)),
        DownloadsAtOnce => Shown::Value(cfg.downloads.parallel().to_string()),
        GentleDisk => Shown::Toggle(cfg.downloads.gentle_disk),
        Glow => Shown::Toggle(glow_on(cfg, env)),
        GlowStrength => {
            let s = strength(cfg, env);
            let at = GlowStrength::ALL.iter().position(|x| *x == s).unwrap_or(2);
            let mut label = s.name().to_owned();
            label[..1].make_ascii_uppercase();
            Shown::Slider { at, of: GlowStrength::ALL.len(), label }
        }
        Flicker => Shown::Toggle(flicker_on(cfg)),
        Ink => {
            let now = ink(cfg, env);
            let offered = inks(env);
            let at = offered.iter().position(|s| s.eq_ignore_ascii_case(&now));
            Shown::Swatches { colors: offered, at }
        }
        Backdrop => Shown::Value(cfg.console.theme.clone()),
        Compositor => Shown::Value(compositor_label(&cfg.console.compositor).to_owned()),
        LoginSession => Shown::Info(if env.login_entry { "Installed".into() } else { "Not installed".into() }),
        ReturnToDesktop => Shown::Action(match (&env.desktop, env.in_session) {
            (Some(d), true) => format!("Switch to {d}"),
            (None, true) => "Choose a desktop".into(),
            (_, false) => "Desktop window".into(),
        }),
        Quit => Shown::Action(if env.in_session { "Log out".into() } else { "Quit".into() }),
        AudioOutput => match &env.audio {
            None => Shown::Info("Listening…".into()),
            Some(s) if s.outputs.is_empty() => Shown::Info(no_sound(s)),
            Some(s) => Shown::Value(s.output_device().map_or("Choose one".into(), |d| d.label())),
        },
        Volume => volume_slider(env.audio.as_ref().and_then(|s| s.volume), env.audio.as_ref().is_some_and(|s| s.muted)),
        UiSounds => Shown::Toggle(cfg.audio.ui_sounds),
        SoundPack => Shown::Value(pack_label(cfg, env)),
        Music => Shown::Toggle(cfg.audio.music),
        Equalizer => Shown::Value(if cfg.audio.eq { hearth_audio::eq::preset_label(hearth_audio::eq::preset_of(&cfg.audio.eq_gains)).into() } else { "Off".into() }),
        Microphone => match &env.audio {
            None => Shown::Value("Test".into()),
            Some(s) => Shown::Value(s.input_device().map_or_else(|| if s.inputs.is_empty() { "None found".into() } else { "Choose one".into() }, |d| d.label())),
        },
        EqOn => Shown::Toggle(cfg.audio.eq),
        EqPreset => {
            let key = hearth_audio::eq::preset_of(&cfg.audio.eq_gains);
            let at = hearth_audio::eq::PRESETS.iter().position(|p| p.0 == key).unwrap_or(0);
            Shown::Slider { at, of: hearth_audio::eq::PRESETS.len(), label: hearth_audio::eq::preset_label(key).into() }
        }
        EqBand(i) => {
            let g = cfg.audio.eq_gains.get(i as usize).copied().unwrap_or(0).clamp(-hearth_audio::eq::MAX_DB, hearth_audio::eq::MAX_DB);
            Shown::Slider { at: (g + hearth_audio::eq::MAX_DB) as usize, of: 2 * hearth_audio::eq::MAX_DB as usize + 1, label: db_label(g) }
        }
        MicInput => match &env.audio {
            None => Shown::Info("Listening…".into()),
            Some(s) if s.inputs.is_empty() => Shown::Info("No microphone found".into()),
            Some(s) => Shown::Value(s.input_device().map_or("Choose one".into(), |d| d.label())),
        },
        MicVolume => volume_slider(env.audio.as_ref().and_then(|s| s.in_volume), env.audio.as_ref().is_some_and(|s| s.in_muted)),
        MicMonitor => Shown::Toggle(env.mic_monitor),
        SpeakerTest => Shown::Action("Play".into()),
        Todo(k) => Shown::Todo(k),
    }
}

/// Why there is nothing to choose.
fn no_sound(s: &hearth_audio::Status) -> String {
    match s.kind {
        hearth_audio::Kind::None => "No sound devices".into(),
        _ => "No outputs found".into(),
    }
}

fn volume_slider(v: Option<u8>, muted: bool) -> Shown {
    let of = 100 / VOLUME_STEP as usize + 1;
    match v {
        None => Shown::Slider { at: 0, of, label: "—".into() },
        Some(v) => {
            let v = v.min(100);
            Shown::Slider { at: ((v + VOLUME_STEP / 2) / VOLUME_STEP) as usize, of, label: if muted { "Muted".into() } else { format!("{v} %") } }
        }
    }
}

fn db_label(g: i8) -> String {
    match g {
        0 => "0 dB".into(),
        g if g > 0 => format!("+{g} dB"),
        g => format!("−{} dB", -g),
    }
}

/// The sound pack in use, by name.
fn pack_label(cfg: &Config, env: &Env) -> String {
    if let Some(p) = env.packs.iter().find(|p| p.1 == cfg.audio.sound_pack) {
        return p.0.clone();
    }
    match cfg.audio.sound_pack.as_str() {
        "" if env.theme_pack.is_empty() => "The theme's own".into(),
        "" => format!("The theme's own · {}", env.theme_pack),
        other => other.to_owned(),
    }
}

const COMPOSITORS: [(&str, &str); 4] = [("auto", "Automatic"), ("hyprland", "Hyprland"), ("cage", "Cage"), ("gamescope", "gamescope")];

fn compositor_label(v: &str) -> &'static str {
    COMPOSITORS.iter().find(|(k, _)| *k == v).map_or("Automatic", |(_, l)| l)
}

/// Choices of a picker row: (label, value).
pub fn options(cfg: &Config, env: &Env, b: Bind) -> Vec<(String, String)> {
    use crate::session::Screens as S;
    match b {
        DownloadLimit => {
            use super::super::downloads::{LIMIT_CHOICES, limit_label};
            let mut v: Vec<u32> = LIMIT_CHOICES.to_vec();
            // A hand-set limit stays choosable.
            if !v.contains(&cfg.downloads.limit_mb) {
                v.push(cfg.downloads.limit_mb);
                v.sort_unstable();
            }
            v.into_iter().map(|mb| (limit_label(mb), mb.to_string())).collect()
        }
        DownloadsAtOnce => super::super::downloads::PARALLEL_CHOICES
            .iter()
            .map(|n| (if *n == 8 { format!("{n} (default)") } else { n.to_string() }, n.to_string()))
            .collect(),
        Screens => [S::Mirror, S::Extend, S::Single].iter().map(|s| (s.label().to_owned(), s.config().to_owned())).collect(),
        MainScreen => {
            let mut v = vec![("Automatic (an external screen first)".to_owned(), String::new())];
            let mut names = env.screens.clone();
            if !cfg.console.main_screen.is_empty() && !names.contains(&cfg.console.main_screen) {
                names.push(cfg.console.main_screen.clone());
            }
            v.extend(names.into_iter().map(|n| (n.clone(), n)));
            v
        }
        Scale => SCALES.iter().map(|s| (scale_label(*s), s.to_string())).collect(),
        DefaultRunner => {
            let mut v = vec![("Automatic".to_owned(), String::new())];
            let mut paths = cfg.runners.custom.clone();
            if let Some(d) = &cfg.runners.default
                && !paths.contains(d)
            {
                paths.push(d.clone());
            }
            v.extend(paths.iter().map(|p| (path_label(p), p.display().to_string())));
            v
        }
        Backdrop => {
            let mut names = vec![hearth_theme::DEFAULT_NAME.to_owned()];
            names.extend(env.themes.iter().filter(|t| t.as_str() != hearth_theme::DEFAULT_NAME).cloned());
            names.into_iter().map(|n| (n.clone(), n)).collect()
        }
        Compositor => COMPOSITORS.iter().map(|(k, l)| (l.to_string(), k.to_string())).collect(),
        AudioOutput => env.audio.as_ref().map(|s| s.outputs.iter().map(|d| (d.label(), d.id.clone())).collect()).unwrap_or_default(),
        MicInput => env.audio.as_ref().map(|s| s.inputs.iter().map(|d| (d.label(), d.id.clone())).collect()).unwrap_or_default(),
        SoundPack => {
            let mut v = env.packs.clone();
            if v.is_empty() {
                v.push(("The theme's own".into(), String::new()));
            }
            if !cfg.audio.sound_pack.is_empty() && !v.iter().any(|p| p.1 == cfg.audio.sound_pack) {
                v.push((cfg.audio.sound_pack.clone(), cfg.audio.sound_pack.clone()));
            }
            v
        }
        _ => Vec::new(),
    }
}

/// The value a picker row holds now (to mark it).
pub fn current(cfg: &Config, env: &Env, b: Bind) -> String {
    match b {
        DownloadLimit => cfg.downloads.limit_mb.to_string(),
        DownloadsAtOnce => cfg.downloads.parallel().to_string(),
        Screens => crate::session::Screens::parse(&cfg.console.screens).config().to_owned(),
        MainScreen => cfg.console.main_screen.clone(),
        Scale => SCALES.iter().min_by(|a, b| (*a - cfg.ui.scale).abs().total_cmp(&(*b - cfg.ui.scale).abs())).map(|s| s.to_string()).unwrap_or_default(),
        DefaultRunner => cfg.runners.default.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
        Backdrop => cfg.console.theme.clone(),
        Compositor => cfg.console.compositor.clone(),
        SoundPack => cfg.audio.sound_pack.clone(),
        AudioOutput => env.audio.as_ref().and_then(|s| s.output.clone()).unwrap_or_default(),
        MicInput => env.audio.as_ref().and_then(|s| s.input.clone()).unwrap_or_default(),
        _ => String::new(),
    }
}

/// Sets a picker row to `value` (one of its `options`).
pub fn set(cfg: &mut Config, env: &Env, b: Bind, value: &str) -> Effect {
    match b {
        DownloadLimit => match value.parse::<u32>() {
            Ok(mb) => cfg.downloads.limit_mb = mb,
            Err(_) => return Effect::None,
        },
        DownloadsAtOnce => match value.parse::<u8>() {
            Ok(n) if (1..=hearth_core::config::DownloadsConfig::MAX_PARALLEL).contains(&n) => cfg.downloads.parallel = n,
            _ => return Effect::None,
        },
        Screens => {
            let s = crate::session::Screens::parse(value);
            if env.in_session {
                return Effect::TryScreens(s);
            }
            cfg.console.screens = s.config().to_owned();
        }
        MainScreen => {
            if env.in_session {
                return Effect::TryMainScreen(value.to_owned());
            }
            cfg.console.main_screen = value.to_owned();
        }
        Scale => match value.parse::<f32>() {
            Ok(v) if (0.5..=3.0).contains(&v) => cfg.ui.scale = v,
            _ => return Effect::None,
        },
        DefaultRunner => cfg.runners.default = Some(PathBuf::from(value)).filter(|p| !p.as_os_str().is_empty()),
        Backdrop => {
            cfg.console.theme = value.to_owned();
            return Effect::Theme;
        }
        Compositor => {
            if !COMPOSITORS.iter().any(|(k, _)| *k == value) {
                return Effect::None;
            }
            cfg.console.compositor = value.to_owned();
        }
        SoundPack => {
            if !options(cfg, env, b).iter().any(|o| o.1 == value) {
                return Effect::None;
            }
            cfg.audio.sound_pack = value.to_owned();
            return Effect::SaveAudio;
        }
        AudioOutput | MicInput => {
            let list = env.audio.as_ref().map(|s| if b == AudioOutput { &s.outputs } else { &s.inputs });
            if !list.is_some_and(|l| l.iter().any(|d| d.id == value)) {
                return Effect::None;
            }
            return Effect::Audio(if b == AudioOutput { super::super::audio::Do::Output(value.into()) } else { super::super::audio::Do::Input(value.into()) });
        }
        _ => return Effect::None,
    }
    Effect::Save
}

/// Left (-1) / right (+1) / A (0: flip or next) on a toggle, slider or
/// swatch row. None: the row does not adjust this way.
pub fn adjust(cfg: &mut Config, env: &Env, b: Bind, dir: i32) -> Option<Effect> {
    match b {
        Glow => {
            let on = glow_on(cfg, env);
            let want = match dir {
                0 => !on,
                d => d > 0,
            };
            if want == on {
                return Some(Effect::None);
            }
            cfg.runes.glow = Some(want);
            // Turning glow on with the strength at "off" would show nothing.
            if want && strength(cfg, env) == GlowStrength::Off {
                cfg.runes.glow_strength = GlowStrength::Warm.name().into();
            }
        }
        GlowStrength => {
            let all = GlowStrength::ALL;
            let at = all.iter().position(|x| *x == strength(cfg, env)).unwrap_or(2) as i32;
            let next = match dir {
                0 => (at + 1) % all.len() as i32,
                d => (at + d).clamp(0, all.len() as i32 - 1),
            };
            if next == at {
                return Some(Effect::None);
            }
            cfg.runes.glow_strength = all[next as usize].name().into();
            if all[next as usize] != hearth_theme::GlowStrength::Off {
                cfg.runes.glow = Some(true);
            }
        }
        GentleDisk => {
            let want = if dir == 0 { !cfg.downloads.gentle_disk } else { dir > 0 };
            if want == cfg.downloads.gentle_disk {
                return Some(Effect::None);
            }
            cfg.downloads.gentle_disk = want;
        }
        Flicker => {
            let on = flicker_on(cfg);
            let want = if dir == 0 { !on } else { dir > 0 };
            if want == on {
                return Some(Effect::None);
            }
            cfg.runes.flicker = Some(want);
        }
        StickSensitivity | TriggerPoint => {
            let (steps, v) = if b == StickSensitivity { (&STICK_STEPS, &mut cfg.controllers.stick_percent) } else { (&TRIGGER_STEPS, &mut cfg.controllers.trigger_percent) };
            let at = nearest(steps, *v) as i32;
            let next = match dir {
                0 => (at + 1) % steps.len() as i32,
                d => (at + d).clamp(0, steps.len() as i32 - 1),
            };
            if steps[next as usize].0 == *v {
                return Some(Effect::None);
            }
            *v = steps[next as usize].0;
            return Some(Effect::Controllers);
        }
        Ink => {
            let now = ink(cfg, env);
            let offered = inks(env);
            let at = offered.iter().position(|s| s.eq_ignore_ascii_case(&now)).map_or(-1, |i| i as i32);
            let n = offered.len() as i32;
            let next = match dir {
                0 => (at + 1).rem_euclid(n),
                d => (at + d).rem_euclid(n),
            };
            cfg.runes.ink = offered[next as usize].clone();
        }
        UiSounds | Music | EqOn => {
            let v = match b {
                UiSounds => &mut cfg.audio.ui_sounds,
                Music => &mut cfg.audio.music,
                _ => &mut cfg.audio.eq,
            };
            let want = if dir == 0 { !*v } else { dir > 0 };
            if want == *v {
                return Some(Effect::None);
            }
            *v = want;
            return Some(Effect::SaveAudio);
        }
        EqPreset => {
            use hearth_audio::eq::{PRESETS, preset_of};
            // The named presets (not "your own", which is where bands lead).
            let named = PRESETS.len() as i32 - 1;
            let at = PRESETS.iter().position(|p| p.0 == preset_of(&cfg.audio.eq_gains)).map_or(-1, |i| i as i32);
            let next = match (dir, at) {
                (_, a) if a >= named => if dir < 0 { named - 1 } else { 0 },
                (0, a) => (a + 1) % named,
                (d, a) => (a + d).clamp(0, named - 1),
            };
            let gains = PRESETS[next as usize].2;
            if gains == cfg.audio.eq_gains && cfg.audio.eq {
                return Some(Effect::None);
            }
            cfg.audio.eq_gains = gains;
            // Choosing a sound means hearing it.
            cfg.audio.eq = true;
            return Some(Effect::SaveAudio);
        }
        EqBand(i) => {
            let max = hearth_audio::eq::MAX_DB;
            let Some(g) = cfg.audio.eq_gains.get_mut(i as usize) else { return Some(Effect::None) };
            // A: back to 0 dB.
            let want = if dir == 0 { 0 } else { (*g as i32 + dir).clamp(-(max as i32), max as i32) as i8 };
            if want == *g && cfg.audio.eq {
                return Some(Effect::None);
            }
            *g = want;
            cfg.audio.eq = true;
            return Some(Effect::SaveAudio);
        }
        Volume | MicVolume => {
            use super::super::audio::Do;
            let s = env.audio.as_ref()?;
            let (v, muted) = if b == Volume { (s.volume?, s.muted) } else { (s.in_volume?, s.in_muted) };
            if dir == 0 {
                // A: mute or unmute the output (the input has no mute here).
                return Some(if b == Volume { Effect::Audio(Do::Mute(!muted)) } else { Effect::None });
            }
            let step = VOLUME_STEP as i32;
            let next = ((v as i32 + step / 2) / step * step + dir * step).clamp(0, 100) as u8;
            if next == v {
                return Some(Effect::None);
            }
            return Some(Effect::Audio(if b == Volume { Do::Volume(next) } else { Do::InputVolume(next) }));
        }
        MicMonitor => {
            let want = if dir == 0 { !env.mic_monitor } else { dir > 0 };
            if want == env.mic_monitor {
                return Some(Effect::None);
            }
            return Some(Effect::Audio(super::super::audio::Do::Monitor(want)));
        }
        _ => return None,
    }
    Some(Effect::Save)
}

/// The Y button / pill: glow on or off.
pub fn toggle_glow(cfg: &mut Config, env: &Env) -> Effect {
    adjust(cfg, env, Glow, 0).unwrap_or(Effect::None)
}

// ---------------------------------------------------------------------------
// Screen state.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Circle,
    Book,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trans {
    /// The book opens (from the circle).
    Open,
    /// Back to the circle.
    Close,
    /// LB/RB or the rail: the page contents cross-fade.
    Turn,
}

/// A question on a small parchment card (A confirms, B cancels).
#[derive(Debug, Clone)]
pub struct Confirm {
    pub title: String,
    pub body: String,
    pub yes: String,
    pub then: Message,
}

/// Where a mouse click landed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Stone(usize),
    Hub,
    Row(usize),
    Rail(usize),
    Option(usize),
    BackButton,
    GlowPill,
    ConfirmYes,
    ConfirmNo,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Click(Hit),
}

/// Cached pictures, keyed by what they show (colour, size in pixels).
#[derive(Default)]
pub struct Sprites {
    pub map: HashMap<String, (iced::widget::image::Handle, f32)>,
}

impl Sprites {
    /// The cached sprite for `key`, made by `make` the first time. The
    /// extra number is the sprite's padding/half size in pixels.
    pub fn get(&mut self, key: String, make: impl FnOnce() -> (art::Sprite, f32)) -> (iced::widget::image::Handle, f32) {
        if self.map.len() > 400 {
            // Old sizes and colours after resizes and theme edits.
            self.map.clear();
        }
        self.map
            .entry(key)
            .or_insert_with(|| {
                let (s, extra) = make();
                (iced::widget::image::Handle::from_rgba(s.width, s.height, s.rgba), extra)
            })
            .clone()
    }
}

pub struct Runes {
    pub view: View,
    /// The focused rune (circle) / the open page (book).
    pub focus: usize,
    /// The focused row on the page.
    pub row: usize,
    /// Focus is on the rune rail (book).
    pub rail: bool,
    /// A picker page is open for this row: (row, focused option).
    pub picker: Option<(usize, usize)>,
    pub confirm: Option<Confirm>,
    /// Start of the breathing/ember clock.
    pub born: Instant,
    pub trans: Option<(Trans, Instant)>,
    /// A short note under the rows ("Saved", why something did not work).
    pub note: Option<String>,
    /// The live controller test is open on the Controllers page.
    pub test: bool,
    /// A page inside the page is open (Audio → Equalizer / Microphone).
    pub sub: Option<Sub>,
    /// A row was just pressed: (page, row, when) — a short flash.
    pub pressed: Option<(usize, usize, Instant)>,
    /// When a row's value last changed: (page, row, when) — toggles slide.
    pub changed: Option<(usize, usize, Instant)>,
    /// When the note was set (a "Saved" note fades after a moment).
    pub note_at: Option<Instant>,
    /// When focus last moved on the circle (the stone pops).
    pub moved: Option<Instant>,
    /// The config as it was before the input being handled: a change that
    /// cannot be saved goes back to it, so no row shows an unsaved value.
    pub before: Option<Config>,
    /// Direction of the last page turn (-1 back, 1 forward): the page
    /// slides in from that side.
    pub turn_dir: i8,
    pub sprites: RefCell<Sprites>,
}

impl Runes {
    pub fn new() -> Runes {
        Runes {
            view: View::Circle,
            focus: 0,
            row: 0,
            rail: false,
            picker: None,
            confirm: None,
            born: Instant::now(),
            trans: Some((Trans::Close, Instant::now())),
            note: None,
            test: false,
            sub: None,
            pressed: None,
            changed: None,
            note_at: None,
            moved: None,
            before: None,
            turn_dir: 1,
            sprites: RefCell::new(Sprites::default()),
        }
    }

    /// Progress 0..1 of the running transition (None: none running).
    pub fn progress(&self, reduce: bool) -> Option<(Trans, f32)> {
        let (t, at) = self.trans?;
        let len = transition_len(t, reduce);
        let p = at.elapsed().as_secs_f32() / len.as_secs_f32();
        (p < 1.0).then_some((t, p))
    }
}

impl Default for Runes {
    fn default() -> Self {
        Runes::new()
    }
}

/// 450 ms (page turns 250 ms); 150 ms when motion is reduced.
pub fn transition_len(t: Trans, reduce: bool) -> Duration {
    if reduce {
        return Duration::from_millis(150);
    }
    match t {
        Trans::Turn => Duration::from_millis(250),
        _ => Duration::from_millis(450),
    }
}

/// Where focus lands on a page: its first row that is built (a stub
/// would greet you with "not yet").
pub fn first_working_row(page: usize) -> usize {
    RUNES.get(page).and_then(|r| r.rows.iter().position(|d| !matches!(d.bind, Bind::Todo(_)))).unwrap_or(0)
}

/// The furthest a resting stick may sit from the middle to be taken as its
/// centre (25 % of full tilt); further means the stick is being held.
pub const CENTRE_LIMIT: i16 = 8192;

pub fn centre_ok((x, y): (i16, i16)) -> bool {
    x.unsigned_abs() <= CENTRE_LIMIT as u16 && y.unsigned_abs() <= CENTRE_LIMIT as u16
}

/// Moves `i` by `d` around a ring of `n`.
pub fn ring_step(i: usize, n: usize, d: i32) -> usize {
    if n == 0 {
        return 0;
    }
    (i as i32 + d).rem_euclid(n as i32) as usize
}

/// What Hearth knows right now, for the rows.
pub fn env(app: &App) -> Env {
    let t = &app.theme.theme.runes;
    let c = app.console.as_ref();
    let themes = std::fs::read_dir(app.ctx.paths.data_dir.join("themes"))
        .map(|d| {
            let mut v: Vec<String> = d.flatten().filter(|e| e.path().join(hearth_theme::FILE).is_file()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            v.sort();
            v
        })
        .unwrap_or_default();
    let desktop = crate::session::desktops().into_iter().find(|d| d.id == app.ctx.config.console.desktop_session && d.switchable()).map(|d| d.name);
    Env {
        in_session: crate::session::in_session(),
        screens: app.session_screens.clone(),
        pads: c.map(|c| c.pads.iter().map(|p| p.1.clone()).collect()).unwrap_or_default(),
        pad_note: c.and_then(|c| c.pad_note.clone()),
        steam: super::super::steam::account_name(&app.steam),
        epic: super::super::epic::account_name(&app.epic),
        themes,
        login_entry: std::path::Path::new("/usr/local/share/wayland-sessions/hearth.desktop").is_file(),
        theme_glow: t.glow,
        theme_strength: Some(t.glow_strength),
        theme_ink: t.page.ink_accent.hex(),
        theme_inks: t.page.inks.iter().map(|c| c.hex()).collect(),
        desktop,
        audio: app.audio.status.clone(),
        packs: app.audio.packs.clone(),
        theme_pack: app.theme.theme.sounds.pack_name.clone(),
        mic_monitor: app.audio.monitor,
    }
}

/// Motion is reduced: the console setting, or glow off (spec).
pub fn reduce_motion(app: &App) -> bool {
    app.ctx.config.console.reduce_motion || !glow_on(&app.ctx.config, &env_light(app))
}

/// The theme part of `Env` only (cheap; for every frame).
pub fn env_light(app: &App) -> Env {
    let t = &app.theme.theme.runes;
    Env { theme_glow: t.glow, theme_strength: Some(t.glow_strength), ..Env::default() }
}

/// Needs frames: a transition runs, or the glow breathes / embers rise.
pub fn animating(app: &App, r: &Runes) -> bool {
    let reduce = reduce_motion(app);
    let recent = |t: Option<Instant>, ms: u64| t.is_some_and(|t| t.elapsed() < Duration::from_millis(ms));
    r.progress(reduce).is_some()
        || !reduce
        || recent(r.pressed.map(|p| p.2), PRESS_MS)
        || recent(r.changed.map(|c| c.2), SLIDE_MS)
        || recent(r.note_at, SAVED_MS + 400)
        || recent(r.moved, POP_MS)
        || r.sub == Some(Sub::Mic)
}

/// The focus pop on the circle.
pub const POP_MS: u64 = 220;

/// The press flash, the toggle slide, and how long "Saved" stays.
pub const PRESS_MS: u64 = 160;
pub const SLIDE_MS: u64 = 180;
pub const SAVED_MS: u64 = 1600;

/// Opens Settings (quick menu, View/Select button, F10).
pub fn open(app: &mut App) -> Task<Message> {
    let Some(c) = app.console.as_mut() else { return Task::none() };
    let mut r = c.runes.take().unwrap_or_default();
    r.view = View::Circle;
    r.picker = None;
    r.confirm = None;
    r.rail = false;
    r.trans = Some((Trans::Close, Instant::now()));
    c.runes = Some(r);
    c.focus = Focus::Settings;
    // The screens list, for "Console shows on".
    if crate::session::in_session() {
        return Task::perform(async { tokio::task::spawn_blocking(crate::session::screen_names).await.unwrap_or_default() }, |n| Message::Console(ConsoleMsg::ScreenNames(n)));
    }
    Task::none()
}

/// Leaves the controller test (stops the stick reports) and a sub-page
/// (the microphone test stops listening).
fn end_test(app: &mut App) {
    hearth_input::report_axes(false);
    close_sub(app);
    with(app, |r| r.test = false);
}

/// Opens a sub-page of the Audio page.
fn open_sub(app: &mut App, sub: Sub) -> Task<Message> {
    with(app, |r| {
        r.sub = Some(sub);
        r.row = 0;
        r.picker = None;
        r.note = None;
        r.trans = Some((Trans::Turn, Instant::now()));
        r.turn_dir = 1;
    });
    if sub == Sub::Mic {
        super::super::audio::mic_test(app, true);
    }
    super::super::audio::refresh(app)
}

/// Back from a sub-page to the row that opened it.
fn close_sub(app: &mut App) {
    let Some(sub) = app.console.as_ref().and_then(|c| c.runes.as_ref()).and_then(|r| r.sub) else { return };
    if sub == Sub::Mic {
        super::super::audio::mic_test(app, false);
    }
    with(app, |r| {
        r.sub = None;
        r.picker = None;
        r.row = RUNES[r.focus].rows.iter().position(|d| d.bind == sub.opener()).unwrap_or(0);
        r.turn_dir = -1;
        r.trans = Some((Trans::Turn, Instant::now()));
    });
}

/// A note under the rows (why a change did not happen).
pub fn note(app: &mut App, why: String) {
    with(app, |r| {
        r.note = Some(why);
        r.note_at = None;
    });
}

fn close(app: &mut App) {
    end_test(app);
    if let Some(c) = app.console.as_mut() {
        c.focus = Focus::Tiles;
    }
}

fn with<R>(app: &mut App, f: impl FnOnce(&mut Runes) -> R) -> Option<R> {
    app.console.as_mut().and_then(|c| c.runes.as_mut()).map(f)
}

/// Runs an effect of a row change: save, reload the theme, or hand a
/// screens choice to the login session's trial.
fn apply(app: &mut App, e: Effect) -> Task<Message> {
    let saved = |app: &mut App| {
        let before = app.console.as_ref().and_then(|c| c.runes.as_ref()).and_then(|r| r.before.clone());
        let path = app.ctx.paths.config_file();
        let note = save_or_restore(&mut app.ctx.config, before, &path);
        super::apply_calibration(&app.ctx.config);
        app.dl_limit.set_mb(app.ctx.config.downloads.limit_mb);
        note
    };
    match e {
        Effect::None => Task::none(),
        Effect::Save => {
            let note = saved(app);
            mark_changed(app, note);
            Task::none()
        }
        Effect::SaveAudio => {
            let note = saved(app);
            mark_changed(app, note);
            super::super::audio::sync(app)
        }
        Effect::Audio(d) => {
            with(app, |r| r.changed = Some((r.focus, r.row, Instant::now())));
            super::super::audio::run(app, d)
        }
        Effect::Controllers => {
            // saved() also hands the calibration to the input thread.
            let note = saved(app);
            mark_changed(app, note);
            Task::none()
        }
        Effect::Theme => {
            let note = saved(app);
            with(app, |r| r.note = note);
            Task::done(Message::ThemeChanged)
        }
        Effect::TryScreens(s) => {
            with(app, |r| r.note = Some("Trying the new screens. Keep them from the quick menu (Screens) within 15 s".into()));
            Task::done(Message::Console(ConsoleMsg::SetScreens(s)))
        }
        Effect::TryMainScreen(n) => {
            with(app, |r| r.note = Some("Trying the new screens. Keep them from the quick menu (Screens) within 15 s".into()));
            Task::done(Message::Console(ConsoleMsg::SetMainScreen(n)))
        }
        Effect::AskQuit => {
            let in_session = crate::session::in_session();
            with(app, |r| {
                r.confirm = Some(Confirm {
                    title: if in_session { "Log out?".into() } else { "Quit Hearth?".into() },
                    body: if in_session { "The fire goes out and you are back at the login screen.".into() } else { "The fire goes out. Downloads stop.".into() },
                    yes: if in_session { "Log out".into() } else { "Quit".into() },
                    then: Message::Exit,
                })
            });
            Task::none()
        }
        Effect::AskDesktop => {
            let env = env(app);
            let then = match (env.in_session, &app.ctx.config.console.desktop_session) {
                (true, d) if env.desktop.is_some() => Message::Console(ConsoleMsg::SwitchDesktop(d.clone())),
                (true, _) => Message::Console(ConsoleMsg::SessionAsk(super::SessionAsk::ChooseDesktop)),
                (false, _) => Message::Console(ConsoleMsg::ToDesktop),
            };
            let title = match (&env.desktop, env.in_session) {
                (Some(d), true) => format!("Switch to {d}?"),
                (None, true) => "Choose a desktop?".into(),
                (_, false) => "Open the Desktop window?".into(),
            };
            with(app, |r| r.confirm = Some(Confirm { title, body: "Console mode closes. Your games keep running.".into(), yes: "Go".into(), then }));
            Task::none()
        }
    }
}

/// After a save: "Saved" for a moment (or why it failed, which stays), and
/// the changed row animates.
fn mark_changed(app: &mut App, failed: Option<String>) {
    with(app, |r| {
        r.changed = Some((r.focus, r.row, Instant::now()));
        match failed {
            Some(why) => {
                r.note = Some(why);
                r.note_at = None;
            }
            None => {
                r.note = Some("Saved".into());
                r.note_at = Some(Instant::now());
            }
        }
    });
}

/// Saves `cfg` to `path`; when that fails, puts back the config from before
/// the change (so what rows show is what config.toml holds) and says why.
pub fn save_or_restore(cfg: &mut Config, before: Option<Config>, path: &std::path::Path) -> Option<String> {
    match cfg.save(path) {
        Ok(()) => None,
        Err(e) => {
            if let Some(b) = before {
                *cfg = b;
            }
            Some(format!("Not saved, nothing changed: {e}"))
        }
    }
}

/// Takes a resting stick position as the left stick's centre. Ok: the note
/// to show once it is saved; Err: why nothing changed.
pub fn centre_from(cfg: &mut Config, xy: Option<(i16, i16)>, pad: Option<&str>) -> Result<String, String> {
    match xy {
        None => Err("Move a stick once so Hearth can see it, then press again".into()),
        Some((x, y)) if !centre_ok((x, y)) => Err(format!("Let go of the stick first: it is {} % off centre", x.unsigned_abs().max(y.unsigned_abs()) as u32 * 100 / 32767)),
        Some((x, y)) => {
            cfg.controllers.left_center = [x, y];
            Ok(match pad {
                Some(name) => format!("Centre set from {name}: {x}, {y}"),
                None => format!("Centre set to {x}, {y}"),
            })
        }
    }
}

/// The note after a calibration change: the success text only when the
/// save worked (a failed save was rolled back and says so).
pub fn note_after_save(failed: Option<String>, success: String) -> String {
    failed.unwrap_or(success)
}

/// Saves a calibration change and shows the truth about it.
fn commit_controllers(app: &mut App, success: String) -> Task<Message> {
    let before = app.console.as_ref().and_then(|c| c.runes.as_ref()).and_then(|r| r.before.clone());
    let path = app.ctx.paths.config_file();
    let failed = save_or_restore(&mut app.ctx.config, before, &path);
    super::apply_calibration(&app.ctx.config);
    let ok = failed.is_none();
    let note = note_after_save(failed, success);
    with(app, |r| {
        r.note = Some(note);
        r.note_at = if ok { Some(Instant::now()) } else { None };
    });
    Task::none()
}

/// Remembers the config before an input is handled (see `Runes::before`).
fn snapshot(app: &mut App) {
    let cfg = app.ctx.config.clone();
    with(app, |r| r.before = Some(cfg));
}

fn toggle_glow_now(app: &mut App) -> Task<Message> {
    let env = env_light(app);
    let e = toggle_glow(&mut app.ctx.config, &env);
    apply(app, e)
}

fn turn_to(app: &mut App, page: usize) {
    end_test(app);
    with(app, |r| {
        if r.focus != page {
            r.turn_dir = if page == ring_step(r.focus, RUNES.len(), -1) || (page < r.focus && page != ring_step(r.focus, RUNES.len(), 1)) { -1 } else { 1 };
            r.focus = page;
            r.row = first_working_row(page);
            r.picker = None;
            r.trans = Some((Trans::Turn, Instant::now()));
        }
    });
}

/// A / click on a row.
fn activate(app: &mut App, row: usize) -> Task<Message> {
    let Some(page) = app.console.as_ref().and_then(|c| c.runes.as_ref()).map(|r| r.focus) else { return Task::none() };
    with(app, |r| r.pressed = Some((page, row, Instant::now())));
    let sub = app.console.as_ref().and_then(|c| c.runes.as_ref()).and_then(|r| r.sub);
    let Some(def) = rows_of(page, sub).get(row).copied() else { return Task::none() };
    let env = env(app);
    if let Some(e) = adjust(&mut app.ctx.config, &env, def.bind, 0) {
        return apply(app, e);
    }
    match def.bind {
        Quit => apply(app, Effect::AskQuit),
        PadTest => {
            hearth_input::report_axes(true);
            with(app, |r| {
                r.test = true;
                r.note = None;
            });
            Task::none()
        }
        ReturnToDesktop => apply(app, Effect::AskDesktop),
        Equalizer => open_sub(app, Sub::Eq),
        Microphone => open_sub(app, Sub::Mic),
        SpeakerTest => apply(app, Effect::Audio(super::super::audio::Do::TestSpeakers)),
        b if !options(&app.ctx.config, &env, b).is_empty() => {
            let opts = options(&app.ctx.config, &env, b);
            let now = current(&app.ctx.config, &env, b);
            let at = opts.iter().position(|o| o.1 == now).unwrap_or(0);
            with(app, |r| r.picker = Some((row, at)));
            Task::none()
        }
        Todo(k) => {
            super::super::audio::play(app, hearth_audio::Sfx::Error);
            with(app, |r| r.note = Some(format!("Not built yet (TODO(settings): {k})")));
            Task::none()
        }
        AudioOutput | MicInput => {
            let why = match &env.audio {
                None => "Still listening for sound devices".to_owned(),
                Some(s) => no_sound(s),
            };
            note(app, why);
            Task::none()
        }
        Steam | Epic | ScanFolders | InstallTo => {
            with(app, |r| r.note = Some("Change this in Desktop mode for now".into()));
            Task::none()
        }
        _ => Task::none(),
    }
}

fn pick(app: &mut App, row: usize, at: usize) -> Task<Message> {
    let Some(page) = app.console.as_ref().and_then(|c| c.runes.as_ref()).map(|r| r.focus) else { return Task::none() };
    let sub = app.console.as_ref().and_then(|c| c.runes.as_ref()).and_then(|r| r.sub);
    let Some(def) = rows_of(page, sub).get(row).copied() else { return Task::none() };
    let env = env(app);
    let Some((_, value)) = options(&app.ctx.config, &env, def.bind).into_iter().nth(at) else { return Task::none() };
    let e = set(&mut app.ctx.config, &env, def.bind, &value);
    with(app, |r| r.picker = None);
    apply(app, e)
}

/// Controller / keyboard input while Settings is open.
pub fn act(app: &mut App, a: Action) -> Task<Message> {
    snapshot(app);
    let Some(r) = app.console.as_ref().and_then(|c| c.runes.as_ref()) else { return Task::none() };
    if r.confirm.is_some() {
        return match a {
            Action::Confirm => {
                let then = with(app, |r| r.confirm.take().map(|c| c.then)).flatten();
                then.map_or_else(Task::none, Task::done)
            }
            Action::Back => {
                with(app, |r| r.confirm = None);
                Task::none()
            }
            _ => Task::none(),
        };
    }
    if a == Action::Library {
        // Y / Triangle: glow on or off, anywhere in Settings.
        return toggle_glow_now(app);
    }
    let (view, focus, row, rail, picker, sub) = (r.view, r.focus, r.row, r.rail, r.picker, r.sub);
    let rows = rows_of(focus, sub);
    let n_rows = rows.len();
    match view {
        View::Circle => match a {
            Action::Left | Action::Up | Action::PageLeft => {
                with(app, |r| {
                    r.focus = ring_step(focus, RUNES.len(), -1);
                    r.moved = Some(Instant::now());
                });
            }
            Action::Right | Action::Down | Action::PageRight => {
                with(app, |r| {
                    r.focus = ring_step(focus, RUNES.len(), 1);
                    r.moved = Some(Instant::now());
                });
            }
            Action::Confirm => {
                with(app, |r| {
                    r.view = View::Book;
                    r.row = first_working_row(r.focus);
                    r.rail = false;
                    r.note = None;
                    r.trans = Some((Trans::Open, Instant::now()));
                });
            }
            Action::Back => close(app),
            _ => {}
        },
        View::Book if app.console.as_ref().and_then(|c| c.runes.as_ref()).is_some_and(|r| r.test) => match a {
            Action::Back => end_test(app),
            Action::Confirm => {
                // The left stick's rest position becomes its centre, from the
                // pad that pressed last (else the first one seen), named.
                let (xy, name) = app
                    .console
                    .as_ref()
                    .map(|c| {
                        let ax = c.last_pad.and_then(|p| c.axes.iter().find(|a| a.0 == p)).or(c.axes.first());
                        let name = ax.and_then(|a| c.pads.iter().find(|p| p.0 == a.0)).map(|p| p.1.clone());
                        (ax.map(|a| a.1), name)
                    })
                    .unwrap_or((None, None));
                match centre_from(&mut app.ctx.config, xy, name.as_deref()) {
                    Ok(success) => return commit_controllers(app, success),
                    Err(why) => {
                        with(app, |r| {
                            r.note = Some(why);
                            r.note_at = None;
                        });
                    }
                }
            }
            Action::Manage => {
                app.ctx.config.controllers.left_center = [0, 0];
                return commit_controllers(app, "Centre reset".into());
            }
            _ => {}
        },
        View::Book => {
            if let Some((prow, at)) = picker {
                let bind = rows.get(prow).map(|d| d.bind);
                let opts = bind.map(|b| options(&app.ctx.config, &env(app), b)).unwrap_or_default();
                let n = opts.len();
                let moved_to = match a {
                    Action::Up => Some(at.saturating_sub(1)),
                    Action::Down => Some((at + 1).min(n.saturating_sub(1))),
                    _ => None,
                };
                if let Some(to) = moved_to {
                    with(app, |r| r.picker = Some((prow, to)));
                    // Choosing a sound pack: hear each one.
                    if bind == Some(SoundPack)
                        && to != at
                        && let Some(o) = opts.get(to)
                    {
                        super::super::audio::preview_pack(app, &o.1);
                    }
                    return Task::none();
                }
                match a {
                    Action::Confirm => return pick(app, prow, at),
                    Action::Back | Action::Left => {
                        with(app, |r| r.picker = None);
                    }
                    _ => {}
                }
                return Task::none();
            }
            match a {
                Action::PageLeft => turn_to(app, ring_step(focus, RUNES.len(), -1)),
                Action::PageRight => turn_to(app, ring_step(focus, RUNES.len(), 1)),
                Action::Back if sub.is_some() => close_sub(app),
                Action::Back => {
                    end_test(app);
                    with(app, |r| {
                        r.view = View::Circle;
                        r.rail = false;
                        r.note = None;
                        r.trans = Some((Trans::Close, Instant::now()));
                    });
                }
                _ if rail => match a {
                    Action::Up => turn_to(app, ring_step(focus, RUNES.len(), -1)),
                    Action::Down => turn_to(app, ring_step(focus, RUNES.len(), 1)),
                    Action::Right | Action::Confirm => {
                        with(app, |r| r.rail = false);
                    }
                    _ => {}
                },
                Action::Up => {
                    with(app, |r| r.row = row.saturating_sub(1));
                }
                Action::Down => {
                    with(app, |r| r.row = (row + 1).min(n_rows.saturating_sub(1)));
                }
                Action::Left | Action::Right => {
                    let dir = if a == Action::Left { -1 } else { 1 };
                    let bind = rows[row.min(n_rows - 1)].bind;
                    let env = env(app);
                    match adjust(&mut app.ctx.config, &env, bind, dir) {
                        Some(e) => return apply(app, e),
                        None if a == Action::Left => {
                            with(app, |r| r.rail = true);
                        }
                        None => {}
                    }
                }
                Action::Confirm => return activate(app, row),
                _ => {}
            }
        }
    }
    Task::none()
}

/// Mouse clicks on the canvas.
pub fn update(app: &mut App, m: Msg) -> Task<Message> {
    snapshot(app);
    let Msg::Click(hit) = m;
    let Some(r) = app.console.as_ref().and_then(|c| c.runes.as_ref()) else { return Task::none() };
    let (focus, picker, confirm) = (r.focus, r.picker, r.confirm.is_some());
    match hit {
        Hit::ConfirmYes => act(app, Action::Confirm),
        Hit::ConfirmNo => act(app, Action::Back),
        _ if confirm => Task::none(),
        Hit::GlowPill => toggle_glow_now(app),
        Hit::Stone(i) if i == focus => act(app, Action::Confirm),
        Hit::Stone(i) => {
            with(app, |r| {
                r.focus = i;
                r.moved = Some(Instant::now());
            });
            Task::none()
        }
        Hit::Hub => act(app, Action::Confirm),
        Hit::BackButton => act(app, Action::Back),
        Hit::Rail(i) => {
            turn_to(app, i);
            with(app, |r| r.rail = false);
            Task::none()
        }
        Hit::Row(i) => {
            with(app, |r| {
                r.row = i;
                r.rail = false;
            });
            activate(app, i)
        }
        Hit::Option(i) => match picker {
            Some((row, _)) => pick(app, row, i),
            None => Task::none(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env() -> Env {
        let dev = |id: &str, d: &str| hearth_audio::Device { id: id.into(), description: d.into(), dsp: None, input: id.ends_with(".rec") };
        Env {
            theme_glow: true,
            theme_strength: Some(GlowStrength::Warm),
            theme_ink: "#8a4316".into(),
            // A sound server like the owner's (PipeWire, three outputs, a mic).
            audio: Some(hearth_audio::Status {
                kind: hearth_audio::Kind::PipeWire,
                outputs: vec![dev("pcm0.play", "NVIDIA (0x0084) (HDMI/DP 8ch)"), dev("pcm1.play", "Realtek ALC255 (Internal Analog)"), dev("pcm2.play", "Realtek ALC255 (Front Analog Headphones)")],
                output: Some("pcm1.play".into()),
                volume: Some(65),
                muted: false,
                inputs: vec![dev("pcm1.rec", "Realtek ALC255 (Internal Analog)")],
                input: Some("pcm1.rec".into()),
                in_volume: Some(80),
                in_muted: false,
            }),
            packs: vec![("The theme's own · Embers".into(), String::new()), ("Embers (Hearth)".into(), "default".into()), ("Frost (Winter Ice)".into(), "winter-ice".into())],
            theme_pack: "Embers".into(),
            ..Env::default()
        }
    }

    /// Every row a page can show: the runes' and the sub-pages'.
    fn all_rows() -> Vec<(&'static str, RowDef)> {
        let mut v: Vec<(&'static str, RowDef)> = RUNES.iter().flat_map(|r| r.rows.iter().map(move |d| (r.name, *d))).collect();
        v.extend(EQ_ROWS.iter().map(|d| ("Audio · Equalizer", *d)));
        v.extend(MIC_ROWS.iter().map(|d| ("Audio · Microphone", *d)));
        v
    }

    #[test]
    fn ten_runes_with_valid_glyphs() {
        assert_eq!(RUNES.len(), 10);
        for (rune, g) in RUNES.iter().zip(GLYPHS.iter()) {
            assert!(!g.is_empty(), "{} glyph parses", rune.name);
            assert!(!rune.rows.is_empty() && rune.rows.len() <= 7, "{} rows fit the page", rune.name);
        }
        assert_eq!(RUNES[0].name, "Display");
        assert_eq!(RUNES[7].name, "Rice");
    }

    /// A built row draws as the control its kind promises.
    #[test]
    fn rows_draw_as_their_kind() {
        let env = env();
        let cfg = Config::default();
        for rune in &RUNES {
            for def in rune.rows {
                let ok = matches!(
                    (def.kind, shown(&cfg, &env, def.bind)),
                    (_, Shown::Todo(_))
                        | (Kind::Toggle, Shown::Toggle(_))
                        | (Kind::Slider, Shown::Slider { .. })
                        | (Kind::Swatches, Shown::Swatches { .. })
                        | (Kind::Value, Shown::Value(_) | Shown::Info(_) | Shown::Action(_))
                );
                assert!(ok, "{} / {}: kind {:?} but shows {:?}", rune.name, def.label, def.kind, shown(&cfg, &env, def.bind));
            }
        }
    }

    // ----- Must not break: the rows tell the truth -------------------------

    /// The config fields a row may change (all others must stay as they were).
    fn owned(cfg: &mut Config, b: Bind, from: &Config) {
        match b {
            Screens => cfg.console.screens = from.console.screens.clone(),
            MainScreen => cfg.console.main_screen = from.console.main_screen.clone(),
            Scale => cfg.ui.scale = from.ui.scale,
            DefaultRunner => cfg.runners.default = from.runners.default.clone(),
            Backdrop => cfg.console.theme = from.console.theme.clone(),
            Compositor => cfg.console.compositor = from.console.compositor.clone(),
            // Glow on brings a visible strength back; a strength above "off"
            // turns glow on: the pair is one setting.
            Glow | GlowStrength => {
                cfg.runes.glow = from.runes.glow;
                cfg.runes.glow_strength = from.runes.glow_strength.clone();
            }
            Flicker => cfg.runes.flicker = from.runes.flicker,
            Ink => cfg.runes.ink = from.runes.ink.clone(),
            UiSounds => cfg.audio.ui_sounds = from.audio.ui_sounds,
            Music => cfg.audio.music = from.audio.music,
            SoundPack => cfg.audio.sound_pack = from.audio.sound_pack.clone(),
            // A preset or a band turns the equalizer on: one setting.
            EqOn | EqPreset | EqBand(_) => {
                cfg.audio.eq = from.audio.eq;
                cfg.audio.eq_gains = from.audio.eq_gains;
            }
            StickSensitivity => cfg.controllers.stick_percent = from.controllers.stick_percent,
            TriggerPoint => cfg.controllers.trigger_percent = from.controllers.trigger_percent,
            DownloadLimit => cfg.downloads.limit_mb = from.downloads.limit_mb,
            DownloadsAtOnce => cfg.downloads.parallel = from.downloads.parallel,
            GentleDisk => cfg.downloads.gentle_disk = from.downloads.gentle_disk,
            _ => {}
        }
    }

    /// A config where every field a row reads differs from the default, with
    /// the answer each row must show for it.
    fn touched() -> (Config, Vec<(Bind, Shown)>) {
        let mut c = Config::default();
        c.console.screens = "extend".into();
        c.console.main_screen = "HDMI-A-1".into();
        c.ui.scale = 1.25;
        c.runners.default = Some(PathBuf::from("/opt/runners/wine-ge"));
        c.console.theme = "winter-ice".into();
        c.console.compositor = "cage".into();
        // Glow on but flicker off: a row reading the other key cannot hide.
        c.runes.glow = Some(true);
        c.runes.glow_strength = "blaze".into();
        c.runes.flicker = Some(false);
        c.runes.ink = INKS[2].into();
        c.controllers.stick_percent = 40;
        c.controllers.trigger_percent = 80;
        c.audio.ui_sounds = false;
        c.audio.music = false;
        c.audio.sound_pack = "winter-ice".into();
        c.audio.eq = true;
        c.audio.eq_gains = [6, 3, 0, 0, 0];
        c.downloads.limit_mb = 5;
        c.downloads.parallel = 4;
        c.downloads.gentle_disk = false;
        let answers = vec![
            (DownloadLimit, Shown::Value("5 MB/s".into())),
            (DownloadsAtOnce, Shown::Value("4".into())),
            (GentleDisk, Shown::Toggle(false)),
            (UiSounds, Shown::Toggle(false)),
            (Music, Shown::Toggle(false)),
            (SoundPack, Shown::Value("Frost (Winter Ice)".into())),
            (EqOn, Shown::Toggle(true)),
            (Equalizer, Shown::Value("Bass boost".into())),
            (EqPreset, Shown::Slider { at: 2, of: 7, label: "Bass boost".into() }),
            (EqBand(0), Shown::Slider { at: 18, of: 25, label: "+6 dB".into() }),
            (EqBand(2), Shown::Slider { at: 12, of: 25, label: "0 dB".into() }),
            (Screens, Shown::Value("Console on the main screen, others beside it".into())),
            (MainScreen, Shown::Value("HDMI-A-1".into())),
            (Scale, Shown::Value("125 %".into())),
            (DefaultRunner, Shown::Value("wine-ge".into())),
            (Backdrop, Shown::Value("winter-ice".into())),
            (Compositor, Shown::Value("Cage".into())),
            (Glow, Shown::Toggle(true)),
            (GlowStrength, Shown::Slider { at: 3, of: 4, label: "Blaze".into() }),
            (Flicker, Shown::Toggle(false)),
            (Ink, Shown::Swatches { colors: INKS.iter().map(|s| s.to_string()).collect(), at: Some(2) }),
            (StickSensitivity, Shown::Slider { at: 4, of: 5, label: "Very high".into() }),
            (TriggerPoint, Shown::Slider { at: 4, of: 5, label: "Very firm".into() }),
        ];
        (c, answers)
    }

    fn saved_and_loaded(cfg: &Config, dir: &std::path::Path, n: usize) -> Config {
        let file = dir.join(format!("c{n}.toml"));
        cfg.save(&file).expect("save");
        Config::load(&file).expect("load")
    }

    /// Must not break (100x stage 5): every Settings row shows exactly what
    /// config.toml holds, saves exactly what it shows, and changes nothing but
    /// its own setting. Every row, every action it offers (each picker choice,
    /// left/right/A), from the default config and from a config where every
    /// field differs. Bounded: two start configs, all rows and actions.
    #[test]
    fn must_not_break_rows_tell_the_truth() {
        let env = env();
        let dir = std::env::temp_dir().join(format!("hearth-runes-mnb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (touched_cfg, answers) = touched();
        // 1. Each row reads its own key: known answers on the touched config.
        for (b, want) in &answers {
            assert_eq!(&shown(&touched_cfg, &env, *b), want, "{b:?} reads the wrong setting");
        }
        let mut checked = 0usize;
        let mut n = 0usize;
        for start in [Config::default(), touched_cfg.clone()] {
            for (name, def) in all_rows() {
                let rune = Rune { name, summary: "", flavor: "", path: "", rows: &[] };
                {
                    let b = def.bind;
                    // Every action the row offers.
                    type Act = Box<dyn Fn(&mut Config) -> Option<Effect>>;
                    let mut actions: Vec<(Option<String>, Act)> = Vec::new();
                    for (_, v) in options(&start, &env, b) {
                        let chosen = v.clone();
                        actions.push((Some(chosen), Box::new(move |c: &mut Config| Some(set(c, &env_static(), b, &v)))));
                    }
                    for dir_ in [-1, 0, 1] {
                        actions.push((None, Box::new(move |c: &mut Config| adjust(c, &env_static(), b, dir_))));
                    }
                    for (chosen, act) in &actions {
                        let mut cfg = start.clone();
                        let effect = act(&mut cfg);
                        // 2. Nothing but the row's own setting changed.
                        let (mut a, mut z) = (start.clone(), cfg.clone());
                        owned(&mut a, b, &Config::default());
                        owned(&mut z, b, &Config::default());
                        assert_eq!(a, z, "{} / {}: changed another setting", rune.name, def.label);
                        // 3. Stubs and refused changes leave the config alone.
                        if matches!(b, Todo(_)) {
                            assert!(matches!(effect, None | Some(Effect::None)), "{} / {}: a stub claims a change ({effect:?})", rune.name, def.label);
                        }
                        if matches!(b, Todo(_)) || matches!(effect, None | Some(Effect::None)) {
                            assert_eq!(cfg, start, "{} / {}: a no-op changed the config", rune.name, def.label);
                        }
                        // 4. What the row shows is what config.toml holds after a
                        //    real save and load.
                        n += 1;
                        let back = saved_and_loaded(&cfg, &dir, n);
                        assert_eq!(back, cfg, "{} / {}: config does not round-trip", rune.name, def.label);
                        assert_eq!(shown(&back, &env, b), shown(&cfg, &env, b), "{} / {}: shown value differs after reload", rune.name, def.label);
                        // 5. A picker choice is the value held, and shown.
                        if let (Some(Effect::Save | Effect::Theme | Effect::SaveAudio), Some(v)) = (&effect, chosen) {
                            assert_eq!(&current(&back, &env, b), v, "{} / {}: chose {v:?} but config.toml holds another", rune.name, def.label);
                        }
                        checked += 1;
                    }
                }
            }
        }
        // 6. In the login session, screens rows never write before the trial is kept.
        let session = Env { in_session: true, ..env.clone() };
        for (b, v) in [(Screens, "single"), (Screens, "mirror"), (MainScreen, "eDP-1"), (MainScreen, "")] {
            let mut cfg = touched_cfg.clone();
            let e = set(&mut cfg, &session, b, v);
            assert!(matches!(e, Effect::TryScreens(_) | Effect::TryMainScreen(_)), "{b:?} {v}: {e:?}");
            assert_eq!(cfg, touched_cfg, "{b:?} {v}: wrote before the trial was kept");
        }
        let _ = std::fs::remove_dir_all(&dir);
        eprintln!("must_not_break_rows_tell_the_truth: {checked} row actions checked from 2 start configs, {} known answers, 4 session trials", answers.len());
        assert!(checked > 150, "only {checked} actions checked");
    }

    fn env_static() -> Env {
        env()
    }

    #[test]
    fn failed_save_puts_the_config_back() {
        let before = Config::default();
        let mut cfg = before.clone();
        toggle_glow(&mut cfg, &env());
        assert_ne!(cfg, before);
        let bad = std::path::Path::new("/nonexistent-hearth-dir/sub/config.toml");
        let note = save_or_restore(&mut cfg, Some(before.clone()), bad);
        assert!(note.is_some_and(|n| n.starts_with("Not saved")));
        assert_eq!(cfg, before, "the unsaved change is gone, so rows show what is on disk");
        assert_eq!(shown(&cfg, &env(), Glow), Shown::Toggle(true));
    }

    #[test]
    fn centre_failed_save_never_says_set() {
        let before = Config::default();
        let mut cfg = before.clone();
        let success = centre_from(&mut cfg, Some((1200, -800)), Some("Xbox One S Controller")).unwrap();
        assert_eq!(success, "Centre set from Xbox One S Controller: 1200, -800");
        assert_eq!(cfg.controllers.left_center, [1200, -800]);
        let failed = save_or_restore(&mut cfg, Some(before.clone()), std::path::Path::new("/nonexistent-hearth-dir/x/config.toml"));
        let note = note_after_save(failed, success);
        assert!(note.starts_with("Not saved"), "said {note:?}");
        assert_eq!(cfg.controllers.left_center, [0, 0], "rolled back");
        // A held stick changes nothing.
        let mut held = before.clone();
        assert!(centre_from(&mut held, Some((20_000, 0)), None).unwrap_err().contains("61 %"));
        assert_eq!(held, before);
        assert!(centre_from(&mut held, None, None).is_err());
    }

    #[test]
    fn inks_follow_the_theme() {
        let cold = Env { theme_ink: "#2c6c78".into(), theme_inks: vec!["#2c6c78".into(), "#16222b".into(), "#355c8a".into(), "#5d4a8c".into()], ..env() };
        let mut cfg = Config::default();
        // Theme default: its own ink, marked.
        assert!(matches!(shown(&cfg, &cold, Ink), Shown::Swatches { at: Some(0), ref colors } if colors[2] == "#355c8a"));
        // A warm ink picked in the default theme is not on offer here: the page
        // uses the cold theme's ink and the row marks that one.
        cfg.runes.ink = INKS[0].into();
        assert_eq!(ink(&cfg, &cold), "#2c6c78");
        assert!(matches!(shown(&cfg, &cold, Ink), Shown::Swatches { at: Some(0), .. }));
        // Stepping picks among the theme's own inks.
        adjust(&mut cfg, &cold, Ink, 1);
        assert_eq!(cfg.runes.ink, "#16222b");
        assert!(matches!(shown(&cfg, &cold, Ink), Shown::Swatches { at: Some(1), .. }));
        // Back in the warm theme, its own swatches again.
        assert!(matches!(shown(&cfg, &env(), Ink), Shown::Swatches { at: Some(0), ref colors } if colors[0] == INKS[0]));
    }

    #[test]
    fn centre_only_from_a_resting_stick() {
        assert!(centre_ok((9, -2000)));
        assert!(centre_ok((8192, -8192)));
        assert!(!centre_ok((9000, 0)));
        assert!(!centre_ok((0, -32768)), "no overflow at the end of the range");
    }

    #[test]
    fn pages_open_on_a_working_row() {
        assert_eq!(RUNES[9].rows[first_working_row(9)].label, "Return to desktop", "Power opens away from Quit and the stubs");
        assert_eq!(RUNES[AUDIO_PAGE].name, "Audio");
        assert_eq!(first_working_row(AUDIO_PAGE), 0, "Audio opens on Output device");
        assert_eq!(first_working_row(0), 0);
    }

    #[test]
    fn ring_wraps_both_ways() {
        assert_eq!(ring_step(0, 10, -1), 9);
        assert_eq!(ring_step(9, 10, 1), 0);
        assert_eq!(ring_step(3, 10, 1), 4);
        assert_eq!(ring_step(0, 0, 1), 0);
    }

    /// Every bound row shows what the config holds, and every choice it
    /// offers, once made, is what the config holds and what the row shows.
    #[test]
    fn rows_show_and_save_the_config() {
        let env = env();
        for (_, def) in all_rows() {
            {
                let mut cfg = Config::default();
                let opts = options(&cfg, &env, def.bind);
                for (label, value) in &opts {
                    let e = set(&mut cfg, &env, def.bind, value);
                    // Live rows tell the sound server; Hearth saves nothing.
                    if matches!(def.bind, AudioOutput | MicInput) {
                        let want = if def.bind == AudioOutput { super::super::super::audio::Do::Output(value.clone()) } else { super::super::super::audio::Do::Input(value.clone()) };
                        assert_eq!(e, Effect::Audio(want), "{} {label}", def.label);
                        assert_eq!(cfg, Config::default(), "{}: live rows leave the config alone", def.label);
                        continue;
                    }
                    let want = match def.bind {
                        Backdrop => Effect::Theme,
                        SoundPack => Effect::SaveAudio,
                        _ => Effect::Save,
                    };
                    assert_eq!(e, want, "{} {label}", def.label);
                    assert_eq!(&current(&cfg, &env, def.bind), value, "{} {label}: config holds the choice", def.label);
                    // The text shown is the choice's (picker labels may be longer).
                    if let Shown::Value(v) = shown(&cfg, &env, def.bind) {
                        assert!(label.starts_with(&v) || v == "Automatic" || label.contains(&v) || v == *value, "{}: shows {v:?} after picking {label:?}", def.label);
                    } else {
                        panic!("{} is a picker row but does not show a value", def.label);
                    }
                }
                if let Todo(k) = def.bind {
                    assert_eq!(shown(&cfg, &env, def.bind), Shown::Todo(k), "stubs say so");
                    assert!(opts.is_empty() && adjust(&mut cfg, &env, def.bind, 1).is_none(), "{k}: a stub changes nothing");
                    assert_eq!(cfg, Config::default(), "{k}: a stub changes nothing");
                }
            }
        }
    }

    #[test]
    fn screens_rows_go_to_the_session_trial_in_the_session() {
        let mut cfg = Config::default();
        let env = Env { in_session: true, ..env() };
        assert_eq!(set(&mut cfg, &env, Screens, "single"), Effect::TryScreens(crate::session::Screens::Single));
        assert_eq!(set(&mut cfg, &env, MainScreen, "HDMI-A-1"), Effect::TryMainScreen("HDMI-A-1".into()));
        assert_eq!(cfg, Config::default(), "nothing saved before the trial is kept");
    }

    #[test]
    fn glow_toggle_strength_and_ink() {
        let env = env();
        let mut cfg = Config::default();
        assert!(glow_on(&cfg, &env), "theme default: on");
        assert_eq!(toggle_glow(&mut cfg, &env), Effect::Save);
        assert!(!glow_on(&cfg, &env));
        assert_eq!(cfg.runes.glow, Some(false));
        assert_eq!(shown(&cfg, &env, Glow), Shown::Toggle(false));
        toggle_glow(&mut cfg, &env);
        assert!(glow_on(&cfg, &env));
        // Strength: right steps up and stops at blaze; off turns glow off.
        assert_eq!(adjust(&mut cfg, &env, GlowStrength, 1), Some(Effect::Save));
        assert_eq!(strength(&cfg, &env), hearth_theme::GlowStrength::Blaze);
        assert_eq!(adjust(&mut cfg, &env, GlowStrength, 1), Some(Effect::None));
        for _ in 0..3 {
            adjust(&mut cfg, &env, GlowStrength, -1);
        }
        assert_eq!(strength(&cfg, &env), hearth_theme::GlowStrength::Off);
        assert!(!glow_on(&cfg, &env), "strength off = no glow");
        // Glow on again brings a visible strength back.
        toggle_glow(&mut cfg, &env);
        assert!(glow_on(&cfg, &env));
        assert_eq!(strength(&cfg, &env), hearth_theme::GlowStrength::Warm);
        assert!(matches!(shown(&cfg, &env, GlowStrength), Shown::Slider { at: 2, of: 4, .. }));
        // Ink swatches cycle and show the choice.
        assert!(matches!(shown(&cfg, &env, Ink), Shown::Swatches { at: Some(0), .. }));
        adjust(&mut cfg, &env, Ink, 1);
        assert_eq!(cfg.runes.ink, INKS[1]);
        assert!(matches!(shown(&cfg, &env, Ink), Shown::Swatches { at: Some(1), .. }));
        adjust(&mut cfg, &env, Ink, -1);
        adjust(&mut cfg, &env, Ink, -1);
        assert_eq!(cfg.runes.ink, INKS[3], "wraps");
    }

    #[test]
    fn saved_choices_survive_a_reload() {
        let dir = std::env::temp_dir().join(format!("hearth-runes-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.toml");
        let env = env();
        let mut cfg = Config::default();
        toggle_glow(&mut cfg, &env);
        adjust(&mut cfg, &env, Ink, 1);
        set(&mut cfg, &env, Scale, "1.25");
        set(&mut cfg, &env, Compositor, "cage");
        cfg.save(&file).unwrap();
        let back = Config::load(&file).unwrap();
        assert_eq!(back, cfg);
        assert_eq!(shown(&back, &env, Glow), Shown::Toggle(false));
        assert_eq!(shown(&back, &env, Scale), Shown::Value("125 %".into()));
        assert_eq!(shown(&back, &env, Compositor), Shown::Value("Cage".into()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn controller_sliders_step_and_save() {
        let env = env();
        let mut cfg = Config::default();
        assert!(matches!(shown(&cfg, &env, StickSensitivity), Shown::Slider { at: 2, of: 5, .. }), "default 61 % = Medium");
        assert_eq!(adjust(&mut cfg, &env, StickSensitivity, 1), Some(Effect::Controllers));
        assert_eq!(cfg.controllers.stick_percent, 50);
        adjust(&mut cfg, &env, StickSensitivity, 1);
        assert_eq!(adjust(&mut cfg, &env, StickSensitivity, 1), Some(Effect::None), "stops at the end");
        assert_eq!(cfg.controllers.stick_percent, 40);
        adjust(&mut cfg, &env, TriggerPoint, -1);
        assert_eq!(cfg.controllers.trigger_percent, 30);
        assert!(matches!(shown(&cfg, &env, TriggerPoint), Shown::Slider { at: 1, label, .. } if label == "Soft"));
        // A hand-edited value shows as the nearest step.
        cfg.controllers.stick_percent = 63;
        assert!(matches!(shown(&cfg, &env, StickSensitivity), Shown::Slider { at: 2, .. }));
        let no = Env { pad_note: Some("stuck".into()), ..env.clone() };
        assert_eq!(shown(&cfg, &no, Pads), Shown::Info("Not answering: plug it in again".into()));
        let one = Env { pads: vec!["Xbox One S Controller".into()], ..env };
        assert_eq!(shown(&cfg, &one, Pads), Shown::Info("Xbox One S Controller".into()));
    }

    #[test]
    fn bad_values_change_nothing() {
        let env = env();
        let mut cfg = Config::default();
        assert_eq!(set(&mut cfg, &env, Scale, "9"), Effect::None);
        assert_eq!(set(&mut cfg, &env, Compositor, "weston"), Effect::None);
        assert_eq!(cfg, Config::default());
    }
}
