//! `~/.config/hearth/config.toml`. Settings live here, the library lives in
//! SQLite. Writes are atomic (temp file + rename) so a crash never leaves a
//! half-written config.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("reading {path}: {source}")]
    Read { path: PathBuf, source: std::io::Error },
    #[error("writing {path}: {source}")]
    Write { path: PathBuf, source: std::io::Error },
    #[error("{path} is not valid: {source}")]
    Parse { path: PathBuf, source: toml::de::Error },
    #[error("serializing config: {0}")]
    Serialize(#[from] toml::ser::Error),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub steam: SteamConfig,
    pub runners: RunnersConfig,
    /// Extra folders to scan for games (any drive).
    pub scan_roots: Vec<PathBuf>,
    pub notices: NoticesConfig,
    pub console: ConsoleConfig,
    pub nexus: NexusConfig,
    pub loot: LootConfig,
    pub ui: UiConfig,
    pub library: LibraryConfig,
    pub epic: EpicConfig,
    pub runes: RunesConfig,
    pub controllers: ControllersConfig,
    pub audio: AudioConfig,
    pub downloads: DownloadsConfig,
}

/// How game installs and updates download (Steam and Epic). Gentle by
/// default: a big download must never make the rest of the system crawl,
/// even onto a slow USB disk or over a weak wifi card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DownloadsConfig {
    /// Pieces fetched at the same time (1–32). Fewer is gentler on slow
    /// disks and wifi; more can be faster on a fast line.
    pub parallel: u8,
    /// Speed limit for all downloads together, MB/s; 0 = no limit.
    pub limit_mb: u32,
    /// Make sure written data reaches the disk every 64 MB per file, so the
    /// download can never run far ahead of a slow disk.
    pub gentle_disk: bool,
}

impl DownloadsConfig {
    pub const MAX_PARALLEL: u8 = 32;

    /// `parallel`, kept inside 1..=32 (a hand-edited 0 must not stall).
    pub fn parallel(&self) -> usize {
        self.parallel.clamp(1, Self::MAX_PARALLEL) as usize
    }
}

impl Default for DownloadsConfig {
    fn default() -> Self {
        Self { parallel: 8, limit_mb: 0, gentle_disk: true }
    }
}

/// Hearth's own sound (console Settings → Audio). The output device,
/// volume and microphone belong to the sound server, which remembers them;
/// these are Hearth's choices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AudioConfig {
    /// Clicks and chimes as you move around the console.
    pub ui_sounds: bool,
    /// Their loudness, percent.
    pub ui_volume: u8,
    /// Sound pack: a theme folder's name whose `sounds/` to use; empty =
    /// the pack of the theme in use.
    pub sound_pack: String,
    /// The theme's music while console mode is open (it pauses while a game
    /// runs).
    pub music: bool,
    /// Music loudness, percent.
    pub music_volume: u8,
    /// The equalizer (with PipeWire it shapes every program's sound).
    pub eq: bool,
    /// Gains of its five bands, dB (60 Hz, 250 Hz, 1 kHz, 4 kHz, 12 kHz).
    pub eq_gains: [i8; 5],
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self { ui_sounds: true, ui_volume: 70, sound_pack: String::new(), music: true, music_volume: 40, eq: false, eq_gains: [0; 5] }
    }
}

/// How Hearth reads controllers in its own menus (console Settings →
/// Controllers). Games read pads themselves; these do not change games.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ControllersConfig {
    /// How far (percent of full tilt) the left stick must go to move.
    pub stick_percent: u8,
    /// How far (percent) a trigger must go to count as pressed.
    pub trigger_percent: u8,
    /// Where the left stick rests (x, y in SDL units), taken off first;
    /// fixes a stick that drifts.
    pub left_center: [i16; 2],
}

impl Default for ControllersConfig {
    fn default() -> Self {
        Self { stick_percent: 61, trigger_percent: 49, left_center: [0, 0] }
    }
}

/// Your choices on the console Settings screen ("Hearth Runes") that
/// override the theme's defaults. Empty / unset = the theme's value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RunesConfig {
    /// Rune glow on or off (Y on the Settings screen); off also stops
    /// embers and flicker.
    pub glow: Option<bool>,
    /// `off`, `soft`, `warm` or `blaze`.
    pub glow_strength: String,
    /// The hub fire flickers (only while glow is on).
    pub flicker: Option<bool>,
    /// Ink colour of the spellbook pages ("#rrggbb").
    pub ink: String,
}

/// Epic Games Store.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EpicConfig {
    /// Where new Epic installs go (a game folder is made inside); unset:
    /// `~/Games/Epic`.
    pub install_root: Option<PathBuf>,
}

/// What the library shows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LibraryConfig {
    /// Show Unreal Engine content from Epic (plugins, Blueprints, sample
    /// projects). Off by default: the engine does not run on the BSDs.
    pub show_unreal_engine: bool,
    /// Show every copy of a game owned on more than one store (Steam and
    /// Epic). Off by default: one entry per game.
    pub show_duplicates: bool,
}

/// Window look. `scale` multiplies text and icons on top of the scale the
/// desktop gives the monitor (Wayland/X11 scaling is applied already).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UiConfig {
    pub scale: f32,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self { scale: 1.0 }
    }
}

impl Eq for UiConfig {}

/// Where the load order sort gets LOOT's community rules. Empty = LOOT's
/// own (github.com/loot/<game>, see `hearth_mods::loot`). A value is a web
/// address (`https://...`, downloaded at most once a day) or a file on
/// disk (read as it is, e.g. a masterlist you edit or a fork).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LootConfig {
    /// Per masterlist name (`skyrimse`, `fallout4`, `morrowind`, ...).
    pub masterlists: std::collections::BTreeMap<String, String>,
    pub prelude: String,
}

/// Nexus Mods. `sso_application` is the application id Nexus Mods staff
/// issue for their "Sign in with Nexus" (SSO); empty = API key sign-in only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NexusConfig {
    pub sso_application: String,
}

/// The fullscreen console shell (`hearth --console`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ConsoleConfig {
    /// `home_tiles` (PS5-inspired row of tiles); `cross_menu` comes later.
    pub layout: String,
    /// Instant focus changes instead of animations.
    pub reduce_motion: bool,
    /// Theme folder name under `~/.local/share/hearth/themes/`
    /// ("default" = the built-in theme unless that folder exists).
    pub theme: String,
    /// In Hearth's login session: the desktop "Switch to desktop" starts
    /// (session file id, e.g. "plasma"); empty = ask.
    pub desktop_session: String,
    /// Login session with more than one screen: `mirror` (the console on
    /// every screen, the default), `extend` (console on the main screen,
    /// the others beside it) or `single` (main screen only).
    pub screens: String,
    /// Main screen by output name (e.g. "HDMI-A-1"); empty = an external
    /// screen if one is connected, else the built-in one.
    pub main_screen: String,
    /// Login session compositor: `auto` (Hyprland, then Cage, then
    /// gamescope), or one of `hyprland`, `cage`, `gamescope`.
    pub compositor: String,
    /// GPU order for the compositor ("/dev/dri/card1:/dev/dri/card0");
    /// empty = automatic (an NVIDIA card first when there are several:
    /// copying frames into an NVIDIA card fails on FreeBSD).
    pub drm_devices: String,
}

impl Default for ConsoleConfig {
    fn default() -> Self {
        Self {
            layout: "home_tiles".into(),
            reduce_motion: false,
            theme: "default".into(),
            desktop_session: String::new(),
            screens: "mirror".into(),
            main_screen: String::new(),
            compositor: "auto".into(),
            drm_devices: String::new(),
        }
    }
}

/// One-time notices the user has accepted (build prompt §10).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NoticesConfig {
    /// "Store APIs are unofficial; use at your own risk."
    pub unofficial_api: bool,
    /// The same notice for the Epic Games Store.
    pub epic_api: bool,
}

// Default: Steam start off (owner, 2026-12-10 and 2026-12-13): Hearth is
// the Steam client; Valve's is started only on demand.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SteamConfig {
    /// Steam home to use instead of `~/.steam/steam`.
    pub home: Option<PathBuf>,
    /// Start the Steam client in the tray (`-silent`) when Hearth opens
    /// (desktop window only; never in the login session). Off by default:
    /// Hearth starts games with its own Steam client, and starts Valve's
    /// only when a game needs it.
    pub start_with_hearth: bool,
}


#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RunnersConfig {
    /// User-added Wine/Proton build directories.
    pub custom: Vec<PathBuf>,
    /// Path of the default runner.
    pub default: Option<PathBuf>,
    /// Where runner downloads come from: http(s) pkg repo URLs or folders
    /// of FreeBSD packages (only builds for this OS are offered).
    pub repos: Vec<String>,
}

impl Config {
    /// Loads the file, or returns defaults when it does not exist yet.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(source) => return Err(ConfigError::Read { path: path.into(), source }),
        };
        toml::from_str(&text).map_err(|source| ConfigError::Parse { path: path.into(), source })
    }

    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        let text = toml::to_string_pretty(self)?;
        let tmp = path.with_extension("toml.tmp");
        // Written and flushed to disk before it replaces the old file, so a
        // crash or power cut never leaves an empty config.
        let write = |p: &Path, data: &str| -> std::io::Result<()> {
            use std::io::Write;
            let mut f = std::fs::File::create(p)?;
            f.write_all(data.as_bytes())?;
            f.sync_all()
        };
        write(&tmp, &text).map_err(|source| ConfigError::Write { path: tmp.clone(), source })?;
        std::fs::rename(&tmp, path).map_err(|source| ConfigError::Write { path: path.into(), source })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loot_sources_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        let mut c = Config::default();
        c.loot.masterlists.insert("skyrimse".into(), "/home/me/masterlist.yaml".into());
        c.loot.prelude = "https://example.org/prelude.yaml".into();
        c.save(&p).unwrap();
        assert_eq!(Config::load(&p).unwrap(), c);
    }

    #[test]
    fn missing_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Config::load(&dir.path().join("none.toml")).unwrap(), Config::default());
    }

    #[test]
    fn save_then_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut cfg = Config::default();
        cfg.steam.home = Some("/home/x/.steam/steam".into());
        cfg.runners.custom.push("/opt/wine-test".into());
        cfg.scan_roots.push("/mnt/games".into());
        cfg.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), cfg);
        assert!(!path.with_extension("toml.tmp").exists());
    }

    #[test]
    fn typo_is_an_error_not_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[steam]\nhoem = \"/x\"\n").unwrap();
        assert!(matches!(Config::load(&path), Err(ConfigError::Parse { .. })));
    }
}
