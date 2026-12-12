//! me3 (github.com/garyttierney/me3, MIT/Apache-2.0): the mod loader for
//! FromSoftware games. Hearth runs its Windows build inside Proton, the way
//! Windows users start it (`me3.exe launch -p <profile>.me3`, the
//! release's own `launch-*-mods.bat`), and writes the profile from the
//! player's Hearth mods.
//!
//! Facts (me3 v0.13.0 source, checked 2026-12-11):
//! - games, Steam app ids and exes: `crates/mod-protocol/src/game.rs`;
//! - profile format: `schemas/mod-profile.json` (`profileVersion = "v1"`,
//!   `[[supports]] game`, `[[packages]] id/path/load_after`,
//!   `[[natives]] path`);
//! - the package scanned last wins for the same file
//!   (`mod-host-assets/src/mapping.rs`, `vfs_map.insert`), so Hearth chains
//!   `load_after` to keep its own order: lower in the list wins;
//! - with `--exe-path` the Windows CLI starts that exe directly (no Steam
//!   lookup, `launch.rs` `GameExecutable::Custom` + `DirectLaunchStrategy`);
//! - me3 keeps the game off the official servers unless `start_online`.
//!
//! Project rules: Hearth never writes `disable_arxan` (it neutralises the
//! games' Arxan anti-tamper protection) and never `start_online`.

use std::path::Path;

/// A game me3 supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Me3Game {
    /// me3's name for it (`--game`, `[[supports]] game`).
    pub name: &'static str,
    pub appid: u32,
    /// The game's exe, relative to its Steam folder.
    pub exe: &'static str,
}

pub const GAMES: &[Me3Game] = &[
    Me3Game { name: "darksouls3", appid: 374320, exe: "Game/DarkSoulsIII.exe" },
    Me3Game { name: "sekiro", appid: 814380, exe: "sekiro.exe" },
    Me3Game { name: "eldenring", appid: 1245620, exe: "Game/eldenring.exe" },
    Me3Game { name: "armoredcore6", appid: 1888160, exe: "Game/armoredcore6.exe" },
    Me3Game { name: "nightreign", appid: 2622380, exe: "Game/nightreign.exe" },
];

pub fn for_appid(appid: u32) -> Option<&'static Me3Game> {
    GAMES.iter().find(|g| g.appid == appid)
}

/// The GitHub release asset Hearth installs.
pub const RELEASE_ASSET: &str = "me3-windows-amd64.zip";
pub const RELEASES_API: &str = "https://api.github.com/repos/garyttierney/me3/releases/latest";

/// A Unix path as Wine sees it (`Z:` is `/`).
pub fn wine_path(p: &Path) -> String {
    format!("Z:{}", p.display()).replace('/', "\\")
}

fn toml_str(s: &str) -> String {
    // Literal strings cannot hold `'`; fall back to an escaped basic string.
    if s.contains('\'') || s.contains('\n') { format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")) } else { format!("'{s}'") }
}

/// DLLs that are other mod loaders, not mods: never loaded as natives.
fn is_loader_dll(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l == "dinput8.dll" || l.starts_with("modengine") || l.starts_with("me3")
}

/// One enabled Hearth mod for the profile: its id and the folder that
/// maps onto the game folder.
pub struct ProfileMod<'a> {
    pub id: &'a str,
    pub root: &'a Path,
}

/// The folder of a mod that holds the game files: ModEngine-style
/// archives keep them under `mod/`.
pub fn package_dir(root: &Path) -> std::path::PathBuf {
    let m = crate::fomod::resolve_ci(root, "mod").filter(|p| p.is_dir());
    match m {
        Some(m) if std::fs::read_dir(root).map(|rd| rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).count()).unwrap_or(0) == 1 => m,
        _ => root.to_path_buf(),
    }
}

/// The `.me3` profile for `game` from the enabled mods, in Hearth's order
/// (later wins). Packages: each mod's game folder; natives: DLLs at its
/// top (other loaders' DLLs left out). Paths as Wine sees them.
pub fn profile(game: &Me3Game, mods: &[ProfileMod]) -> String {
    let mut s = String::from("# Written by Hearth from your mod list; Hearth rewrites it before every Play.\nprofileVersion = \"v1\"\n\n[[supports]]\ngame = ");
    s.push_str(&toml_str(game.name));
    s.push('\n');
    let mut prev: Option<String> = None;
    for m in mods {
        let dir = package_dir(m.root);
        let has_files = crate::walk(&dir).iter().any(|r| !r.to_ascii_lowercase().ends_with(".dll") || r.contains('/'));
        if has_files {
            s.push_str(&format!("\n[[packages]]\nid = {}\npath = {}\n", toml_str(m.id), toml_str(&wine_path(&dir))));
            if let Some(p) = &prev {
                s.push_str(&format!("load_after = [{{ id = {}, optional = true }}]\n", toml_str(p)));
            }
            prev = Some(m.id.to_owned());
        }
        let mut dlls: Vec<String> = std::fs::read_dir(m.root)
            .map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.to_ascii_lowercase().ends_with(".dll") && !is_loader_dll(n)).collect())
            .unwrap_or_default();
        dlls.sort();
        for d in dlls {
            s.push_str(&format!("\n[[natives]]\npath = {}\n", toml_str(&wine_path(&m.root.join(d)))));
        }
    }
    s
}

/// Options in a profile that Hearth will not run (project rules): the
/// player is told instead.
pub fn refused_options(profile_text: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    for line in profile_text.lines().map(str::trim) {
        let key = line.split('=').next().unwrap_or("").trim();
        if key == "disable_arxan" && line.contains("true") {
            out.push("disable_arxan (turns off the game's anti-tamper protection)");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn games_and_wine_paths() {
        assert_eq!(for_appid(374320).unwrap().name, "darksouls3");
        assert_eq!(for_appid(1245620).unwrap().exe, "Game/eldenring.exe");
        assert!(for_appid(489830).is_none());
        assert_eq!(wine_path(Path::new("/mnt/tank/A B/x.exe")), "Z:\\mnt\\tank\\A B\\x.exe");
    }

    #[test]
    fn profile_keeps_hearth_order_and_skips_loader_dlls() {
        let t = tempfile::tempdir().unwrap();
        let a = t.path().join("a");
        std::fs::create_dir_all(a.join("mod/parts")).unwrap();
        std::fs::write(a.join("mod/parts/x.dcx"), "x").unwrap();
        let b = t.path().join("b");
        std::fs::create_dir_all(b.join("chr")).unwrap();
        std::fs::write(b.join("chr/c.dcx"), "c").unwrap();
        std::fs::write(b.join("Coop.dll"), "MZ").unwrap();
        std::fs::write(b.join("dinput8.dll"), "MZ").unwrap();
        let g = for_appid(374320).unwrap();
        let p = profile(g, &[ProfileMod { id: "a", root: &a }, ProfileMod { id: "b", root: &b }]);
        assert!(p.contains("profileVersion = \"v1\""));
        assert!(p.contains("game = 'darksouls3'"));
        // ModEngine-style `mod/` folder is the package.
        assert!(p.contains(&format!("path = '{}'", wine_path(&a.join("mod")))));
        assert!(p.contains(&format!("id = 'b'\npath = '{}'\nload_after = [{{ id = 'a', optional = true }}]", wine_path(&b))));
        assert!(p.contains(&format!("[[natives]]\npath = '{}'", wine_path(&b.join("Coop.dll")))));
        assert!(!p.contains("dinput8"));
        assert!(!p.contains("disable_arxan") && !p.contains("start_online"));
        assert_eq!(refused_options("disable_arxan = true\n"), ["disable_arxan (turns off the game's anti-tamper protection)"]);
        assert!(refused_options("disable_arxan = false").is_empty());
    }
}
