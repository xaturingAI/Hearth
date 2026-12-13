//! The local Steam install: library folders (`libraryfolders.vdf`) and
//! installed apps (`appmanifest_<appid>.acf`). Pure file reading; no Steam
//! network access.

use keyvalues_parser::{Obj, Value};
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum SteamFileError {
    #[error("reading {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("{path} is not valid KeyValues: {message}")]
    Parse { path: PathBuf, message: String },
    #[error("{path}: missing field {field}")]
    Missing { path: PathBuf, field: &'static str },
}

/// One entry of `libraryfolders.vdf`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryFolder {
    pub path: PathBuf,
    /// appids Steam lists for this folder.
    pub apps: Vec<u32>,
}

/// The fields of an appmanifest Hearth uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppManifest {
    pub appid: u32,
    pub name: String,
    pub install_dir: String,
    pub build_id: Option<String>,
    pub size_on_disk: Option<u64>,
    pub state_flags: u32,
    /// DLC whose depots are installed (`InstalledDepots/<depot>/dlcappid`).
    pub installed_dlc: Vec<u32>,
}

impl AppManifest {
    /// StateFlags bit 4 = fully installed.
    pub fn fully_installed(&self) -> bool {
        self.state_flags & 4 != 0
    }
}

/// Where the user's Steam home is: the config override, else `~/.steam/steam`
/// (a symlink LSU and the Linux client create), else `~/.local/share/Steam`.
pub fn find_steam_home(home: &Path, override_path: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = override_path {
        return Some(p.to_path_buf());
    }
    [home.join(".steam/steam"), home.join(".local/share/Steam")]
        .into_iter()
        .find(|p| p.join("steamapps").is_dir() || p.join("config").is_dir())
}

/// Steam keys are case-insensitive; look a key up ignoring case.
fn get<'a>(obj: &'a Obj<'_>, key: &str) -> Option<&'a Value<'a>> {
    obj.0.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).and_then(|(_, v)| v.first())
}

fn get_str<'a>(obj: &'a Obj<'_>, key: &str) -> Option<&'a str> {
    get(obj, key).and_then(Value::get_str)
}

fn read(path: &Path) -> Result<String, SteamFileError> {
    std::fs::read_to_string(path).map_err(|source| SteamFileError::Io { path: path.into(), source })
}

fn parse_root<'t>(path: &Path, text: &'t str) -> Result<Obj<'t>, SteamFileError> {
    let vdf = keyvalues_parser::parse(text)
        .map_err(|e| SteamFileError::Parse { path: path.into(), message: e.to_string() })?;
    match vdf.value {
        Value::Obj(o) => Ok(o),
        Value::Str(_) => Err(SteamFileError::Parse { path: path.into(), message: "top level is not an object".into() }),
    }
}

pub fn parse_library_folders(path: &Path, text: &str) -> Result<Vec<LibraryFolder>, SteamFileError> {
    let root = parse_root(path, text)?;
    let mut out = Vec::new();
    // Entries are keyed "0", "1", ...; anything else (e.g. "contentstatsid") is skipped.
    for (key, values) in root.0.iter() {
        if key.parse::<u32>().is_err() {
            continue;
        }
        let Some(entry) = values.first().and_then(Value::get_obj) else { continue };
        let Some(p) = get_str(entry, "path") else { continue };
        let apps = get(entry, "apps")
            .and_then(Value::get_obj)
            .map(|a| a.0.keys().filter_map(|k| k.parse().ok()).collect())
            .unwrap_or_default();
        out.push(LibraryFolder { path: PathBuf::from(p), apps });
    }
    Ok(out)
}

pub fn parse_app_manifest(path: &Path, text: &str) -> Result<AppManifest, SteamFileError> {
    let root = parse_root(path, text)?;
    let missing = |field| SteamFileError::Missing { path: path.into(), field };
    let appid = get_str(&root, "appid").and_then(|s| s.parse().ok()).ok_or_else(|| missing("appid"))?;
    Ok(AppManifest {
        appid,
        name: get_str(&root, "name").unwrap_or_default().to_owned(),
        install_dir: get_str(&root, "installdir").ok_or_else(|| missing("installdir"))?.to_owned(),
        build_id: get_str(&root, "buildid").map(str::to_owned),
        size_on_disk: get_str(&root, "SizeOnDisk").and_then(|s| s.parse().ok()),
        state_flags: get_str(&root, "StateFlags").and_then(|s| s.parse().ok()).unwrap_or(0),
        installed_dlc: {
            let mut v: Vec<u32> = get(&root, "InstalledDepots")
                .and_then(Value::get_obj)
                .map(|o| o.0.values().filter_map(|d| d.first()?.get_obj()).filter_map(|d| get_str(d, "dlcappid")?.parse().ok()).collect())
                .unwrap_or_default();
            v.sort_unstable();
            v.dedup();
            v
        },
    })
}

/// Reads `<steam_home>/steamapps/libraryfolders.vdf`.
pub fn library_folders(steam_home: &Path) -> Result<Vec<LibraryFolder>, SteamFileError> {
    let path = steam_home.join("steamapps/libraryfolders.vdf");
    let text = read(&path)?;
    parse_library_folders(&path, &text)
}

/// Every readable appmanifest in one library folder. Unreadable or broken
/// manifests are returned as errors next to the good ones.
pub fn app_manifests(library: &Path) -> Vec<Result<AppManifest, SteamFileError>> {
    let dir = library.join("steamapps");
    let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut out: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("appmanifest_") && n.ends_with(".acf"))
        })
        .map(|p| read(&p).and_then(|t| parse_app_manifest(&p, &t)))
        .collect();
    out.sort_by_key(|r| r.as_ref().map(|m| m.appid).unwrap_or(0));
    out
}

/// Does this install ship Steam's API library (`steam_api.dll` /
/// `steam_api64.dll`)? Such games need a running Steam client. Searches 8
/// folder levels deep; stops at the first hit.
pub fn uses_steam_api(dir: &Path) -> bool {
    fn walk(d: &Path, depth: u32) -> bool {
        let Ok(rd) = std::fs::read_dir(d) else { return false };
        let mut subdirs = Vec::new();
        for e in rd.filter_map(Result::ok) {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            match e.file_type() {
                Ok(t) if t.is_dir() => subdirs.push(e.path()),
                Ok(_) if name.starts_with("steam_api") && name.ends_with(".dll") => return true,
                _ => {}
            }
        }
        depth > 0 && subdirs.iter().any(|s| walk(s, depth - 1))
    }
    walk(dir, 8)
}

/// Steam's own tools that show up as installed apps (runtimes, Proton,
/// redistributables). They are listed under "Tools", not "Games".
pub fn is_steam_tool(appid: u32, name: &str) -> bool {
    const TOOLS: &[u32] = &[228980, 1070560, 1391110, 1628350, 1493710, 2180100];
    TOOLS.contains(&appid)
        || name.starts_with("Proton ")
        || name.starts_with("Steam Linux Runtime")
        || name.starts_with("Steamworks Common")
}

/// Every installed app in every library folder, as library records.
/// A folder that is not reachable (drive not mounted) still yields its
/// apps from `libraryfolders.vdf`, marked offline, so they are not shown
/// as uninstalled. Returns the records and the errors seen on the way.
pub fn installed(steam_home: &Path) -> (Vec<hearth_core::library::FoundInstall>, Vec<SteamFileError>) {
    use hearth_core::library::FoundInstall;
    use hearth_core::models::Category;
    let mut out = Vec::new();
    let mut errors = Vec::new();
    let mut folders = match library_folders(steam_home) {
        Ok(f) => f,
        Err(e) => return (out, vec![e]),
    };
    // Mounted folders first: a game on a mounted drive must win over the
    // same appid listed under a drive that is not mounted.
    folders.sort_by_key(|f| !f.path.join("steamapps").is_dir());
    let mut seen = std::collections::HashSet::new();
    for folder in folders {
        let category = |id, name: &str| if is_steam_tool(id, name) { Category::Tool } else { Category::Game };
        if !folder.path.join("steamapps").is_dir() {
            for appid in folder.apps {
                if seen.insert(appid) {
                    out.push(FoundInstall {
                        provider_game_id: appid.to_string(),
                        title: format!("App {appid}"),
                        category: category(appid, ""),
                        path: folder.path.join("steamapps/common"),
                        size_bytes: None,
                        version: None,
                        offline: true,
                    });
                }
            }
            continue;
        }
        for m in app_manifests(&folder.path) {
            match m {
                Ok(m) if m.fully_installed() && seen.insert(m.appid) => out.push(FoundInstall {
                    provider_game_id: m.appid.to_string(),
                    category: category(m.appid, &m.name),
                    title: if m.name.is_empty() { format!("App {}", m.appid) } else { m.name.clone() },
                    path: folder.path.join("steamapps/common").join(&m.install_dir),
                    size_bytes: m.size_on_disk,
                    version: m.build_id.clone(),
                    offline: false,
                }),
                Ok(_) => {}
                Err(e) => errors.push(e),
            }
        }
    }
    (out, errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_steam_api_libraries() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Game/Binaries/Win64")).unwrap();
        assert!(!uses_steam_api(dir.path()));
        std::fs::write(dir.path().join("Game/Binaries/Win64/Steam_API64.DLL"), "").unwrap();
        assert!(uses_steam_api(dir.path()));
    }

    #[test]
    fn offline_folders_report_their_apps() {
        let home = tempfile::tempdir().unwrap();
        let lib = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join("steamapps")).unwrap();
        std::fs::create_dir_all(lib.path().join("steamapps")).unwrap();
        std::fs::write(lib.path().join("steamapps/appmanifest_1928420.acf"), MANIFEST).unwrap();
        let vdf = format!(
            // The unmounted folder comes first, as on this machine (/mnt/vault before /mnt/tank).
            "\"libraryfolders\"\n{{\n\"0\"\n{{\n\"path\" \"/nonexistent/lib\"\n\"apps\" {{ \"228980\" \"1\" \"1928420\" \"1\" }}\n}}\n\"1\"\n{{\n\"path\" \"{}\"\n\"apps\" {{ \"1928420\" \"1\" }}\n}}\n}}\n",
            lib.path().display()
        );
        std::fs::write(home.path().join("steamapps/libraryfolders.vdf"), vdf).unwrap();
        let (found, errors) = installed(home.path());
        assert!(errors.is_empty());
        assert_eq!(found.len(), 2, "the mounted copy wins, even when the unmounted folder is listed first");
        assert!(!found[0].offline && found[0].title == "Farlight 84");
        assert!(found[1].offline && found[1].category == hearth_core::models::Category::Tool);
    }

    // Shape copied from a real libraryfolders.vdf on this machine (2026-12-07).
    const FOLDERS: &str = r#""libraryfolders"
{
	"0"
	{
		"path"		"/home/u/.steam/steam"
		"label"		""
		"contentid"		"3148671786941830066"
		"apps"
		{
			"228980"		"924018766"
			"1826330"		"274110"
		}
	}
	"1"
	{
		"path"		"/mnt/vault/p1/SteamLibrary"
		"apps"
		{
			"1928420"		"33664812754"
		}
	}
}
"#;

    const MANIFEST: &str = r#""AppState"
{
	"appid"		"1928420"
	"universe"		"1"
	"name"		"Farlight 84"
	"StateFlags"		"4"
	"installdir"		"Farlight 84"
	"SizeOnDisk"		"33664812754"
	"buildid"		"20912345"
}
"#;

    #[test]
    fn parses_library_folders() {
        let f = parse_library_folders(Path::new("t.vdf"), FOLDERS).unwrap();
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].path, PathBuf::from("/home/u/.steam/steam"));
        assert_eq!(f[0].apps, vec![1826330, 228980]);
        assert_eq!(f[1].apps, vec![1928420]);
    }

    #[test]
    fn installed_dlc_from_manifest() {
        let text = "\"AppState\"\n{\n\t\"appid\"\t\t\"374320\"\n\t\"installdir\"\t\t\"DARK SOULS III\"\n\t\"InstalledDepots\"\n\t{\n\t\t\"374321\"\n\t\t{\n\t\t\t\"manifest\"\t\t\"1\"\n\t\t}\n\t\t\"506971\"\n\t\t{\n\t\t\t\"manifest\"\t\t\"3\"\n\t\t\t\"dlcappid\"\t\t\"506971\"\n\t\t}\n\t\t\"506970\"\n\t\t{\n\t\t\t\"manifest\"\t\t\"2\"\n\t\t\t\"dlcappid\"\t\t\"506970\"\n\t\t}\n\t}\n}\n";
        let m = parse_app_manifest(Path::new("a.acf"), text).unwrap();
        assert_eq!(m.installed_dlc, vec![506970, 506971]);
        let m = parse_app_manifest(Path::new("a.acf"), MANIFEST).unwrap();
        assert!(m.installed_dlc.is_empty());
    }

    #[test]
    fn parses_app_manifest() {
        let m = parse_app_manifest(Path::new("a.acf"), MANIFEST).unwrap();
        assert_eq!(m.appid, 1928420);
        assert_eq!(m.name, "Farlight 84");
        assert_eq!(m.install_dir, "Farlight 84");
        assert_eq!(m.size_on_disk, Some(33664812754));
        assert!(m.fully_installed());
    }

    #[test]
    fn missing_installdir_is_an_error() {
        let text = "\"AppState\"\n{\n\t\"appid\"\t\"1\"\n}\n";
        assert!(matches!(
            parse_app_manifest(Path::new("a.acf"), text),
            Err(SteamFileError::Missing { field: "installdir", .. })
        ));
    }

    #[test]
    fn scans_manifests_in_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let apps = dir.path().join("steamapps");
        std::fs::create_dir(&apps).unwrap();
        std::fs::write(apps.join("appmanifest_1928420.acf"), MANIFEST).unwrap();
        std::fs::write(apps.join("appmanifest_2.acf"), "not vdf {").unwrap();
        std::fs::write(apps.join("other.txt"), "x").unwrap();
        let all = app_manifests(dir.path());
        assert_eq!(all.len(), 2);
        assert_eq!(all.iter().filter(|r| r.is_ok()).count(), 1);
    }
}
