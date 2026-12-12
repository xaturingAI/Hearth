//! Wine tools for a game's prefix: winetricks verbs (what protontricks does
//! for Steam games) and Wine's own tools (winecfg, regedit, ...).
//!
//! Like protontricks, this runs the system `winetricks` script with the
//! game's own Wine build: for Proton runners the `wine`/`wineserver` inside
//! `<proton>/files/bin`, with Proton's DLL search path (proton script,
//! `self.env["WINEDLLPATH"]`: `files/lib/vkd3d:files/lib/wine`). Using
//! another Wine on a Proton prefix would "update" the prefix to that
//! version, so the runner must be the one the game runs with.
//!
//! Checked on FreeBSD 15.1 with winetricks 20260125 and proton-cachyos 11:
//! `winetricks --unattended fontsmooth=rgb` on a new prefix created it,
//! applied the setting and logged it in `<pfx>/winetricks.log` (19 s).

use hearth_core::models::RunnerRecord;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The Wine build that owns a prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WineTools {
    pub wine: PathBuf,
    pub wineserver: PathBuf,
    /// Proton builds: their `files/bin` (put first in PATH) and DLL path.
    pub bin_dir: Option<PathBuf>,
    pub dll_path: Option<String>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TricksError {
    #[error("winetricks is not installed (pkg install winetricks cabextract)")]
    NoWinetricks,
    #[error("{0}: no wine/wineserver found for this runner")]
    BadRunner(PathBuf),
    #[error("the Wine prefix {0} does not exist yet; start the game once first")]
    NoPrefix(PathBuf),
}

impl WineTools {
    /// Proton dir (`proton` script inside), a Wine dir (`bin/wine`) or a
    /// `wine` binary (its `wineserver` next to it, else on PATH).
    pub fn for_runner(r: &RunnerRecord) -> Result<WineTools, TricksError> {
        let files = r.path.join("files");
        if r.path.join("proton").is_file() && files.join("bin/wine").is_file() {
            let lib = files.join("lib");
            return Ok(WineTools {
                wine: files.join("bin/wine"),
                wineserver: files.join("bin/wineserver"),
                bin_dir: Some(files.join("bin")),
                dll_path: Some(format!("{}:{}", lib.join("vkd3d").display(), lib.join("wine").display())),
            });
        }
        let wine = if r.path.is_file() { r.path.clone() } else { r.path.join("bin/wine") };
        if !wine.is_file() {
            return Err(TricksError::BadRunner(r.path.clone()));
        }
        let beside = wine.with_file_name("wineserver");
        let wineserver = if beside.is_file() {
            beside
        } else {
            crate::which("wineserver").ok_or_else(|| TricksError::BadRunner(r.path.clone()))?
        };
        Ok(WineTools { wine, wineserver, bin_dir: None, dll_path: None })
    }

    /// Environment for anything run in `pfx` (the directory with
    /// `drive_c`). Output of Wine's debug channels is off.
    pub fn env(&self, pfx: &Path) -> Vec<(String, OsString)> {
        let mut env: Vec<(String, OsString)> = vec![
            ("WINEPREFIX".into(), pfx.into()),
            ("WINE".into(), self.wine.clone().into()),
            ("WINELOADER".into(), self.wine.clone().into()),
            ("WINESERVER".into(), self.wineserver.clone().into()),
            ("WINEDEBUG".into(), "-all".into()),
        ];
        if let Some(dll) = &self.dll_path {
            env.push(("WINEDLLPATH".into(), dll.into()));
        }
        if let Some(bin) = &self.bin_dir {
            let mut path = OsString::from(bin);
            if let Some(old) = std::env::var_os("PATH") {
                path.push(":");
                path.push(old);
            }
            env.push(("PATH".into(), path));
        }
        env
    }
}

/// The system winetricks script.
pub fn winetricks() -> Option<PathBuf> {
    crate::which("winetricks")
}

/// The Wine prefix inside a Proton compat dir (`<compat>/pfx`), or `dir`
/// itself when it already is a prefix.
pub fn wine_prefix(dir: &Path) -> PathBuf {
    if dir.join("pfx").exists() { dir.join("pfx") } else { dir.to_path_buf() }
}

/// One winetricks verb.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verb {
    pub name: String,
    /// apps, benchmarks, dlls, fonts, prefix, settings.
    pub category: String,
    pub title: String,
    /// Fetches files from the internet when installed.
    pub downloads: bool,
}

/// Parses `winetricks list-all` ("===== dlls =====" headings, then
/// "name   title [downloadable]" lines).
pub fn parse_list_all(text: &str) -> Vec<Verb> {
    let mut out = Vec::new();
    let mut category = String::new();
    for line in text.lines() {
        if let Some(c) = line.strip_prefix("===== ").and_then(|l| l.strip_suffix(" =====")) {
            category = c.trim().to_owned();
            continue;
        }
        let Some((name, rest)) = line.split_once(char::is_whitespace) else { continue };
        if name.is_empty() || category.is_empty() {
            continue;
        }
        let mut title = rest.trim().to_owned();
        let mut downloads = false;
        for tag in ["[downloadable]", "[cached]"] {
            if let Some(t) = title.strip_suffix(tag) {
                downloads = true;
                title = t.trim_end().to_owned();
            }
        }
        out.push(Verb { name: name.to_owned(), category: category.clone(), title, downloads });
    }
    out
}

/// `winetricks list-all` with `tools`' Wine (fast, never touches a prefix:
/// WINEPREFIX points at a directory that is not created).
pub fn list_all_command(winetricks: &Path, tools: &WineTools, scratch: &Path) -> Command {
    let mut c = Command::new(winetricks);
    c.envs(tools.env(&scratch.join("no-prefix"))).arg("list-all");
    c
}

/// Verbs already applied to `pfx` (winetricks keeps `winetricks.log`).
pub fn installed(pfx: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(pfx.join("winetricks.log")).unwrap_or_default();
    let mut out: Vec<String> = Vec::new();
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if !out.iter().any(|x| x == l) {
            out.push(l.to_owned());
        }
    }
    out
}

/// Verbs that Proton manages itself: it copies its own DXVK/VKD3D DLLs into
/// the prefix at every launch, so winetricks' copies are replaced again.
pub fn proton_managed(verb: &str) -> Option<&'static str> {
    let v = verb.split('=').next().unwrap_or(verb);
    if v.starts_with("dxvk") || v.starts_with("vkd3d") || v == "d9vk" || v.starts_with("dxvk_nvapi") {
        Some("Proton installs DXVK and VKD3D itself at every launch; use the runner's settings instead")
    } else {
        None
    }
}

/// Names winetricks accepts (letters, digits, `_ - . =`): checked before
/// anything is passed on, so a verb can never be read as an option.
pub fn valid_verb(v: &str) -> bool {
    !v.is_empty()
        && !v.starts_with('-')
        && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '='))
}

/// `winetricks --unattended <verbs>` in `pfx`.
pub fn install_command(winetricks: &Path, tools: &WineTools, pfx: &Path, verbs: &[String]) -> Command {
    let mut c = Command::new(winetricks);
    c.envs(tools.env(pfx)).arg("--unattended").args(verbs.iter().filter(|v| valid_verb(v)));
    c
}

/// Wine's own programs for a prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tool {
    Winecfg,
    Regedit,
    /// Control panel (game controllers, add/remove programs).
    Control,
    Taskmgr,
    /// File manager inside the prefix.
    Explorer,
    /// Any Windows program or installer, in this prefix.
    Run(PathBuf),
    /// End every Wine process of this prefix (`wineserver -k`).
    Kill,
}

impl Tool {
    pub fn label(&self) -> &'static str {
        match self {
            Tool::Winecfg => "Wine settings",
            Tool::Regedit => "Registry editor",
            Tool::Control => "Control panel",
            Tool::Taskmgr => "Task manager",
            Tool::Explorer => "File manager",
            Tool::Run(_) => "Run a program",
            Tool::Kill => "Stop all Wine programs",
        }
    }
}

/// The command for `tool` in `pfx`. A prefix must already exist except for
/// `Run` (an installer may be the first thing in a new prefix).
pub fn tool_command(tools: &WineTools, pfx: &Path, tool: &Tool) -> Result<Command, TricksError> {
    let exists = crate::launch::is_wine_prefix(pfx);
    if !exists && !matches!(tool, Tool::Run(_)) {
        return Err(TricksError::NoPrefix(pfx.to_path_buf()));
    }
    let (program, args): (&Path, Vec<OsString>) = match tool {
        Tool::Kill => (&tools.wineserver, vec!["-k".into()]),
        Tool::Winecfg => (&tools.wine, vec!["winecfg".into()]),
        Tool::Regedit => (&tools.wine, vec!["regedit".into()]),
        Tool::Control => (&tools.wine, vec!["control".into()]),
        Tool::Taskmgr => (&tools.wine, vec!["taskmgr".into()]),
        Tool::Explorer => (&tools.wine, vec!["explorer".into()]),
        // `start /unix` handles .exe, .msi and .bat the way a double click
        // would, and sets the working folder to the program's own.
        Tool::Run(p) => (&tools.wine, vec!["start".into(), "/wait".into(), "/unix".into(), p.into()]),
    };
    let mut c = Command::new(program);
    c.envs(tools.env(pfx)).args(args);
    if let Tool::Run(p) = tool
        && let Some(dir) = p.parent()
    {
        c.current_dir(dir);
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hearth_core::models::RunnerKind;

    const LIST: &str = "===== apps =====\n7zip                     7-Zip 24.09 (Igor Pavlov, 2024) [downloadable]\n===== dlls =====\nvcrun2022                Visual C++ 2015-2022 libraries (Microsoft, 2022) [downloadable]\nd3dcompiler_47           MS d3dcompiler_47.dll (Microsoft, FIXME) [cached]\n===== settings =====\nfontsmooth=rgb           Enable subpixel font smoothing for RGB LCDs \nwin10                    Set Windows version to Windows 10 \n";

    #[test]
    fn parses_the_verb_list() {
        let v = parse_list_all(LIST);
        assert_eq!(v.len(), 5);
        assert_eq!(v[1], Verb { name: "vcrun2022".into(), category: "dlls".into(), title: "Visual C++ 2015-2022 libraries (Microsoft, 2022)".into(), downloads: true });
        assert!(v[2].downloads);
        assert_eq!(v[3].name, "fontsmooth=rgb");
        assert!(!v[4].downloads && v[4].category == "settings" && v[4].title == "Set Windows version to Windows 10");
    }

    #[test]
    fn proton_runner_uses_its_own_wine() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("files/bin")).unwrap();
        for f in ["proton", "files/bin/wine", "files/bin/wineserver"] {
            std::fs::write(dir.path().join(f), "").unwrap();
        }
        let r = RunnerRecord { kind: RunnerKind::ProtonCachyos, name: "p".into(), version: None, path: dir.path().into(), detected: true };
        let t = WineTools::for_runner(&r).unwrap();
        assert_eq!(t.wine, dir.path().join("files/bin/wine"));
        let env = t.env(Path::new("/c/pfx"));
        let get = |k: &str| env.iter().find(|(ek, _)| ek == k).map(|(_, v)| v.to_string_lossy().into_owned());
        assert_eq!(get("WINEPREFIX").as_deref(), Some("/c/pfx"));
        assert!(get("WINEDLLPATH").unwrap().contains("files/lib/vkd3d:"));
        assert!(get("PATH").unwrap().starts_with(&dir.path().join("files/bin").to_string_lossy().into_owned()));
    }

    #[test]
    fn installed_verbs_come_from_the_log() {
        let dir = tempfile::tempdir().unwrap();
        assert!(installed(dir.path()).is_empty());
        std::fs::write(dir.path().join("winetricks.log"), "vcrun2022\nfontsmooth=rgb\nvcrun2022\n\n").unwrap();
        assert_eq!(installed(dir.path()), vec!["vcrun2022", "fontsmooth=rgb"]);
    }

    #[test]
    fn verbs_are_checked_and_proton_managed_ones_flagged() {
        assert!(valid_verb("fontsmooth=rgb") && valid_verb("vcrun2022"));
        assert!(!valid_verb("--force") && !valid_verb("a b") && !valid_verb("x;rm"));
        assert!(proton_managed("dxvk2030").is_some() && proton_managed("vkd3d").is_some());
        assert!(proton_managed("vcrun2022").is_none());
        let t = WineTools { wine: "/w".into(), wineserver: "/ws".into(), bin_dir: None, dll_path: None };
        let c = install_command(Path::new("/wt"), &t, Path::new("/p"), &["vcrun2022".into(), "--force".into()]);
        let args: Vec<_> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, vec!["--unattended", "vcrun2022"]);
    }

    #[test]
    fn tools_need_a_prefix_except_installers() {
        let t = WineTools { wine: "/w".into(), wineserver: "/ws".into(), bin_dir: None, dll_path: None };
        let none = Path::new("/nonexistent/pfx");
        assert_eq!(tool_command(&t, none, &Tool::Winecfg).unwrap_err(), TricksError::NoPrefix(none.into()));
        let c = tool_command(&t, none, &Tool::Run("/d/setup.exe".into())).unwrap();
        let args: Vec<_> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, vec!["start", "/wait", "/unix", "/d/setup.exe"]);
        assert_eq!(c.get_current_dir(), Some(Path::new("/d")));
    }
}
