//! Theme packs (build prompt §9): a folder with `theme.toml` and its
//! files (backgrounds, later fonts and sounds). This crate reads and checks
//! the file and watches the folder; the UI turns the values into widgets.
//! It does not depend on iced: colours are plain [`Rgba`].
//!
//! Sounds (`[sounds]`: an interface sound pack and music) are in the
//! schema; fonts, shaders and per-game overrides from §9 are added with the
//! features that use them.

use serde::{Deserialize, Deserializer};
use std::path::{Path, PathBuf};

/// The theme shipped with Hearth (also the fallback for every key).
pub const DEFAULT_TOML: &str = include_str!("../../../themes/default/theme.toml");
pub const DEFAULT_NAME: &str = "default";
pub const FILE: &str = "theme.toml";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    /// "#rrggbb" (alpha left out), lower case.
    pub fn hex(self) -> String {
        let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!("#{:02x}{:02x}{:02x}", b(self.r), b(self.g), b(self.b))
    }

    /// "#rrggbb" or "#rrggbbaa".
    pub fn parse(s: &str) -> Result<Rgba, String> {
        let hex = s.strip_prefix('#').ok_or_else(|| format!("colour {s:?} must start with #"))?;
        if !(hex.len() == 6 || hex.len() == 8) || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!("colour {s:?} must be #rrggbb or #rrggbbaa"));
        }
        let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).map(|v| v as f32 / 255.0).unwrap_or(1.0);
        Ok(Rgba { r: byte(0), g: byte(2), b: byte(4), a: if hex.len() == 8 { byte(6) } else { 1.0 } })
    }

    pub fn with_alpha(self, a: f32) -> Rgba {
        Rgba { a, ..self }
    }
}

impl<'de> Deserialize<'de> for Rgba {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Rgba::parse(&s).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    #[serde(default)]
    pub theme: About,
    pub colors: Colors,
    pub console: Console,
    pub typography: Typography,
    pub runes: Runes,
    pub sounds: Sounds,
}

/// The theme's sound (Settings → Audio): interface sounds and music.
/// Paths are inside the theme folder; a file the folder lacks comes from
/// the built-in theme (so a theme without `[sounds]` sounds like Hearth).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sounds {
    /// Folder of interface sounds: `move`, `select`, `back`, `toggle`,
    /// `page`, `open`, `close`, `error` (each `.wav`, `.ogg` or `.mp3`).
    pub pack: String,
    /// The pack's name in Settings → Audio → Sound pack.
    pub pack_name: String,
    /// Background music, played in this order and looped.
    pub music: Vec<String>,
    /// Who made the music (shown with it).
    pub music_credit: String,
}

/// Interface sound names (files in a sound pack).
pub const SOUND_NAMES: [&str; 8] = ["move", "select", "back", "toggle", "page", "open", "close", "error"];

/// Files of the built-in theme (relative path, bytes): its sound pack and
/// music, so the default sounds right without an installed folder.
pub const BUILTIN_FILES: [(&str, &[u8]); 9] = [
    ("sounds/move.wav", include_bytes!("../../../themes/default/sounds/move.wav")),
    ("sounds/select.wav", include_bytes!("../../../themes/default/sounds/select.wav")),
    ("sounds/back.wav", include_bytes!("../../../themes/default/sounds/back.wav")),
    ("sounds/toggle.wav", include_bytes!("../../../themes/default/sounds/toggle.wav")),
    ("sounds/page.wav", include_bytes!("../../../themes/default/sounds/page.wav")),
    ("sounds/open.wav", include_bytes!("../../../themes/default/sounds/open.wav")),
    ("sounds/close.wav", include_bytes!("../../../themes/default/sounds/close.wav")),
    ("sounds/error.wav", include_bytes!("../../../themes/default/sounds/error.wav")),
    ("Morning-Light/Morning-Light.mp3", include_bytes!("../../../themes/default/Morning-Light/Morning-Light.mp3")),
];

/// A built-in theme file by its path inside the theme folder.
pub fn builtin_file(rel: &str) -> Option<&'static [u8]> {
    BUILTIN_FILES.iter().find(|f| f.0 == rel).map(|f| f.1)
}

/// Where a theme file comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeFile {
    Path(PathBuf),
    /// Built in: (path inside the theme, bytes).
    Builtin(&'static str, &'static [u8]),
}

/// A sound or music file of a theme: in its folder, else built in.
pub fn theme_file(dir: Option<&Path>, rel: &str) -> Option<ThemeFile> {
    if !inside(rel) {
        return None;
    }
    if let Some(d) = dir {
        let p = d.join(rel);
        if p.is_file() {
            return Some(ThemeFile::Path(p));
        }
    }
    BUILTIN_FILES.iter().find(|f| f.0 == rel).map(|f| ThemeFile::Builtin(f.0, f.1))
}

/// One interface sound of a pack folder (`.wav`, `.ogg` or `.mp3`).
pub fn sound_file(dir: Option<&Path>, pack: &str, name: &str) -> Option<ThemeFile> {
    ["wav", "ogg", "mp3"].iter().find_map(|ext| theme_file(dir, &format!("{}/{name}.{ext}", pack.trim_end_matches('/'))))
}

/// A relative path that stays inside the theme folder.
fn inside(rel: &str) -> bool {
    let p = Path::new(rel);
    !rel.is_empty() && !p.is_absolute() && !p.components().any(|x| x == std::path::Component::ParentDir)
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct About {
    pub name: String,
    pub author: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Colors {
    pub accent: Rgba,
    pub background: Rgba,
    pub surface: Rgba,
    pub text: Rgba,
    pub text_dim: Rgba,
    pub focus_ring: Rgba,
    pub button: Rgba,
    pub button_focused: Rgba,
    pub button_text_focused: Rgba,
    pub success: Rgba,
    pub warning: Rgba,
    pub error: Rgba,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    HomeTiles,
    CrossMenu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Background {
    PerGame,
    Image,
    Color,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Console {
    pub layout: Layout,
    pub tile_width: f32,
    pub tile_height: f32,
    pub tile_spacing: f32,
    pub focus_scale: f32,
    pub focus_glow: f32,
    pub corner_radius: f32,
    pub backdrop_dim: f32,
    pub background: Background,
    /// Relative to the theme folder; empty = none.
    pub background_image: String,
    pub show_top_bar: bool,
    pub show_clock: bool,
    pub show_hints: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Typography {
    pub scale: f32,
}

/// Glow strength of the Settings runes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GlowStrength {
    Off,
    Soft,
    Warm,
    Blaze,
}

impl GlowStrength {
    pub const ALL: [GlowStrength; 4] = [GlowStrength::Off, GlowStrength::Soft, GlowStrength::Warm, GlowStrength::Blaze];

    pub fn parse(s: &str) -> Option<GlowStrength> {
        Some(match s {
            "off" => GlowStrength::Off,
            "soft" => GlowStrength::Soft,
            "warm" => GlowStrength::Warm,
            "blaze" => GlowStrength::Blaze,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            GlowStrength::Off => "off",
            GlowStrength::Soft => "soft",
            GlowStrength::Warm => "warm",
            GlowStrength::Blaze => "blaze",
        }
    }

    /// The two blur radii of the glyph glow (canvas px) and the stone halo.
    pub fn radii(self) -> (f32, f32, f32) {
        match self {
            GlowStrength::Off => (0.0, 0.0, 0.0),
            GlowStrength::Soft => (2.0, 5.0, 0.0),
            GlowStrength::Warm => (4.0, 13.0, 24.0),
            GlowStrength::Blaze => (6.0, 22.0, 40.0),
        }
    }
}

/// Falling or rising specks in the Settings circle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Particle {
    Ember,
    Snow,
    /// Blossom petals drifting down, swaying and turning.
    Petals,
    None,
}

/// Shape of the Settings rune stones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoneShape {
    Circle,
    Diamond,
}

/// The Settings screen ("Hearth Runes"): colours of the circle view.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Runes {
    pub accent: Rgba,
    pub bg_inner: Rgba,
    pub bg_mid: Rgba,
    pub bg_outer: Rgba,
    pub text: Rgba,
    pub text_dim: Rgba,
    pub stone_idle: Rgba,
    pub stone_focus: Rgba,
    pub glyph_idle: Rgba,
    pub glow: bool,
    pub glow_strength: GlowStrength,
    pub embers: bool,
    pub particle: Particle,
    pub glyph_set: String,
    /// `circle` (hearth stones) or `diamond` (ice shards).
    pub stone_shape: StoneShape,
    /// Dashed lines joining neighbouring runes around the ring.
    pub ley_lines: bool,
    pub page: RunesPage,
}

/// The Settings screen's spellbook pages.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunesPage {
    pub parchment: Rgba,
    pub parchment_edge: Rgba,
    pub ink: Rgba,
    pub ink_soft: Rgba,
    pub ink_accent: Rgba,
    pub rule: Rgba,
    pub control: Rgba,
    /// The ink colours offered on the Rice page (the first is usually
    /// `ink_accent`, the theme's own).
    pub inks: Vec<Rgba>,
}

/// A theme and the folder its files are in (None = built in).
#[derive(Debug, Clone, PartialEq)]
pub struct Loaded {
    pub theme: Theme,
    pub dir: Option<PathBuf>,
}

impl Loaded {
    pub fn builtin() -> Loaded {
        Loaded { theme: parse(DEFAULT_TOML).expect("the built-in theme is valid"), dir: None }
    }

    /// The background picture, when the theme uses one and it exists.
    pub fn background_image(&self) -> Option<PathBuf> {
        let rel = &self.theme.console.background_image;
        if rel.is_empty() {
            return None;
        }
        let p = self.dir.as_ref()?.join(rel);
        p.is_file().then_some(p)
    }
}

/// Errors read on one line, naming `themes/<name>/theme.toml` (short
/// enough for the console's status line).
#[derive(Debug, thiserror::Error)]
pub enum ThemeError {
    #[error("{}: {source}", short(path))]
    Read { path: PathBuf, source: std::io::Error },
    /// The message names the line and column.
    #[error("{}: {message}", short(path))]
    Syntax { path: PathBuf, message: String },
    #[error("{}: {}", short(path), problems.join("; "))]
    Invalid { path: PathBuf, problems: Vec<String> },
}

fn short(path: &Path) -> String {
    let parts: Vec<_> = path.components().rev().take(3).collect();
    parts.into_iter().rev().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// "line 4, column 9: invalid string" instead of TOML's multi-line report.
fn toml_error(text: &str, e: &toml::de::Error) -> String {
    match e.span() {
        Some(span) => {
            let before = &text[..span.start.min(text.len())];
            let line = before.matches('\n').count() + 1;
            let column = before.len() - before.rfind('\n').map_or(0, |i| i + 1) + 1;
            format!("line {line}, column {column}: {}", e.message())
        }
        None => e.message().to_owned(),
    }
}

/// Parses a theme file: keys missing from `text` keep the default theme's
/// value (the two documents are merged table by table first, so a theme
/// can be two lines long). Does not check ranges; see [`validate`].
pub fn parse(text: &str) -> Result<Theme, String> {
    let mut base: toml::Table = DEFAULT_TOML.parse().map_err(|e: toml::de::Error| toml_error(DEFAULT_TOML, &e))?;
    let user: toml::Table = text.parse().map_err(|e: toml::de::Error| toml_error(text, &e))?;
    // Unknown keys must still be reported with their place in the user's
    // file, so check the user's document on its own shape first.
    check_known_keys(&user, &base)?;
    merge(&mut base, user);
    toml::Value::Table(base).try_into().map_err(|e: toml::de::Error| e.message().to_owned())
}

fn check_known_keys(user: &toml::Table, base: &toml::Table) -> Result<(), String> {
    for (section, value) in user {
        let Some(known) = base.get(section) else {
            let sections: Vec<&str> = base.keys().map(String::as_str).collect();
            return Err(format!("unknown section [{section}] (known: {})", sections.join(", ")));
        };
        if let (Some(user_t), Some(known_t)) = (value.as_table(), known.as_table()) {
            for key in user_t.keys() {
                if !known_t.contains_key(key) {
                    let keys: Vec<&str> = known_t.keys().map(String::as_str).collect();
                    return Err(format!("unknown key `{key}` in [{section}] (known: {})", keys.join(", ")));
                }
            }
        } else if value.is_table() != known.is_table() {
            return Err(format!("[{section}] must be a table"));
        }
    }
    Ok(())
}

fn merge(base: &mut toml::Table, user: toml::Table) {
    for (k, v) in user {
        match (base.get_mut(&k), v) {
            (Some(toml::Value::Table(b)), toml::Value::Table(u)) => merge(b, u),
            (_, v) => {
                base.insert(k, v);
            }
        }
    }
}

/// Range and file checks, all problems at once (readable for an editor).
pub fn validate(t: &Theme, dir: Option<&Path>) -> Vec<String> {
    let mut out = Vec::new();
    let mut range = |name: &str, v: f32, lo: f32, hi: f32| {
        if !(lo..=hi).contains(&v) {
            out.push(format!("{name} = {v} is outside {lo} to {hi}"));
        }
    };
    let c = &t.console;
    range("console.tile_width", c.tile_width, 48.0, 600.0);
    range("console.tile_height", c.tile_height, 48.0, 900.0);
    range("console.tile_spacing", c.tile_spacing, 0.0, 120.0);
    range("console.focus_scale", c.focus_scale, 1.0, 2.0);
    range("console.focus_glow", c.focus_glow, 0.0, 80.0);
    range("console.corner_radius", c.corner_radius, 0.0, 100.0);
    range("console.backdrop_dim", c.backdrop_dim, 0.0, 1.0);
    range("typography.scale", t.typography.scale, 0.75, 1.5);
    if t.runes.page.inks.is_empty() || t.runes.page.inks.len() > 6 {
        out.push(format!("runes.page.inks has {} colours; give 1 to 6", t.runes.page.inks.len()));
    }
    if t.runes.glyph_set != "default" {
        out.push(format!("runes.glyph_set = {:?}: only \"default\" exists so far", t.runes.glyph_set));
    }
    let snd = &t.sounds;
    if !inside(&snd.pack) {
        out.push(format!("sounds.pack = {:?} must be a folder inside the theme", snd.pack));
    }
    for m in &snd.music {
        if !inside(m) {
            out.push(format!("sounds.music: {m:?} must be a path inside the theme folder"));
        } else if !["mp3", "ogg", "wav"].iter().any(|e| m.to_ascii_lowercase().ends_with(&format!(".{e}"))) {
            out.push(format!("sounds.music: {m:?} is not .mp3, .ogg or .wav"));
        } else if theme_file(dir, m).is_none() && dir.is_some() {
            out.push(format!("sounds.music: {m} not found in the theme folder"));
        }
    }
    if c.layout == Layout::CrossMenu {
        out.push("console.layout = \"cross_menu\" is not built yet; use \"home_tiles\"".into());
    }
    if c.background == Background::Image {
        if c.background_image.is_empty() {
            out.push("console.background = \"image\" needs console.background_image".into());
        } else if let Some(dir) = dir {
            let p = Path::new(&c.background_image);
            if p.is_absolute() || p.components().any(|x| x == std::path::Component::ParentDir) {
                out.push("console.background_image must be a path inside the theme folder".into());
            } else if !dir.join(p).is_file() {
                out.push(format!("console.background_image: {} not found", dir.join(p).display()));
            }
        }
    }
    out
}

/// Where a named theme lives: `<data_dir>/themes/<name>/`.
pub fn theme_dir(data_dir: &Path, name: &str) -> PathBuf {
    data_dir.join("themes").join(name)
}

/// Loads theme `name`. "default" without a folder of that name is the
/// built-in theme. Errors name the file and every problem found.
pub fn load(data_dir: &Path, name: &str) -> Result<Loaded, ThemeError> {
    let dir = theme_dir(data_dir, name);
    let path = dir.join(FILE);
    if name == DEFAULT_NAME && !path.exists() {
        return Ok(Loaded::builtin());
    }
    let text = std::fs::read_to_string(&path).map_err(|source| ThemeError::Read { path: path.clone(), source })?;
    let theme = parse(&text).map_err(|message| ThemeError::Syntax { path: path.clone(), message })?;
    let problems = validate(&theme, Some(&dir));
    if !problems.is_empty() {
        return Err(ThemeError::Invalid { path, problems });
    }
    Ok(Loaded { theme, dir: Some(dir) })
}

/// Watches a theme folder; `changed` runs (on notify's thread) after any
/// change inside it. Keep the returned watcher alive while watching.
pub fn watch(dir: &Path, mut changed: impl FnMut() + Send + 'static) -> notify::Result<notify::RecommendedWatcher> {
    use notify::Watcher;
    let mut w = notify::recommended_watcher(move |r: notify::Result<notify::Event>| match r {
        // Reads (Access) also arrive with the kqueue backend; only
        // changes matter.
        Ok(e) if !matches!(e.kind, notify::EventKind::Access(_)) => changed(),
        Ok(_) => {}
        Err(e) => tracing::warn!("theme watcher: {e}"),
    })?;
    w.watch(dir, notify::RecursiveMode::Recursive)?;
    Ok(w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cherry_blossom_parses_and_validates() {
        let t = parse(include_str!("../../../themes/cherry-blossom/theme.toml")).unwrap();
        assert_eq!(t.theme.name, "Cherry Blossom");
        assert_eq!(t.runes.particle, Particle::Petals);
        assert_eq!(t.runes.page.inks[0], t.runes.page.ink_accent);
        assert!(validate(&t, None).is_empty(), "{:?}", validate(&t, None));
    }

    /// Every theme names a sound pack and music that exist; the built-in
    /// theme's files are inside Hearth.
    #[test]
    fn theme_sounds_resolve() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes");
        for (name, pack) in [("default", "Embers"), ("winter-ice", "Frost"), ("cherry-blossom", "Petals")] {
            let dir = root.join(name);
            let t = parse(&std::fs::read_to_string(dir.join(FILE)).unwrap()).unwrap();
            assert_eq!(t.sounds.pack_name, pack);
            assert!(validate(&t, Some(&dir)).is_empty(), "{name}: {:?}", validate(&t, Some(&dir)));
            for s in SOUND_NAMES {
                assert!(matches!(sound_file(Some(&dir), &t.sounds.pack, s), Some(ThemeFile::Path(_))), "{name}: {s}");
            }
            assert!(!t.sounds.music.is_empty());
        }
        let b = Loaded::builtin();
        for s in SOUND_NAMES {
            assert!(matches!(sound_file(None, &b.theme.sounds.pack, s), Some(ThemeFile::Builtin(..))), "built-in {s}");
        }
        assert!(matches!(theme_file(None, &b.theme.sounds.music[0]), Some(ThemeFile::Builtin(..))));
        // A theme without its own music folder falls back to the built-in
        // track; a path that leaves the folder is refused.
        assert!(theme_file(Some(&root.join("winter-ice")), "Morning-Light/Morning-Light.mp3").is_some());
        assert!(theme_file(None, "../secret.mp3").is_none());
        let bad = parse("[sounds]\nmusic = [\"../x.mp3\", \"tune.flac\"]").unwrap();
        assert_eq!(validate(&bad, None).len(), 2);
    }

    #[test]
    fn winter_ice_parses_and_validates() {
        let t = parse(include_str!("../../../themes/winter-ice/theme.toml")).unwrap();
        assert_eq!(t.theme.name, "Winter Ice");
        assert_eq!(t.runes.stone_shape, StoneShape::Diamond);
        assert!(t.runes.ley_lines);
        assert_eq!(t.runes.particle, Particle::Snow);
        assert_eq!(t.runes.accent, Rgba::parse("#8fe3d6").unwrap());
        assert!(validate(&t, None).is_empty(), "{:?}", validate(&t, None));
        assert_eq!(t.runes.page.inks[0], t.runes.page.ink_accent, "its own ink comes first");
        let d = parse("").unwrap();
        assert_eq!(d.runes.page.inks.iter().map(|c| c.hex()).collect::<Vec<_>>(), ["#8a4316", "#2b1f15", "#2f5d57", "#5b2a4a"], "the spec's swatches");
        assert!(!validate(&parse("[runes.page]\ninks = []").unwrap(), None).is_empty());
        assert_eq!((d.runes.stone_shape, d.runes.ley_lines), (StoneShape::Circle, false), "default stays the hearth look");
    }

    #[test]
    fn runes_defaults_and_overrides() {
        let t = parse("").unwrap();
        assert_eq!(t.runes.accent, Rgba::parse("#ff9a3c").unwrap());
        assert_eq!(t.runes.glow_strength, GlowStrength::Warm);
        assert!(t.runes.glow && t.runes.embers);
        assert_eq!(t.runes.page.parchment, Rgba::parse("#e9dcc0").unwrap());
        // A cold variant: two lines change the accent and the page ink.
        let cold = parse("[runes]\naccent = \"#8fe3d6\"\nparticle = \"snow\"\n[runes.page]\nink = \"#101010\"\n").unwrap();
        assert_eq!(cold.runes.accent, Rgba::parse("#8fe3d6").unwrap());
        assert_eq!(cold.runes.particle, Particle::Snow);
        assert_eq!(cold.runes.page.ink, Rgba::parse("#101010").unwrap());
        assert_eq!(cold.runes.page.parchment, t.runes.page.parchment, "the rest keeps the default");
        // Mistakes are reported, not ignored.
        assert!(parse("[runes]\naccnt = \"#fff\"").unwrap_err().contains("accnt"));
        assert!(parse("[runes]\nglow_strength = \"nuclear\"").is_err());
        assert!(parse("[runes.page]\ninc = \"#fff\"").is_err());
        let odd = parse("[runes]\nglyph_set = \"mine\"").unwrap();
        assert!(validate(&odd, None).iter().any(|e| e.contains("glyph_set")));
        assert_eq!(GlowStrength::ALL.iter().map(|g| GlowStrength::parse(g.name())).collect::<Vec<_>>(), GlowStrength::ALL.map(Some));
    }

    #[test]
    fn builtin_theme_parses_and_validates() {
        let l = Loaded::builtin();
        assert!(validate(&l.theme, None).is_empty());
        assert_eq!(l.theme.console.layout, Layout::HomeTiles);
        assert_eq!(l.theme.colors.text, Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 });
    }

    #[test]
    fn short_theme_keeps_defaults() {
        let t = parse("[colors]\naccent = \"#00ff0080\"\n").unwrap();
        assert_eq!(t.colors.accent, Rgba { r: 0.0, g: 1.0, b: 0.0, a: 128.0 / 255.0 });
        assert_eq!(t.console.focus_scale, 1.5);
    }

    #[test]
    fn typos_and_bad_values_are_readable() {
        let e = parse("[colors]\nacent = \"#fff\"\n").unwrap_err();
        assert!(e.contains("unknown key `acent` in [colors]"), "{e}");
        let e = parse("[colours]\n").unwrap_err();
        assert!(e.contains("unknown section [colours]"), "{e}");
        let e = parse("[colors]\naccent = \"orange\"\n").unwrap_err();
        assert!(e.contains("must start with #"), "{e}");
        let e = parse("[console]\nfocus_scale = \n").unwrap_err();
        assert!(e.starts_with("line 2, column 15: "), "{e}");
        assert!(!e.contains('\n'), "{e}");
        let t = parse("[console]\nfocus_scale = 3.0\nbackground = \"image\"\n").unwrap();
        let p = validate(&t, None);
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(p[0].contains("focus_scale = 3 is outside 1 to 2"));
    }

    #[test]
    fn loads_a_pack_with_its_background() {
        let data = tempfile::tempdir().unwrap();
        let dir = theme_dir(data.path(), "night");
        std::fs::create_dir_all(dir.join("backgrounds")).unwrap();
        std::fs::write(dir.join("backgrounds/sky.png"), b"png").unwrap();
        std::fs::write(
            dir.join(FILE),
            "[console]\nbackground = \"image\"\nbackground_image = \"backgrounds/sky.png\"\n",
        )
        .unwrap();
        let l = load(data.path(), "night").unwrap();
        assert_eq!(l.background_image(), Some(dir.join("backgrounds/sky.png")));
        std::fs::write(dir.join(FILE), "[console]\nbackground_image = \"../../x.png\"\nbackground = \"image\"\n").unwrap();
        assert!(matches!(load(data.path(), "night"), Err(ThemeError::Invalid { .. })));
        // "default" with no folder is the built-in theme; other names must exist.
        assert!(load(data.path(), "default").unwrap().dir.is_none());
        let e = load(data.path(), "missing").unwrap_err();
        assert!(matches!(e, ThemeError::Read { .. }));
        assert!(e.to_string().starts_with("themes/missing/theme.toml: "), "{e}");
    }

    #[test]
    fn watcher_sees_a_save() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let _w = watch(dir.path(), move || {
            let _ = tx.send(());
        })
        .unwrap();
        std::fs::write(dir.path().join(FILE), "[theme]\n").unwrap();
        assert!(rx.recv_timeout(std::time::Duration::from_secs(5)).is_ok());
    }
}
