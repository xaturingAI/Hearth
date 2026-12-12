//! Script extenders and other mod loaders that start *instead of* the
//! game's exe (SKSE64, F4SE, SFSE, ...).
//!
//! Facts per loader come from each project's official page and readme
//! (checked 2026-12-11):
//! - skse.silverlock.org: "Current Anniversary Edition build 2.3.1 (game
//!   version 1.7.104)" → Nexus skyrimspecialedition mod 30379; VR build
//!   2.0.12 (game 1.4.15) as a direct .7z; readme: the .dll/.exe go next to
//!   SkyrimSE.exe, `Data/Scripts/*.pex` into `Data/Scripts`, `src/` is for
//!   programmers; start the game with `skse64_loader.exe`.
//! - f4se.silverlock.org: "Fallout 4 runtime 1.11.240 - build: 0.7.9" →
//!   Nexus fallout4 mod 42147; VR runtime 1.2.72 as a direct .7z.
//! - sfse.silverlock.org: "Current build 0.2.21 (game version 1.16.244)"
//!   → Nexus starfield mod 106.
//!
//! The runtime a build supports is in its dll name: `skse64_1_7_104.dll` =
//! game 1.7.104. The game's own version is in its exe (PE version).
//! Hearth installs these as game-folder mods ([`crate::Mod::game_dir`]),
//! so turning them off or "vanilla" removes every file exactly.

use std::path::{Path, PathBuf};

/// One loader Hearth knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Loader {
    pub id: &'static str,
    pub name: &'static str,
    /// Steam appids of the games it is for.
    pub appids: &'static [u32],
    /// The game's exe (its version is checked against the loader's).
    pub game_exe: &'static str,
    /// Exes Steam starts for the game, which the loader replaces.
    pub replaces: &'static [&'static str],
    pub loader_exe: &'static str,
    /// Runtime dll name: `<prefix><major>_<minor>_<build>.dll`.
    pub dll_prefix: &'static str,
    /// Official page (versions, and the download for builds not on Nexus).
    pub page: &'static str,
    /// Where the current build is downloaded: Nexus (game domain, mod id).
    pub nexus: Option<(&'static str, u64)>,
}

pub const LOADERS: &[Loader] = &[
    Loader {
        id: "skse64",
        name: "Skyrim Script Extender (SKSE64)",
        appids: &[489830],
        game_exe: "SkyrimSE.exe",
        replaces: &["SkyrimSELauncher.exe", "SkyrimSE.exe"],
        loader_exe: "skse64_loader.exe",
        dll_prefix: "skse64_",
        page: "https://skse.silverlock.org/",
        nexus: Some(("skyrimspecialedition", 30379)),
    },
    Loader {
        id: "sksevr",
        name: "Skyrim Script Extender VR (SKSEVR)",
        appids: &[611670],
        game_exe: "SkyrimVR.exe",
        replaces: &["SkyrimVR.exe"],
        loader_exe: "sksevr_loader.exe",
        dll_prefix: "sksevr_",
        page: "https://skse.silverlock.org/",
        nexus: None,
    },
    Loader {
        id: "f4se",
        name: "Fallout 4 Script Extender (F4SE)",
        appids: &[377160],
        game_exe: "Fallout4.exe",
        replaces: &["Fallout4Launcher.exe", "Fallout4.exe"],
        loader_exe: "f4se_loader.exe",
        dll_prefix: "f4se_",
        page: "https://f4se.silverlock.org/",
        nexus: Some(("fallout4", 42147)),
    },
    Loader {
        id: "f4sevr",
        name: "Fallout 4 Script Extender VR (F4SEVR)",
        appids: &[611660],
        game_exe: "Fallout4VR.exe",
        replaces: &["Fallout4VR.exe"],
        loader_exe: "f4sevr_loader.exe",
        dll_prefix: "f4sevr_",
        page: "https://f4se.silverlock.org/",
        nexus: None,
    },
    Loader {
        id: "sfse",
        name: "Starfield Script Extender (SFSE)",
        appids: &[1716740],
        game_exe: "Starfield.exe",
        replaces: &["Starfield.exe"],
        loader_exe: "sfse_loader.exe",
        dll_prefix: "sfse_",
        page: "https://sfse.silverlock.org/",
        nexus: Some(("starfield", 106)),
    },
];

pub fn for_appid(appid: u32) -> Option<&'static Loader> {
    LOADERS.iter().find(|l| l.appids.contains(&appid))
}

/// What is in the game folder now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub loader: &'static Loader,
    /// Path of the loader exe, when present.
    pub loader_path: Option<PathBuf>,
    /// Game runtimes the installed dlls are for (`1.7.104`).
    pub runtimes: Vec<String>,
    /// The game exe's version (`1.7.104.0`).
    pub game_version: Option<String>,
    /// The extender's own version (loader exe PE version), when it has one.
    pub version: Option<String>,
}

impl Status {
    pub fn installed(&self) -> bool {
        self.loader_path.is_some() && !self.runtimes.is_empty()
    }

    /// The installed build supports the installed game. `None` when either
    /// version is unknown.
    pub fn matches_game(&self) -> Option<bool> {
        let g = self.game_version.as_deref()?;
        if self.runtimes.is_empty() {
            return None;
        }
        Some(self.runtimes.iter().any(|r| same_runtime(r, g)))
    }

    /// A plain-words line for the UI.
    pub fn summary(&self) -> String {
        let game = self.game_version.as_deref().map(short_version).unwrap_or_else(|| "unknown".into());
        if !self.installed() {
            let half = if self.loader_path.is_some() { format!(" ({} is there but its runtime dll is missing)", self.loader.loader_exe) } else { String::new() };
            return format!("{} is not installed{half}. Game version {game}.", self.loader.name);
        }
        let built = self.runtimes.join(", ");
        let v = self.version.as_deref().map(|v| format!(" {}", build_version(v))).unwrap_or_default();
        match self.matches_game() {
            Some(true) => format!("{}{v} is installed, built for game {built}: matches your game ({game}).", self.loader.name),
            Some(false) => format!("{}{v} is built for game {built}, but your game is {game}: get the build for {game} (or the game will start without it, or crash).", self.loader.name),
            None => format!("{}{v} is installed (built for game {built}); the game's version is unknown.", self.loader.name),
        }
    }
}

/// `1.7.104.0` → `1.7.104` (what the extenders print).
pub fn short_version(v: &str) -> String {
    let parts: Vec<&str> = v.split('.').collect();
    if parts.len() == 4 && parts[3] == "0" { parts[..3].join(".") } else { v.to_owned() }
}

/// An extender's own version from its loader exe: silverlock builds store
/// `0.2.3.1` for build 2.3.1 (and `0.0.7.9` for F4SE 0.7.9).
pub fn build_version(v: &str) -> String {
    let parts: Vec<&str> = v.split('.').collect();
    if parts.len() == 4 && parts[0] == "0" { parts[1..].join(".") } else { v.to_owned() }
}

/// Runtime `1.7.104` against game version `1.7.104.0`: the first three
/// parts decide (F4SE page: "You can ignore any part of the version number
/// after those components").
pub fn same_runtime(runtime: &str, game: &str) -> bool {
    let a: Vec<u32> = runtime.split('.').filter_map(|x| x.parse().ok()).collect();
    let b: Vec<u32> = game.split('.').filter_map(|x| x.parse().ok()).collect();
    a.len() >= 3 && b.len() >= 3 && a[..3] == b[..3]
}

/// Runtime from a dll name: `skse64_1_7_104.dll` → `1.7.104`.
pub fn runtime_of(dll_prefix: &str, name: &str) -> Option<String> {
    let l = name.to_ascii_lowercase();
    let rest = l.strip_prefix(dll_prefix)?.strip_suffix(".dll")?;
    let parts: Vec<&str> = rest.split('_').collect();
    (parts.len() >= 3 && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))).then(|| parts.join("."))
}

/// Looks at the game folder.
pub fn status(loader: &'static Loader, game_dir: &Path) -> Status {
    let names: Vec<String> = std::fs::read_dir(game_dir).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    let find = |n: &str| names.iter().find(|x| x.eq_ignore_ascii_case(n)).map(|x| game_dir.join(x));
    let loader_path = find(loader.loader_exe);
    let mut runtimes: Vec<String> = names.iter().filter_map(|n| runtime_of(loader.dll_prefix, n)).collect();
    runtimes.sort();
    let game_version = find(loader.game_exe).and_then(|p| crate::loot::pe_version(&p)).map(|(file, _)| file);
    let version = loader_path.as_deref().and_then(crate::loot::pe_version).map(|(file, _)| file);
    Status { loader, loader_path, runtimes, game_version, version }
}

/// The current build on the official page for the game's Steam version:
/// (build, game version). Reads the page's own words, e.g. "Current
/// Anniversary Edition build 2.3.1 (game version 1.7.104)" or "Fallout 4
/// runtime 1.11.240 - build: 0.7.9".
pub fn current_build(loader: &Loader, page_html: &str) -> Option<(String, String)> {
    let text = page_html.replace(['\n', '\r'], " ");
    let pats: &[&str] = match loader.id {
        "skse64" => &[r"Current Anniversary Edition build ([0-9.]+) \(game version ([0-9.]+)\)"],
        "sksevr" => &[r"Current VR build ([0-9.]+) \(game version ([0-9.]+)\)"],
        "sfse" => &[r"Current build ([0-9.]+) \(game version ([0-9.]+)\)"],
        "f4se" => &[r"Fallout 4 runtime ([0-9.]+)</u> - build: ([0-9.]+)"],
        "f4sevr" => &[r"Fallout 4 VR runtime ([0-9.]+)</u> - build: ([0-9.]+)"],
        _ => &[],
    };
    for p in pats {
        let re = regex::Regex::new(p).ok()?;
        if let Some(c) = re.captures(&text) {
            let (a, b) = (c[1].to_owned(), c[2].to_owned());
            // F4SE pages say runtime first.
            return Some(if loader.id.starts_with("f4se") { (b, a) } else { (a, b) });
        }
    }
    None
}

/// Every (build, game version) pair the official page lists for this
/// loader's store version (Steam; GOG/VR/Epic lines left out), newest
/// first as the page lists them.
pub fn builds(loader: &Loader, page_html: &str) -> Vec<(String, String)> {
    let text = page_html.replace(['\n', '\r'], " ");
    let mut out = Vec::new();
    let mut push = |b: &str, g: &str| {
        let x = (b.to_owned(), g.to_owned());
        if !out.contains(&x) {
            out.push(x);
        }
    };
    match loader.id {
        "skse64" | "sksevr" | "sfse" => {
            let re = regex::Regex::new(r"Current ([A-Za-z ]*?)build ([0-9.]+) \(game version ([0-9.]+)\)").expect("static regex");
            for c in re.captures_iter(&text) {
                let what = c[1].to_ascii_lowercase();
                let vr = what.contains("vr");
                let other_store = what.contains("gog") || what.contains("epic");
                if (loader.id == "sksevr") == vr && !other_store {
                    push(&c[2], &c[3]);
                }
            }
        }
        "f4se" | "f4sevr" => {
            let re = regex::Regex::new(r"Fallout 4 (VR )?runtime ([0-9.]+)</u> - build: ([0-9.]+)").expect("static regex");
            for c in re.captures_iter(&text) {
                if (loader.id == "f4sevr") == c.get(1).is_some() {
                    push(&c[3], &c[2]);
                }
            }
        }
        _ => {}
    }
    out
}

/// The build for the game version the player has (the first three parts
/// decide), else the newest the page lists.
pub fn build_for_game(builds: &[(String, String)], game_version: Option<&str>) -> Option<(String, String)> {
    game_version.and_then(|g| builds.iter().find(|(_, gv)| same_runtime(gv, g))).or(builds.first()).cloned()
}

/// A file on the loader's Nexus page: (file id, name, version, category).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NexusFile {
    pub file_id: u64,
    pub name: String,
    pub version: String,
    pub category: String,
}

/// The Nexus file of `build` for Steam (not the GOG/Epic/VR uploads):
/// MAIN before OLD_VERSION; ARCHIVED never.
pub fn pick_nexus_file<'a>(files: &'a [NexusFile], build: &str) -> Option<&'a NexusFile> {
    let other_store = |n: &str| {
        let l = n.to_ascii_lowercase();
        l.contains("gog") || l.contains("epic") || l.contains(" vr")
    };
    let rank = |c: &str| match c {
        "MAIN" => Some(0),
        "OLD_VERSION" => Some(1),
        _ => None,
    };
    files.iter().filter(|f| f.version.trim() == build && !other_store(&f.name)).filter_map(|f| rank(&f.category).map(|r| (r, f))).min_by_key(|(r, _)| *r).map(|(_, f)| f)
}

/// A direct download on the official page (builds that are not on Nexus):
/// the first `.7z` link after the "current build" line.
pub fn direct_link(loader: &Loader, page_html: &str) -> Option<String> {
    let anchor = match loader.id {
        "sksevr" => "Current VR build",
        "f4sevr" => "Fallout 4 VR runtime",
        _ => return None,
    };
    let at = page_html.find(anchor)?;
    let re = regex::Regex::new(r#"href="([^"]+\.7z)""#).ok()?;
    let link = re.captures(&page_html[at..])?.get(1)?.as_str().to_owned();
    Some(if link.starts_with("http") { link } else { format!("{}{}", loader.page, link.trim_start_matches("./")) })
}

/// Checks an unpacked extender archive and finds the folder that maps
/// onto the game folder (the one holding the loader exe). Returns that
/// folder, relative to `staging`.
pub fn archive_root(loader: &Loader, staging: &Path) -> Result<String, String> {
    for rel in crate::walk(staging) {
        let p = Path::new(&rel);
        if p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(loader.loader_exe)) {
            return Ok(p.parent().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default());
        }
    }
    Err(format!("this archive has no {}: it is not {}", loader.loader_exe, loader.name))
}

/// Files of an extender archive that are not for the game: `src/` (source
/// for programmers, readme) and the readme/whatsnew texts stay in staging.
pub fn is_extra(rel: &str) -> bool {
    let l = rel.to_ascii_lowercase();
    l.starts_with("src/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtimes_versions_and_pages() {
        assert_eq!(runtime_of("skse64_", "skse64_1_7_104.dll").as_deref(), Some("1.7.104"));
        assert_eq!(runtime_of("skse64_", "skse64_loader.exe"), None);
        assert_eq!(runtime_of("skse64_", "skse64_steam_loader.dll"), None);
        assert_eq!(runtime_of("f4se_", "F4SE_1_11_240.DLL").as_deref(), Some("1.11.240"));
        assert!(same_runtime("1.7.104", "1.7.104.0"));
        assert!(!same_runtime("1.6.1170", "1.7.104.0"));
        assert_eq!(short_version("1.7.104.0"), "1.7.104");
        assert_eq!(build_version("0.2.3.1"), "2.3.1");
        assert_eq!(build_version("0.0.7.9"), "0.7.9");
        let skse = for_appid(489830).unwrap();
        // The page's own lines (skse.silverlock.org, 2026-12-11).
        let page = "<p>Current Anniversary Edition build 2.3.1 (game version 1.7.104):\n <a href=\"https://www.nexusmods.com/skyrimspecialedition/mods/30379?tab=files\">Nexus</a></p>\n<p>Current VR build 2.0.12 (game version 1.4.15): <a href=\"https://skse.silverlock.org/beta/sksevr_2_00_12.7z\">Download 7z File</a>";
        assert_eq!(current_build(skse, page), Some(("2.3.1".into(), "1.7.104".into())));
        let vr = for_appid(611670).unwrap();
        assert_eq!(current_build(vr, page), Some(("2.0.12".into(), "1.4.15".into())));
        assert_eq!(direct_link(vr, page).as_deref(), Some("https://skse.silverlock.org/beta/sksevr_2_00_12.7z"));
        let f4 = for_appid(377160).unwrap();
        let fpage = "<p class=\"p1\"><u>Fallout 4 runtime 1.11.240</u> - build: 0.7.9 - <a href=\"x\">nexus</a>\n<p class=\"p1\"><u>Fallout 4 VR runtime 1.2.72</u> - build: 0.6.21 - <a href=\"beta/f4sevr_0_6_21.7z\">7z archive</a>";
        assert_eq!(current_build(f4, fpage), Some(("0.7.9".into(), "1.11.240".into())));
        assert_eq!(direct_link(for_appid(611660).unwrap(), fpage).as_deref(), Some("https://f4se.silverlock.org/beta/f4sevr_0_6_21.7z"));
    }

    #[test]
    fn builds_for_the_players_game_and_the_nexus_file() {
        let skse = for_appid(489830).unwrap();
        let page = "<p>Current Anniversary Edition build 2.3.1 (game version 1.7.104):</p><p>Current GOG Anniversary Edition build 2.2.6 (game version 1.6.1179):</p><p>Current Special Edition build 2.0.20 (game version 1.5.97):</p><p>Current VR build 2.0.12 (game version 1.4.15):</p>";
        let b = builds(skse, page);
        assert_eq!(b, [("2.3.1".to_owned(), "1.7.104".to_owned()), ("2.0.20".into(), "1.5.97".into())]);
        assert_eq!(builds(for_appid(611670).unwrap(), page), [("2.0.12".to_owned(), "1.4.15".to_owned())]);
        assert_eq!(build_for_game(&b, Some("1.7.104.0")).unwrap().0, "2.3.1");
        // A downgraded game gets its own build.
        assert_eq!(build_for_game(&b, Some("1.5.97.0")).unwrap().0, "2.0.20");
        assert_eq!(build_for_game(&b, Some("9.9.9.0")).unwrap().0, "2.3.1");
        let f4 = for_appid(377160).unwrap();
        let fpage = "<u>Fallout 4 runtime 1.11.240</u> - build: 0.7.9 - <u>Fallout 4 runtime 1.10.984</u> - build: 0.7.2 - <u>Fallout 4 VR runtime 1.2.72</u> - build: 0.6.21";
        let fb = builds(f4, fpage);
        assert_eq!(fb[0], ("0.7.9".to_owned(), "1.11.240".to_owned()));
        assert_eq!(build_for_game(&fb, Some("1.10.984.0")).unwrap().0, "0.7.2");
        // The files Nexus lists for SKSE (2026-12-11, abridged).
        let f = |id, name: &str, v: &str, c: &str| NexusFile { file_id: id, name: name.into(), version: v.into(), category: c.into() };
        let files = [
            f(795992, "Skyrim Script Extender (SKSE64) Steam", "2.3.1", "MAIN"),
            f(470991, "Skyrim Script Extender (SKSE64) GOG", "2.2.6", "MAIN"),
            f(233411, "Skyrim Script Extender (SKSE64)", "2.0.20", "OLD_VERSION"),
            f(795963, "Skyrim Script Extender (SKSE64) Steam", "2.3.1", "ARCHIVED"),
        ];
        assert_eq!(pick_nexus_file(&files, "2.3.1").unwrap().file_id, 795992);
        assert_eq!(pick_nexus_file(&files, "2.0.20").unwrap().file_id, 233411);
        assert!(pick_nexus_file(&files, "2.2.6").is_none());
    }

    #[test]
    fn status_of_a_game_folder() {
        let t = tempfile::tempdir().unwrap();
        let skse = for_appid(489830).unwrap();
        let s = status(skse, t.path());
        assert!(!s.installed());
        std::fs::write(t.path().join("skse64_loader.exe"), b"MZ").unwrap();
        std::fs::write(t.path().join("skse64_1_6_1170.dll"), b"MZ").unwrap();
        let s = status(skse, t.path());
        assert!(s.installed());
        assert_eq!(s.runtimes, ["1.6.1170"]);
        assert_eq!(s.matches_game(), None);
        let s = Status { game_version: Some("1.7.104.0".into()), ..s };
        assert_eq!(s.matches_game(), Some(false));
        assert!(s.summary().contains("built for game 1.6.1170, but your game is 1.7.104"));
    }

    #[test]
    fn archive_root_finds_the_loader() {
        let t = tempfile::tempdir().unwrap();
        let r = t.path().join("skse64_2_03_01");
        std::fs::create_dir_all(r.join("Data/Scripts")).unwrap();
        std::fs::create_dir_all(r.join("src/skse64")).unwrap();
        std::fs::write(r.join("skse64_loader.exe"), b"MZ").unwrap();
        std::fs::write(r.join("Data/Scripts/actor.pex"), b"x").unwrap();
        assert_eq!(archive_root(for_appid(489830).unwrap(), t.path()).unwrap(), "skse64_2_03_01");
        assert!(archive_root(for_appid(377160).unwrap(), t.path()).is_err());
        assert!(is_extra("src/skse64/x.cpp") && !is_extra("Data/Scripts/actor.pex"));
    }
}
