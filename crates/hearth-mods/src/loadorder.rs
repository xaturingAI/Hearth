//! How each Bethesda game stores its load order and active plugins.
//!
//! From libloadorder's documentation book (github.com/Ortham/libloadorder,
//! `doc/src/load_order_mechanisms.md`, `active_plugins.md`,
//! `textfile_standard.md`, `plugin_types.md`, read 2026-12-10; Hearth's
//! own code):
//! - **Asterisk** (Skyrim SE/VR, Fallout 4): `plugins.txt` lists plugins in
//!   load order; `*Name.esp` is active, a line without `*` is installed but
//!   off. Official plugins (base game, DLC, Creation Club) are hardcoded.
//! - **Textfile** (Skyrim): `plugins.txt` lists the active plugins,
//!   `loadorder.txt` (UTF-8, next to it) the order of all plugins, main
//!   master first, masters before other plugins.
//! - **Timestamp** (Oblivion, Fallout 3, Fallout: New Vegas): the order is
//!   the plugins' modification times (earliest first); `plugins.txt` lists
//!   the active plugins.
//! - **Ini** (Morrowind): order by modification times too; the active
//!   plugins are `GameFile<n>=Name` lines in the `[Game Files]` section of
//!   `Morrowind.ini` in the game folder (libloadorder docs; key format as
//!   OpenMW's `mwiniimporter` reads it). The rest of the ini is kept.
//!
//! `plugins.txt` is Windows-1252; a name it cannot represent cannot be
//! activated (reported, skipped). Masters: the master flag decides in
//! Oblivion/Skyrim/Fallout 3/NV (extension ignored); in Skyrim SE and
//! Fallout 4 also the `.esm`/`.esl` extension.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Asterisk,
    Textfile,
    Timestamp,
    Ini,
    /// OpenMW: `content=` lines of openmw.cfg ([`crate::openmw`]).
    OpenMw,
}

/// One Bethesda game.
pub struct GameDef {
    pub appid: u32,
    /// Folder under `AppData/Local` holding `plugins.txt`.
    pub appdata: &'static str,
    /// Plugins always loaded first, in this order (when installed).
    pub base: &'static [&'static str],
    pub method: Method,
    /// Creation Club list in the game folder (implicitly active plugins).
    pub ccc: Option<&'static str>,
    /// Folder plugins live in (and mods go into), relative to the game.
    pub data: &'static str,
    /// Plugins with an older header version are warned about (×100; LOOT
    /// `getMinimumHeaderVersion`).
    pub min_header: u32,
    /// The game's files are in this subfolder of the install (Nehrim).
    pub subdir: &'static str,
}

// Facts per game (app ids, AppData folders, hardcoded plugins, load order
// method, data folder, minimum header version) as LOOT and libloadorder
// define them (loot `detection/steam.cpp`, `game_settings.cpp`;
// libloadorder `src/game_settings.rs`, read 2026-12-10).
const SKYRIM_SE_BASE: &[&str] = &["Skyrim.esm", "Update.esm", "Dawnguard.esm", "HearthFires.esm", "Dragonborn.esm"];
const FALLOUT4_BASE: &[&str] = &["Fallout4.esm", "DLCRobot.esm", "DLCworkshop01.esm", "DLCCoast.esm", "DLCworkshop02.esm", "DLCworkshop03.esm", "DLCNukaWorld.esm", "DLCUltraHighResolution.esm"];

pub const STARFIELD: u32 = 1716740;

pub const GAMES: &[GameDef] = &[
    // Starfield (libloadorder: hardcoded plugins in this order, asterisk
    // plugins.txt, Starfield.ccc; LOOT: minimum header version 0.96).
    GameDef {
        appid: STARFIELD,
        appdata: "Starfield",
        base: &["Starfield.esm", "Constellation.esm", "OldMars.esm", "ShatteredSpace.esm", "SFBGS003.esm", "SFBGS004.esm", "SFBGS006.esm", "SFBGS007.esm", "SFBGS008.esm", "SFBGS00D.esm", "SFBGS047.esm", "SFBGS050.esm"],
        method: Method::Asterisk,
        ccc: Some("Starfield.ccc"),
        data: "Data",
        min_header: 96,
        subdir: "",
    },
    GameDef { appid: 489830, appdata: "Skyrim Special Edition", base: SKYRIM_SE_BASE, method: Method::Asterisk, ccc: Some("Skyrim.ccc"), data: "Data", min_header: 170, subdir: "" },
    GameDef { appid: 976620, appdata: "Enderal Special Edition", base: SKYRIM_SE_BASE, method: Method::Asterisk, ccc: Some("Skyrim.ccc"), data: "Data", min_header: 170, subdir: "" },
    GameDef {
        appid: 611670,
        appdata: "Skyrim VR",
        base: &["Skyrim.esm", "Update.esm", "Dawnguard.esm", "HearthFires.esm", "Dragonborn.esm", "SkyrimVR.esm"],
        method: Method::Asterisk,
        ccc: None,
        data: "Data",
        min_header: 170,
        subdir: "",
    },
    GameDef { appid: 377160, appdata: "Fallout4", base: FALLOUT4_BASE, method: Method::Asterisk, ccc: Some("Fallout4.ccc"), data: "Data", min_header: 95, subdir: "" },
    GameDef { appid: 611660, appdata: "Fallout4VR", base: &["Fallout4.esm", "Fallout4_VR.esm"], method: Method::Asterisk, ccc: None, data: "Data", min_header: 95, subdir: "" },
    // Skyrim hardcodes only Skyrim.esm (Update.esm is loaded but sorted).
    GameDef { appid: 72850, appdata: "Skyrim", base: &["Skyrim.esm"], method: Method::Textfile, ccc: None, data: "Data", min_header: 94, subdir: "" },
    GameDef { appid: 933480, appdata: "enderal", base: &["Skyrim.esm"], method: Method::Textfile, ccc: None, data: "Data", min_header: 94, subdir: "" },
    GameDef { appid: 22380, appdata: "FalloutNV", base: &["FalloutNV.esm"], method: Method::Timestamp, ccc: None, data: "Data", min_header: 132, subdir: "" },
    GameDef { appid: 22300, appdata: "Fallout3", base: &["Fallout3.esm"], method: Method::Timestamp, ccc: None, data: "Data", min_header: 94, subdir: "" },
    GameDef { appid: 22330, appdata: "Oblivion", base: &["Oblivion.esm"], method: Method::Timestamp, ccc: None, data: "Data", min_header: 80, subdir: "" },
    // Nehrim: an Oblivion total conversion; the Steam install keeps the
    // game in NehrimFiles/.
    GameDef { appid: 1014940, appdata: "Oblivion", base: &["Nehrim.esm"], method: Method::Timestamp, ccc: None, data: "Data", min_header: 80, subdir: "NehrimFiles" },
    // Oblivion Remastered: plugins.txt and loadorder.txt in the data folder.
    GameDef {
        appid: 2623190,
        appdata: "",
        base: &["Oblivion.esm"],
        method: Method::Textfile,
        ccc: None,
        data: "OblivionRemastered/Content/Dev/ObvData/Data",
        min_header: 80,
        subdir: "",
    },
    GameDef { appid: 22320, appdata: "", base: &["Morrowind.esm"], method: Method::Ini, ccc: None, data: "Data Files", min_header: 120, subdir: "" },
];

/// The AppData folder for this install: other stores and Enderal use
/// their own (libloadorder `appdata_folder_name`): GOG installs have
/// `Galaxy64.dll`, Epic ones `EOSSDK-Win64/32-Shipping.dll`, Microsoft
/// Store ones `appxmanifest.xml`; Enderal has `Enderal Launcher.exe`.
pub fn appdata_folder(def: &GameDef, game_dir: &Path) -> String {
    let has = |f: &str| game_dir.join(f).exists();
    let enderal = has("Enderal Launcher.exe");
    match def.appid {
        489830 | 976620 if enderal => if has("Galaxy64.dll") { "Enderal Special Edition GOG" } else { "Enderal Special Edition" }.into(),
        489830 if has("Galaxy64.dll") => "Skyrim Special Edition GOG".into(),
        489830 if has("EOSSDK-Win64-Shipping.dll") => "Skyrim Special Edition EPIC".into(),
        489830 if has("appxmanifest.xml") => "Skyrim Special Edition MS".into(),
        72850 | 933480 if enderal => "enderal".into(),
        377160 if has("appxmanifest.xml") => "Fallout4 MS".into(),
        377160 if has("EOSSDK-Win64-Shipping.dll") => "Fallout4 EPIC".into(),
        22380 if has("EOSSDK-Win32-Shipping.dll") => "FalloutNV_Epic".into(),
        _ => def.appdata.into(),
    }
}

/// Oblivion (and Nehrim) read Plugins.txt from the game folder when
/// `bUseMyGamesDirectory=0` is in `[General]` of Oblivion.ini there
/// (libloadorder `ini.rs`: My Games is used if it is missing or 1).
pub fn oblivion_uses_game_folder(game_dir: &Path) -> bool {
    let Ok(b) = std::fs::read(game_dir.join("Oblivion.ini")) else { return false };
    let mut general = false;
    for l in decode_1252(&b).lines().map(str::trim) {
        if l.starts_with('[') {
            general = l.eq_ignore_ascii_case("[General]");
        } else if general && let Some((k, v)) = l.split_once('=')
            && k.trim().eq_ignore_ascii_case("bUseMyGamesDirectory")
        {
            return v.trim() == "0";
        }
    }
    false
}


/// A Bethesda game started from its own executable or launcher (GOG, Epic
/// or hand-added installs): which game it is, by file name. Script
/// extender loaders count as their game.
pub fn appid_for_exe(file: &str) -> Option<u32> {
    let f = file.to_ascii_lowercase();
    Some(match f.as_str() {
        "skyrimse.exe" | "skyrimselauncher.exe" | "skse64_loader.exe" => 489830,
        "fallout4.exe" | "fallout4launcher.exe" | "f4se_loader.exe" => 377160,
        "tesv.exe" | "skyrimlauncher.exe" | "skse_loader.exe" => 72850,
        "falloutnv.exe" | "falloutnvlauncher.exe" | "nvse_loader.exe" => 22380,
        "fallout3.exe" | "falloutlauncher.exe" | "fose_loader.exe" => 22300,
        "oblivion.exe" | "oblivionlauncher.exe" | "obse_loader.exe" => 22330,
        "morrowind.exe" | "morrowind launcher.exe" | "mwse-update.exe" => 22320,
        "skyrimvr.exe" | "sksevr_loader.exe" => 611670,
        "starfield.exe" | "sfse_loader.exe" => STARFIELD,
        "fallout4vr.exe" | "f4sevr_loader.exe" => 611660,
        "oblivionremastered-win64-shipping.exe" | "oblivionremastered.exe" => 2623190,
        _ => return None,
    })
}

pub fn game(appid: u32) -> Option<&'static GameDef> {
    GAMES.iter().find(|g| g.appid == appid)
}

impl Method {
    /// Does the `.esm`/`.esl` extension make a master (not only the flag)?
    pub fn masters_by_extension(self) -> bool {
        matches!(self, Method::Asterisk | Method::Ini)
    }

    /// Is the order kept in the plugins' modification times?
    pub fn by_time(self) -> bool {
        matches!(self, Method::Timestamp | Method::Ini)
    }

    /// Is the active list a file Hearth writes whole (not a config edited
    /// in place)?
    pub fn replaces_file(self) -> bool {
        !matches!(self, Method::Ini | Method::OpenMw)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub active: bool,
}

/// Windows-1252 bytes 0x80..=0x9F (the rest equals Latin-1).
const CP1252_HIGH: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
];

pub fn decode_1252(b: &[u8]) -> String {
    b.iter().map(|&c| if (0x80..0xA0).contains(&c) { CP1252_HIGH[(c - 0x80) as usize] } else { c as char }).collect()
}

/// `None` if the text has a character Windows-1252 cannot hold.
pub fn encode_1252(s: &str) -> Option<Vec<u8>> {
    s.chars()
        .map(|c| match c as u32 {
            0..=0x7F | 0xA0..=0xFF => Some(c as u8),
            _ => CP1252_HIGH.iter().position(|&h| h == c).map(|i| 0x80 + i as u8),
        })
        .collect()
}

/// Entries of a `plugins.txt` (comments and blank lines skipped), or the
/// `[Game Files]` of a Morrowind.ini.
pub fn parse_plugins_txt(bytes: &[u8], method: Method) -> Vec<Entry> {
    if method == Method::OpenMw {
        return crate::openmw::parse(&String::from_utf8_lossy(bytes)).content.into_iter().map(|name| Entry { name, active: true }).collect();
    }
    if method == Method::Ini {
        let text = decode_1252(bytes);
        let mut on = false;
        let mut v = Vec::new();
        for l in text.lines().map(str::trim) {
            if l.starts_with('[') {
                on = l.eq_ignore_ascii_case("[Game Files]");
            } else if on && let Some((k, val)) = l.split_once('=')
                && k.trim().to_ascii_lowercase().starts_with("gamefile")
                && !val.trim().is_empty()
            {
                v.push(Entry { name: val.trim().to_owned(), active: true });
            }
        }
        return v;
    }
    decode_1252(bytes)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| match (method, l.strip_prefix('*')) {
            (Method::Asterisk, Some(n)) => Entry { name: n.to_owned(), active: true },
            (Method::Asterisk, None) => Entry { name: l.to_owned(), active: false },
            _ => Entry { name: l.to_owned(), active: true },
        })
        .collect()
}

/// The order an existing install already has: `loadorder.txt`
/// (Textfile), plugin modification times (Timestamp), or `plugins.txt`
/// line order (Asterisk).
pub fn existing_order(method: Method, plugins_txt: &Path, data: &Path) -> Vec<String> {
    match method {
        Method::OpenMw => crate::openmw::read(plugins_txt).content,
        Method::Asterisk => std::fs::read(plugins_txt).map(|b| parse_plugins_txt(&b, method).into_iter().map(|e| e.name).collect()).unwrap_or_default(),
        Method::Textfile => std::fs::read_to_string(plugins_txt.with_file_name("loadorder.txt"))
            .map(|t| t.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_owned).collect())
            .unwrap_or_default(),
        Method::Timestamp | Method::Ini => {
            let mut v: Vec<(std::time::SystemTime, String)> = std::fs::read_dir(data)
                .map(|rd| {
                    rd.flatten()
                        .filter_map(|e| {
                            let n = e.file_name().to_string_lossy().into_owned();
                            crate::is_plugin(&n).then(|| Some((e.metadata().ok()?.modified().ok()?, n))).flatten()
                        })
                        .collect()
                })
                .unwrap_or_default();
            v.sort();
            v.into_iter().map(|(_, n)| n).collect()
        }
    }
}

/// Files a write touches (for backups): `plugins.txt`, and
/// `loadorder.txt` for Textfile games.
pub fn files(method: Method, plugins_txt: &Path) -> Vec<PathBuf> {
    let mut v = vec![plugins_txt.to_path_buf()];
    if method == Method::Textfile {
        v.push(plugins_txt.with_file_name("loadorder.txt"));
    }
    v
}

/// Writes the load order. `entries` is the whole order (base game first);
/// `implicit` names are loaded by the game itself and not written
/// (Asterisk games). Timestamp games get modification times one minute
/// apart after the last base master (returned: plugin → previous mtime,
/// for undoing). Returns names skipped because Windows-1252 cannot hold
/// them.
pub fn write(method: Method, plugins_txt: &Path, data: &Path, base: &[String], implicit: &[String], entries: &[Entry]) -> std::io::Result<Written> {
    write_hiding(method, plugins_txt, data, base, implicit, &[], entries)
}

/// [`write`], leaving out `hidden` plugins (Starfield's blueprint and
/// BlueprintShips plugins, which the game removes from plugins.txt).
pub fn write_hiding(method: Method, plugins_txt: &Path, data: &Path, base: &[String], implicit: &[String], hidden: &[String], entries: &[Entry]) -> std::io::Result<Written> {
    if let Some(p) = plugins_txt.parent() {
        std::fs::create_dir_all(p)?;
    }
    if method == Method::Ini {
        return write_ini(plugins_txt, data, base, entries);
    }
    if method == Method::OpenMw {
        let text = std::fs::read_to_string(plugins_txt).unwrap_or_default();
        let active: Vec<String> = entries.iter().filter(|e| e.active).map(|e| e.name.clone()).collect();
        std::fs::write(plugins_txt, crate::openmw::with_content(&text, &active))?;
        return Ok((Vec::new(), Vec::new()));
    }
    let mut skipped = Vec::new();
    let mut out: Vec<u8> = b"# Written by Hearth (game launcher); Hearth restores the previous file when mods are turned off.\r\n".to_vec();
    let skip_listing = |n: &str| {
        hidden.iter().any(|h| h.eq_ignore_ascii_case(n))
            || method == Method::Asterisk && (implicit.iter().any(|i| i.eq_ignore_ascii_case(n)) || base.iter().any(|b| b.eq_ignore_ascii_case(n)))
    };
    for e in entries {
        if skip_listing(&e.name) || (method != Method::Asterisk && !e.active) {
            continue;
        }
        // Skyrim (Textfile) loads Skyrim.esm/Update.esm itself.
        if method == Method::Textfile && base.iter().any(|b| b.eq_ignore_ascii_case(&e.name)) {
            continue;
        }
        let line = if method == Method::Asterisk && e.active { format!("*{}", e.name) } else { e.name.clone() };
        match encode_1252(&line) {
            Some(b) => {
                out.extend(b);
                out.extend(b"\r\n");
            }
            None => skipped.push(e.name.clone()),
        }
    }
    std::fs::write(plugins_txt, out)?;
    let mut old_times = Vec::new();
    match method {
        Method::Asterisk => {}
        Method::Textfile => {
            let mut t = String::new();
            for e in entries {
                t.push_str(&e.name);
                t.push_str("\r\n");
            }
            std::fs::write(plugins_txt.with_file_name("loadorder.txt"), t)?;
        }
        Method::Timestamp | Method::Ini => old_times = set_times(data, base, entries)?,
        Method::OpenMw => {}
    }
    Ok((skipped, old_times))
}

/// Gives the plugins after the base game modification times one minute
/// apart, in order; returns the old times of those changed.
pub fn set_times(data: &Path, base: &[String], entries: &[Entry]) -> std::io::Result<Vec<(String, i64)>> {
    use std::os::unix::fs::MetadataExt;
    let mtime = |n: &str| crate::fomod::resolve_ci(data, n).and_then(|p| std::fs::metadata(p).ok()).map(|m| m.mtime());
    let start = base.iter().filter_map(|b| mtime(b)).max().unwrap_or(1_000_000_000);
    let mut old_times = Vec::new();
    let mut i = 0;
    for e in entries.iter().filter(|e| !base.iter().any(|b| b.eq_ignore_ascii_case(&e.name))) {
        let Some(p) = crate::fomod::resolve_ci(data, &e.name).filter(|p| p.exists()) else { continue };
        let old = std::fs::metadata(&p)?.mtime();
        i += 1;
        let new = start + 60 * i;
        if old != new {
            set_mtime(&p, new)?;
            old_times.push((e.name.clone(), old));
        }
    }
    Ok(old_times)
}

/// Morrowind: replaces the `[Game Files]` section of Morrowind.ini with
/// the active plugins in order (`GameFile0=...`), keeping everything else
/// (and the file's line endings), then sets the plugins' times.
fn write_ini(ini: &Path, data: &Path, base: &[String], entries: &[Entry]) -> std::io::Result<Written> {
    let text = std::fs::read(ini).map(|b| decode_1252(&b)).unwrap_or_default();
    let nl = if text.contains("\r\n") || text.is_empty() { "\r\n" } else { "\n" };
    let mut skipped = Vec::new();
    let mut section = String::from("[Game Files]");
    section.push_str(nl);
    let mut n = 0;
    for e in entries.iter().filter(|e| e.active) {
        if encode_1252(&e.name).is_none() {
            skipped.push(e.name.clone());
            continue;
        }
        section.push_str(&format!("GameFile{n}={}{nl}", e.name));
        n += 1;
    }
    let mut out = String::new();
    let mut replaced = false;
    let mut skipping = false;
    for line in text.split_inclusive('\n') {
        let t = line.trim();
        if t.starts_with('[') {
            skipping = t.eq_ignore_ascii_case("[Game Files]");
            if skipping {
                out.push_str(&section);
                replaced = true;
                continue;
            }
        }
        if !skipping {
            out.push_str(line);
        }
    }
    if !replaced {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(nl);
        }
        out.push_str(&section);
    }
    std::fs::write(ini, encode_1252(&out).unwrap_or_else(|| out.into_bytes()))?;
    let old = set_times(data, base, entries)?;
    Ok((skipped, old))
}

/// What [`write`] did: names skipped (not Windows-1252) and the old
/// modification time of every plugin it changed.
pub type Written = (Vec<String>, Vec<(String, i64)>);

/// Sets a file's modification time (follows symlinks: Wine and the game
/// see the target's time).
pub fn set_mtime(p: &Path, secs: i64) -> std::io::Result<()> {
    let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs.max(0) as u64);
    std::fs::File::options().write(true).open(p).or_else(|_| std::fs::File::open(p))?.set_modified(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_and_enderal_appdata_folders() {
        let t = tempfile::tempdir().unwrap();
        let se = game(489830).unwrap();
        assert_eq!(appdata_folder(se, t.path()), "Skyrim Special Edition");
        std::fs::write(t.path().join("Galaxy64.dll"), "").unwrap();
        assert_eq!(appdata_folder(se, t.path()), "Skyrim Special Edition GOG");
        std::fs::write(t.path().join("Enderal Launcher.exe"), "").unwrap();
        assert_eq!(appdata_folder(se, t.path()), "Enderal Special Edition GOG");
        assert_eq!(appdata_folder(game(72850).unwrap(), t.path()), "enderal");
        assert!(!oblivion_uses_game_folder(t.path()));
        std::fs::write(t.path().join("Oblivion.ini"), "[General]\r\nSLocalSavePath=Saves\\\r\nbUseMyGamesDirectory=0\r\n").unwrap();
        assert!(oblivion_uses_game_folder(t.path()));
        assert_eq!(game(72850).unwrap().base, ["Skyrim.esm"]);
    }

    #[test]
    fn games_by_executable() {
        assert_eq!(appid_for_exe("SkyrimSE.exe"), Some(489830));
        assert_eq!(appid_for_exe("skse64_loader.exe"), Some(489830));
        assert_eq!(appid_for_exe("Morrowind Launcher.exe"), Some(22320));
        assert_eq!(appid_for_exe("game.exe"), None);
    }

    #[test]
    fn cp1252_round_trip_and_parsing() {
        let s = "Café – “Quote”.esp";
        let b = encode_1252(s).unwrap();
        assert_eq!(b.len(), s.chars().count());
        assert_eq!(decode_1252(&b), s);
        assert!(encode_1252("日本.esp").is_none());
        let txt = b"# comment\r\n*A.esp\r\nB.esp\r\n\r\n";
        assert_eq!(parse_plugins_txt(txt, Method::Asterisk), vec![Entry { name: "A.esp".into(), active: true }, Entry { name: "B.esp".into(), active: false }]);
        assert!(parse_plugins_txt(txt, Method::Timestamp).iter().all(|e| e.active));
    }

    #[test]
    fn writes_each_method() {
        let t = tempfile::tempdir().unwrap();
        let data = t.path().join("Data");
        std::fs::create_dir_all(&data).unwrap();
        for n in ["Oblivion.esm", "A.esp", "B.esp", "Off.esp"] {
            std::fs::write(data.join(n), n).unwrap();
        }
        set_mtime(&data.join("Oblivion.esm"), 1_200_000_000).unwrap();
        let e = |n: &str, a: bool| Entry { name: n.into(), active: a };
        let entries = vec![e("Oblivion.esm", true), e("B.esp", true), e("Off.esp", false), e("A.esp", true)];
        let base = vec!["Oblivion.esm".to_string()];
        let pt = t.path().join("Oblivion/Plugins.txt");
        let (skipped, old) = write(Method::Timestamp, &pt, &data, &base, &[], &entries).unwrap();
        assert!(skipped.is_empty() && old.len() == 3);
        let txt = String::from_utf8(std::fs::read(&pt).unwrap()).unwrap();
        assert!(txt.contains("Oblivion.esm\r\nB.esp\r\nA.esp\r\n") && !txt.contains("Off.esp"), "{txt:?}");
        assert_eq!(existing_order(Method::Timestamp, &pt, &data), ["Oblivion.esm", "B.esp", "Off.esp", "A.esp"]);
        // Textfile: plugins.txt without the hardcoded masters, loadorder.txt with everything.
        let sk = t.path().join("Skyrim/plugins.txt");
        let base = vec!["Skyrim.esm".to_string()];
        write(Method::Textfile, &sk, &data, &base, &[], &[e("Skyrim.esm", true), e("B.esp", true), e("Off.esp", false)]).unwrap();
        assert!(!String::from_utf8(std::fs::read(&sk).unwrap()).unwrap().contains("Skyrim.esm"));
        assert_eq!(existing_order(Method::Textfile, &sk, &data), ["Skyrim.esm", "B.esp", "Off.esp"]);
        // Asterisk: official and implicit plugins are not listed; off = no star.
        let se = t.path().join("SE/Plugins.txt");
        write(Method::Asterisk, &se, &data, &base, &["ccX.esl".into()], &[e("Skyrim.esm", true), e("ccX.esl", true), e("B.esp", true), e("Off.esp", false)]).unwrap();
        let txt = String::from_utf8(std::fs::read(&se).unwrap()).unwrap();
        assert!(txt.ends_with("*B.esp\r\nOff.esp\r\n") && !txt.contains("Skyrim.esm") && !txt.contains("ccX"), "{txt:?}");
        // Morrowind.ini: only [Game Files] changes.
        let ini = t.path().join("Morrowind.ini");
        std::fs::write(&ini, "[General]\r\nSubtitles=1\r\n[Game Files]\r\nGameFile0=Oblivion.esm\r\nGameFile1=Old.esp\r\n[Archives]\r\nArchive 0=Tribunal.bsa\r\n").unwrap();
        let base = vec!["Oblivion.esm".to_string()];
        write(Method::Ini, &ini, &data, &base, &[], &[e("Oblivion.esm", true), e("A.esp", true), e("Off.esp", false), e("B.esp", true)]).unwrap();
        let txt = std::fs::read_to_string(&ini).unwrap();
        assert_eq!(txt, "[General]\r\nSubtitles=1\r\n[Game Files]\r\nGameFile0=Oblivion.esm\r\nGameFile1=A.esp\r\nGameFile2=B.esp\r\n[Archives]\r\nArchive 0=Tribunal.bsa\r\n");
        assert_eq!(parse_plugins_txt(txt.as_bytes(), Method::Ini).len(), 3);
        assert_eq!(existing_order(Method::Ini, &ini, &data)[1..], ["A.esp", "Off.esp", "B.esp"]);
    }
}
