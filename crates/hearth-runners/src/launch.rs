//! Building the command that starts a local entry. Pure: no processes are
//! started here, so every case is unit-tested. `apps/hearth` spawns it.

use crate::pe;
use hearth_core::models::{PeArch, RunnerKind, RunnerRecord};
use hearth_platform::os::Os;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// A ready-to-run command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchSpec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// Added to (or overriding) Hearth's own environment.
    pub env: Vec<(String, String)>,
    pub cwd: Option<PathBuf>,
    /// The prefix directory this run uses (Windows programs only).
    pub prefix: Option<PathBuf>,
}

/// What the user asked to start, with their settings.
#[derive(Debug, Clone)]
pub struct Target<'a> {
    /// Executable, script, `.exe` or URL.
    pub target: &'a str,
    pub args: &'a [String],
    pub env: &'a [(String, String)],
    pub working_dir: Option<&'a Path>,
    /// Hearth's id for the entry (prefix name, SteamGameId for Proton).
    pub game_id: i64,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum LaunchError {
    #[error("{0} does not exist")]
    Missing(PathBuf),
    #[error("{0} is a Windows program; install proton-cachyos or Wine to run it")]
    NoRunner(PathBuf),
    #[error("{runner} cannot run this program here: {why}")]
    Unsupported { runner: String, why: &'static str },
    #[error("{0} is not executable (chmod +x it, or pick the right file)")]
    NotExecutable(PathBuf),
    #[error("runner {0} has neither a `proton` script nor a `wine` binary")]
    BadRunner(PathBuf),
}

/// Where a runner's program lives: a Proton dir, a Wine binary, or a Wine
/// tree with `bin/wine`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum RunnerProgram {
    Proton(PathBuf),
    Wine(PathBuf),
}

fn runner_program(r: &RunnerRecord) -> Result<RunnerProgram, LaunchError> {
    if r.path.join("proton").is_file() {
        return Ok(RunnerProgram::Proton(r.path.join("proton")));
    }
    if r.path.is_file() {
        return Ok(RunnerProgram::Wine(r.path.clone()));
    }
    if r.path.join("bin/wine").is_file() {
        return Ok(RunnerProgram::Wine(r.path.join("bin/wine")));
    }
    Err(LaunchError::BadRunner(r.path.clone()))
}

/// Picks the runner for a Windows program: the game's own choice, then the
/// configured default, then proton-cachyos, wine-proton, wine, custom.
pub fn pick_runner<'a>(
    runners: &'a [(i64, RunnerRecord)],
    game_choice: Option<i64>,
    default_path: Option<&Path>,
) -> Option<&'a (i64, RunnerRecord)> {
    if let Some(id) = game_choice
        && let Some(r) = runners.iter().find(|(rid, _)| *rid == id)
    {
        return Some(r);
    }
    if let Some(p) = default_path
        && let Some(r) = runners.iter().find(|(_, r)| r.path == p)
    {
        return Some(r);
    }
    let rank = |k: RunnerKind| match k {
        RunnerKind::ProtonCachyos => 0,
        RunnerKind::WineProtonBsd => 1,
        RunnerKind::Wine => 2,
        RunnerKind::Custom => 3,
        _ => 9,
    };
    runners.iter().filter(|(_, r)| rank(r.kind) < 9).min_by_key(|(_, r)| rank(r.kind))
}

/// Builds the command for a local entry.
///
/// - URL: `xdg-open <url>`.
/// - Windows program: through `runner` with the prefix `prefix_dir`.
/// - Anything else: run directly (must be executable).
pub fn build(
    t: &Target<'_>,
    runner: Option<&RunnerRecord>,
    prefix_dir: &Path,
    steam_home: Option<&Path>,
    os: Os,
) -> Result<LaunchSpec, LaunchError> {
    if t.target.contains("://") {
        return Ok(LaunchSpec {
            program: "xdg-open".into(),
            args: vec![t.target.into()],
            env: t.env.to_vec(),
            cwd: None,
            prefix: None,
        });
    }
    let path = PathBuf::from(t.target);
    if !path.exists() {
        return Err(LaunchError::Missing(path));
    }
    let default_cwd = path.parent().map(Path::to_path_buf);
    let cwd = t.working_dir.map(Path::to_path_buf).or(default_cwd);

    if !pe::is_windows_program(&path) {
        use std::os::unix::fs::PermissionsExt;
        let exec = std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
        if !exec {
            return Err(LaunchError::NotExecutable(path));
        }
        return Ok(LaunchSpec {
            program: path,
            args: t.args.iter().map(OsString::from).collect(),
            env: t.env.to_vec(),
            cwd,
            prefix: None,
        });
    }

    let runner = runner.ok_or_else(|| LaunchError::NoRunner(path.clone()))?;
    let arch = pe::arch(&path).unwrap_or(PeArch::Unknown);
    if let crate::Support::No(why) = crate::supports(runner.kind, os, arch) {
        return Err(LaunchError::Unsupported { runner: runner.name.clone(), why });
    }
    let game_dir = cwd.clone().unwrap_or_else(|| PathBuf::from("/"));
    let mut env: Vec<(String, String)> = Vec::new();
    let (program, mut args) = match runner_program(runner)? {
        RunnerProgram::Proton(script) => {
            // What the proton script reads outside Steam (proton lines 327-343, 2576).
            let s = |p: &Path| p.to_string_lossy().into_owned();
            env.push(("STEAM_COMPAT_DATA_PATH".into(), s(prefix_dir)));
            env.push((
                "STEAM_COMPAT_CLIENT_INSTALL_PATH".into(),
                steam_home.map(s).unwrap_or_else(|| s(prefix_dir)),
            ));
            env.push(("STEAM_COMPAT_INSTALL_PATH".into(), s(&game_dir)));
            env.push(("STEAM_COMPAT_LIBRARY_PATHS".into(), s(&game_dir)));
            // Not a Steam app: appid 0, a Hearth id for logs (steam-hearth-<id>.log).
            env.push(("SteamAppId".into(), "0".into()));
            env.push(("SteamGameId".into(), format!("hearth-{}", t.game_id)));
            // Proton's non-Steam path (proton lines 2539-2551): with UMU_ID set,
            // a unix-path game starts through umu.exe instead of steam.exe, so
            // lsteamclient never loads. Without it, steam.exe crashes in
            // steamclient_init: the Linux steamclient.so needs the libc6 shim
            // that only Steam's launch path provides on FreeBSD.
            env.push(("UMU_ID".into(), format!("hearth-{}", t.game_id)));
            // Same as our Steam compat-tool wrapper (freebsd-run.sh): the
            // OpenVR bridge also needs Linux libraries, and the Steam
            // overlay layer does not exist outside Steam.
            env.push(("WINEDLLOVERRIDES".into(), "vrclient,vrclient_x64=".into()));
            env.push(("DISABLE_VK_LAYER_VALVE_steam_overlay_1".into(), "1".into()));
            (script, vec![OsString::from("waitforexitandrun"), path.clone().into()])
        }
        RunnerProgram::Wine(wine) => {
            env.push(("WINEPREFIX".into(), prefix_dir.join("pfx").to_string_lossy().into_owned()));
            (wine, vec![path.clone().into()])
        }
    };
    args.extend(t.args.iter().map(OsString::from));
    // The user's own environment wins over ours; DLL overrides are merged.
    for (k, v) in t.env {
        if k == "WINEDLLOVERRIDES"
            && let Some((_, ours)) = env.iter_mut().find(|(ek, _)| ek == k)
        {
            *ours = format!("{ours};{v}");
            continue;
        }
        env.retain(|(ek, _)| ek != k);
        env.push((k.clone(), v.clone()));
    }
    Ok(LaunchSpec { program, args, env, cwd, prefix: Some(prefix_dir.to_path_buf()) })
}

/// A Steam game started by Hearth without the Steam client.
#[derive(Debug, Clone)]
pub struct SteamDirect<'a> {
    pub appid: u32,
    /// `<library>/steamapps/common/<installdir>`.
    pub install_dir: &'a Path,
    /// Relative executable from app info (unix separators).
    pub executable: &'a str,
    /// Arguments from app info plus the user's own.
    pub args: Vec<String>,
    pub working_dir: Option<&'a Path>,
    /// `<library>/steamapps` (compatdata lives here, as Steam made it).
    pub steamapps: &'a Path,
    pub steam_home: &'a Path,
    /// Every Steam library's steamapps dir, to find the anti-cheat runtimes.
    pub libraries: &'a [PathBuf],
    pub user_env: &'a [(String, String)],
}

/// The command for a Steam game without Steam's API, the same way our Steam
/// compat-tool wrapper (`freebsd-run.sh`) runs it, minus Steam:
/// `c6-shim-env <proton> waitforexitandrun <exe> <args>` in Steam's own
/// `compatdata/<appid>` prefix (saves are shared with Steam launches).
pub fn steam_direct(d: &SteamDirect<'_>, proton_dir: &Path, shim: &Path) -> Result<LaunchSpec, LaunchError> {
    let exe = d.install_dir.join(d.executable);
    if !exe.exists() {
        return Err(LaunchError::Missing(exe));
    }
    let s = |p: &Path| p.to_string_lossy().into_owned();
    let compat = d.steamapps.join("compatdata").join(d.appid.to_string());
    let id = d.appid.to_string();
    let mut env: Vec<(String, String)> = vec![
        ("STEAM_COMPAT_DATA_PATH".into(), s(&compat)),
        ("STEAM_COMPAT_CLIENT_INSTALL_PATH".into(), s(d.steam_home)),
        ("STEAM_COMPAT_INSTALL_PATH".into(), s(d.install_dir)),
        ("STEAM_COMPAT_LIBRARY_PATHS".into(), s(d.steamapps)),
        // Steam's per-game shader cache dir. proton-cachyos on FreeBSD keeps
        // the GPU drivers' caches here (PROTON_LOCAL_SHADER_CACHE), so a game
        // started by Hearth reuses what a Steam launch compiled, and back.
        ("STEAM_COMPAT_SHADER_PATH".into(), s(&d.steamapps.join("shadercache").join(&id))),
        ("STEAM_COMPAT_APP_ID".into(), id.clone()),
        ("SteamAppId".into(), id.clone()),
        ("SteamGameId".into(), id.clone()),
        // Proton's non-Steam path (umu.exe, no lsteamclient); protonfixes
        // look the game up as a Steam title.
        ("UMU_ID".into(), format!("umu-{id}")),
        ("STORE".into(), "steam".into()),
        ("WINEDLLOVERRIDES".into(), "vrclient,vrclient_x64=".into()),
        ("DISABLE_VK_LAYER_VALVE_steam_overlay_1".into(), "1".into()),
    ];
    // Anti-cheat runtimes, found like freebsd-run.sh does.
    for (var, pattern) in [("PROTON_EAC_RUNTIME", "EasyAntiCheat Runtime"), ("PROTON_BATTLEYE_RUNTIME", "BattlEye Runtime")] {
        let found = d.libraries.iter().find_map(|lib| {
            std::fs::read_dir(lib.join("common")).ok()?.filter_map(Result::ok).map(|e| e.path()).find(|p| {
                p.is_dir() && p.file_name().is_some_and(|n| n.to_string_lossy().contains(pattern))
            })
        });
        if let Some(p) = found {
            env.push((var.into(), s(&p)));
        }
    }
    for (k, v) in d.user_env {
        if k == "WINEDLLOVERRIDES"
            && let Some((_, ours)) = env.iter_mut().find(|(ek, _)| ek == k)
        {
            *ours = format!("{ours};{v}");
            continue;
        }
        env.retain(|(ek, _)| ek != k);
        env.push((k.clone(), v.clone()));
    }
    let mut args: Vec<OsString> = vec![proton_dir.join("proton").into(), "waitforexitandrun".into(), exe.clone().into()];
    args.extend(d.args.iter().map(OsString::from));
    let cwd = d.working_dir.map(|w| d.install_dir.join(w)).or_else(|| exe.parent().map(Path::to_path_buf));
    Ok(LaunchSpec { program: shim.to_path_buf(), args, env, cwd, prefix: Some(compat) })
}

/// Is `dir` a Wine prefix (has `drive_c` and `system.reg`)?
pub fn is_wine_prefix(dir: &Path) -> bool {
    dir.join("drive_c").is_dir() && dir.join("system.reg").is_file()
}

/// Folders a Proton prefix must have even when the runner's template lacks
/// them. proton-cachyos packages before `_2` dropped the template's empty
/// folders (PLAN.md 34), so prefixes made outside Steam had no `%TEMP%` and
/// installers failed with "error (3)" (ERROR_PATH_NOT_FOUND).
const PROTON_FOLDERS: &[&str] = &[
    "drive_c/users/steamuser/AppData/Local/Temp",
    "drive_c/users/steamuser/AppData/LocalLow",
    "drive_c/users/steamuser/AppData/Roaming/Microsoft/Windows/Start Menu/Programs",
    "drive_c/users/steamuser/Desktop",
    "drive_c/users/steamuser/Documents",
    "drive_c/users/steamuser/Downloads",
    "drive_c/users/steamuser/Music",
    "drive_c/users/steamuser/Pictures",
    "drive_c/users/steamuser/Videos",
    "drive_c/users/steamuser/Saved Games",
    "drive_c/users/Public/Documents",
    "drive_c/users/Public/Desktop",
    "drive_c/ProgramData/Microsoft/Windows/Start Menu/Programs",
    "drive_c/windows/temp",
    "drive_c/windows/Fonts",
];

/// Creates the folders of the Proton runner's prefix template
/// (`<runner>/files/share/default_pfx`, plus [`PROTON_FOLDERS`]) that are
/// missing in `pfx`. Only adds empty folders: never deletes or changes
/// anything, and never creates a folder through a symlink (a Lutris prefix
/// may link Documents to the user's real home). Returns how many it made.
pub fn repair_proton_prefix(runner_dir: &Path, pfx: &Path) -> std::io::Result<usize> {
    if !is_wine_prefix(pfx) {
        return Ok(0);
    }
    let mut wanted: Vec<PathBuf> = PROTON_FOLDERS.iter().map(PathBuf::from).collect();
    let template = runner_dir.join("files/share/default_pfx");
    collect_dirs(&template, &template, &mut wanted);
    let mut made = 0;
    for rel in wanted {
        if rel.starts_with("dosdevices") || through_symlink(pfx, &rel) {
            continue;
        }
        let dir = pfx.join(&rel);
        if !dir.exists() {
            std::fs::create_dir_all(&dir)?;
            made += 1;
        }
    }
    Ok(made)
}

/// Every real (not symlinked) folder under `dir`, relative to `root`.
fn collect_dirs(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            let p = e.path();
            if let Ok(rel) = p.strip_prefix(root) {
                out.push(rel.to_path_buf());
            }
            collect_dirs(root, &p, out);
        }
    }
}

/// Is any existing part of `pfx/rel` (below `pfx`) a symlink?
fn through_symlink(pfx: &Path, rel: &Path) -> bool {
    let mut p = pfx.to_path_buf();
    for c in rel.components() {
        p.push(c);
        match std::fs::symlink_metadata(&p) {
            Ok(m) if m.file_type().is_symlink() => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    false
}

/// The Wine prefix a program is installed in, if it lives in one
/// (e.g. `<prefix>/drive_c/Program Files (x86)/Battle.net/...`).
pub fn prefix_of(program: &Path) -> Option<PathBuf> {
    program.ancestors().skip(1).find(|d| d.file_name().is_some_and(|n| n == "drive_c")).and_then(Path::parent).filter(|p| is_wine_prefix(p)).map(Path::to_path_buf)
}

/// How to use an existing prefix with Proton, which wants a "compat data"
/// dir whose `pfx` is the Wine prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompatDir {
    /// `dir` already works: `dir/pfx` exists (Steam layout, or the umu/Lutris
    /// layout where `pfx -> .`).
    Ready(PathBuf),
    /// A plain Wine prefix: make `hearth_dir/pfx` a symlink to `prefix`.
    Link { hearth_dir: PathBuf, prefix: PathBuf },
}

impl CompatDir {
    /// What Hearth passes as the compat dir.
    pub fn path(&self) -> &Path {
        match self {
            CompatDir::Ready(p) => p,
            CompatDir::Link { hearth_dir, .. } => hearth_dir,
        }
    }

    /// Creates the `pfx` link when needed (never touches the user's prefix).
    pub fn prepare(&self) -> std::io::Result<()> {
        if let CompatDir::Link { hearth_dir, prefix } = self {
            std::fs::create_dir_all(hearth_dir)?;
            let link = hearth_dir.join("pfx");
            if std::fs::read_link(&link).ok().as_deref() != Some(prefix.as_path()) {
                let _ = std::fs::remove_file(&link);
                std::os::unix::fs::symlink(prefix, &link)?;
            }
        }
        Ok(())
    }
}

/// Picks the compat dir for `chosen` (a prefix or compat dir the user set or
/// Hearth found). `hearth_dir` is Hearth's own dir for this game.
pub fn compat_dir(chosen: &Path, hearth_dir: &Path) -> CompatDir {
    if chosen.join("pfx").exists() {
        return CompatDir::Ready(chosen.to_path_buf());
    }
    if chosen.file_name().is_some_and(|n| n == "pfx")
        && let Some(parent) = chosen.parent()
    {
        return CompatDir::Ready(parent.to_path_buf());
    }
    CompatDir::Link { hearth_dir: hearth_dir.to_path_buf(), prefix: chosen.to_path_buf() }
}

/// Parses `KEY=value` lines (blank lines and `#` comments skipped).
pub fn parse_env(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            return Err(format!("line {}: expected KEY=value", n + 1));
        };
        let k = k.trim();
        if k.is_empty() || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!("line {}: {k:?} is not a variable name", n + 1));
        }
        out.push((k.to_owned(), v.trim().to_owned()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runner(kind: RunnerKind, path: &Path) -> RunnerRecord {
        RunnerRecord { kind, name: kind.as_str().into(), version: None, path: path.into(), detected: true }
    }

    fn target<'a>(t: &'a str, args: &'a [String], env: &'a [(String, String)]) -> Target<'a> {
        Target { target: t, args, env, working_dir: None, game_id: 7 }
    }

    #[test]
    fn urls_open_in_the_desktop() {
        let s = build(&target("https://example.org/", &[], &[]), None, Path::new("/p"), None, Os::FreeBsd).unwrap();
        assert_eq!(s.program, PathBuf::from("xdg-open"));
        assert_eq!(s.args, vec![OsString::from("https://example.org/")]);
    }

    #[test]
    fn native_programs_must_be_executable() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("game.sh");
        std::fs::write(&p, "#!/bin/sh\n").unwrap();
        let ts = p.to_string_lossy().into_owned();
        let args = vec!["--x".to_owned()];
        assert_eq!(
            build(&target(&ts, &args, &[]), None, Path::new("/p"), None, Os::FreeBsd),
            Err(LaunchError::NotExecutable(p.clone()))
        );
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        let s = build(&target(&ts, &args, &[]), None, Path::new("/p"), None, Os::FreeBsd).unwrap();
        assert_eq!(s.program, p);
        assert_eq!(s.cwd.as_deref(), Some(dir.path()));
        assert_eq!(s.args, vec![OsString::from("--x")]);
    }

    #[test]
    fn proton_gets_the_compat_environment() {
        let dir = tempfile::tempdir().unwrap();
        let proton = dir.path().join("proton-cachyos");
        std::fs::create_dir(&proton).unwrap();
        std::fs::write(proton.join("proton"), "").unwrap();
        let exe = dir.path().join("Game/Game.exe");
        std::fs::create_dir(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, crate::pe::fake_pe(0x8664)).unwrap();
        let ts = exe.to_string_lossy().into_owned();
        let env = vec![
            ("DXVK_HUD".to_owned(), "fps".to_owned()),
            ("SteamAppId".to_owned(), "42".to_owned()),
            ("WINEDLLOVERRIDES".to_owned(), "d3d9=n,b".to_owned()),
        ];
        let r = runner(RunnerKind::ProtonCachyos, &proton);
        let s = build(&target(&ts, &[], &env), Some(&r), Path::new("/pfx/7"), Some(Path::new("/home/u/.steam/steam")), Os::FreeBsd)
            .unwrap();
        assert_eq!(s.program, proton.join("proton"));
        assert_eq!(s.args[0], OsString::from("waitforexitandrun"));
        let get = |k: &str| s.env.iter().find(|(ek, _)| ek == k).map(|(_, v)| v.as_str());
        assert_eq!(get("STEAM_COMPAT_DATA_PATH"), Some("/pfx/7"));
        assert_eq!(get("STEAM_COMPAT_CLIENT_INSTALL_PATH"), Some("/home/u/.steam/steam"));
        assert_eq!(get("STEAM_COMPAT_INSTALL_PATH"), exe.parent().unwrap().to_str());
        assert_eq!(get("SteamGameId"), Some("hearth-7"));
        assert_eq!(get("UMU_ID"), Some("hearth-7"), "non-Steam path: umu.exe, no lsteamclient");
        assert_eq!(get("SteamAppId"), Some("42"), "the user's env wins");
        assert_eq!(get("DXVK_HUD"), Some("fps"));
        assert_eq!(get("WINEDLLOVERRIDES"), Some("vrclient,vrclient_x64=;d3d9=n,b"), "overrides are merged");
    }

    #[test]
    fn wine_uses_a_prefix_and_32_bit_is_refused_on_netbsd() {
        let dir = tempfile::tempdir().unwrap();
        let wine = dir.path().join("wine");
        std::fs::write(&wine, "").unwrap();
        let exe = dir.path().join("old.exe");
        std::fs::write(&exe, crate::pe::fake_pe(0x014c)).unwrap();
        let ts = exe.to_string_lossy().into_owned();
        let r = runner(RunnerKind::Wine, &wine);
        let s = build(&target(&ts, &[], &[]), Some(&r), Path::new("/pfx/7"), None, Os::FreeBsd).unwrap();
        assert_eq!(s.program, wine);
        assert!(s.env.contains(&("WINEPREFIX".into(), "/pfx/7/pfx".into())));
        assert!(matches!(
            build(&target(&ts, &[], &[]), Some(&r), Path::new("/pfx/7"), None, Os::NetBsd),
            Err(LaunchError::Unsupported { .. })
        ));
        assert!(matches!(build(&target(&ts, &[], &[]), None, Path::new("/p"), None, Os::FreeBsd), Err(LaunchError::NoRunner(_))));
    }

    #[test]
    fn runner_preference() {
        let rs = vec![
            (1, runner(RunnerKind::Wine, Path::new("/usr/local/bin/wine"))),
            (2, runner(RunnerKind::ProtonCachyos, Path::new("/usr/local/proton-cachyos"))),
            (3, runner(RunnerKind::WineProtonBsd, Path::new("/usr/local/wine-proton/bin/wine"))),
        ];
        assert_eq!(pick_runner(&rs, None, None).unwrap().0, 2);
        assert_eq!(pick_runner(&rs, Some(1), None).unwrap().0, 1);
        assert_eq!(pick_runner(&rs, None, Some(Path::new("/usr/local/wine-proton/bin/wine"))).unwrap().0, 3);
        assert_eq!(pick_runner(&rs, Some(99), None).unwrap().0, 2);
    }

    #[test]
    fn existing_prefixes_are_found_and_used_without_changes() {
        let dir = tempfile::tempdir().unwrap();
        // Lutris/umu layout: pfx -> .
        let lutris = dir.path().join("battlenet");
        let exe_dir = lutris.join("drive_c/Program Files (x86)/Battle.net");
        std::fs::create_dir_all(&exe_dir).unwrap();
        std::fs::write(lutris.join("system.reg"), "").unwrap();
        std::os::unix::fs::symlink(".", lutris.join("pfx")).unwrap();
        let exe = exe_dir.join("Battle.net Launcher.exe");
        assert_eq!(prefix_of(&exe).as_deref(), Some(lutris.as_path()));
        assert_eq!(compat_dir(&lutris, Path::new("/h/1")), CompatDir::Ready(lutris.clone()));
        // Steam layout: compatdata/<id>/pfx
        let steam = dir.path().join("compatdata/42/pfx");
        std::fs::create_dir_all(steam.join("drive_c")).unwrap();
        assert_eq!(compat_dir(&steam, Path::new("/h/1")), CompatDir::Ready(dir.path().join("compatdata/42")));
        // Plain Wine prefix: Hearth links to it.
        let plain = dir.path().join("wine-games");
        std::fs::create_dir_all(plain.join("drive_c")).unwrap();
        std::fs::write(plain.join("system.reg"), "").unwrap();
        let hearth = dir.path().join("hearth/7");
        let c = compat_dir(&plain, &hearth);
        c.prepare().unwrap();
        assert_eq!(std::fs::read_link(hearth.join("pfx")).unwrap(), plain);
        assert!(is_wine_prefix(&c.path().join("pfx")));
        // Not in a prefix.
        assert_eq!(prefix_of(Path::new("/mnt/tank/games/Ghostrunner/Ghostrunner.exe")), None);
    }

    #[test]
    fn steam_direct_uses_steams_prefix_and_runtimes() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("SteamLibrary/steamapps");
        let game = lib.join("common/Farlight 84");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join("start_protected_launcher.exe"), "").unwrap();
        std::fs::create_dir_all(lib.join("common/Proton EasyAntiCheat Runtime")).unwrap();
        let d = SteamDirect {
            appid: 1928420,
            install_dir: &game,
            executable: "start_protected_launcher.exe",
            args: vec!["-x".into()],
            working_dir: None,
            steamapps: &lib,
            steam_home: Path::new("/home/u/.steam/steam"),
            libraries: std::slice::from_ref(&lib),
            user_env: &[("DXVK_HUD".into(), "fps".into())],
        };
        let s = steam_direct(&d, Path::new("/usr/local/proton-cachyos"), Path::new("/usr/local/bin/c6-shim-env")).unwrap();
        assert_eq!(s.program, PathBuf::from("/usr/local/bin/c6-shim-env"));
        assert_eq!(s.args[0], OsString::from("/usr/local/proton-cachyos/proton"));
        assert_eq!(s.args[3], OsString::from("-x"));
        let get = |k: &str| s.env.iter().find(|(ek, _)| ek == k).map(|(_, v)| v.clone());
        assert_eq!(get("STEAM_COMPAT_DATA_PATH"), Some(lib.join("compatdata/1928420").to_string_lossy().into_owned()));
        assert_eq!(get("UMU_ID").as_deref(), Some("umu-1928420"));
        assert_eq!(get("STEAM_COMPAT_SHADER_PATH"), Some(lib.join("shadercache/1928420").to_string_lossy().into_owned()));
        assert_eq!(get("PROTON_EAC_RUNTIME"), Some(lib.join("common/Proton EasyAntiCheat Runtime").to_string_lossy().into_owned()));
        assert_eq!(get("PROTON_BATTLEYE_RUNTIME"), None);
        assert_eq!(get("DXVK_HUD").as_deref(), Some("fps"));
        assert_eq!(s.cwd.as_deref(), Some(game.as_path()));
    }

    #[test]
    fn env_lines() {
        assert_eq!(parse_env("A=1\n# c\n\n B = two words \n").unwrap(), vec![("A".into(), "1".into()), ("B".into(), "two words".into())]);
        assert!(parse_env("nope").is_err());
        assert!(parse_env("A-B=1").is_err());
    }

    #[test]
    fn repair_adds_missing_prefix_folders_only() {
        let dir = tempfile::tempdir().unwrap();
        let runner = dir.path().join("proton");
        let template = runner.join("files/share/default_pfx");
        std::fs::create_dir_all(template.join("drive_c/users/steamuser/Contacts")).unwrap();
        std::fs::create_dir_all(template.join("dosdevices")).unwrap();

        let pfx = dir.path().join("compat/pfx");
        // Not a prefix yet (Proton makes it on first run): nothing happens.
        assert_eq!(repair_proton_prefix(&runner, &pfx).unwrap(), 0);

        std::fs::create_dir_all(pfx.join("drive_c/users/steamuser/AppData")).unwrap();
        std::fs::write(pfx.join("system.reg"), "").unwrap();
        std::fs::write(pfx.join("drive_c/users/steamuser/AppData/keep.txt"), "x").unwrap();
        // A Lutris-style link to the user's real home must not be written into.
        let home_docs = dir.path().join("home-docs");
        std::fs::create_dir_all(&home_docs).unwrap();
        std::os::unix::fs::symlink(&home_docs, pfx.join("drive_c/users/steamuser/Documents")).unwrap();

        let made = repair_proton_prefix(&runner, &pfx).unwrap();
        assert!(made > 0);
        assert!(pfx.join("drive_c/users/steamuser/AppData/Local/Temp").is_dir(), "%TEMP% exists");
        assert!(pfx.join("drive_c/windows/temp").is_dir());
        assert!(pfx.join("drive_c/users/steamuser/Contacts").is_dir(), "template folders are copied");
        assert!(!pfx.join("dosdevices").exists(), "Proton makes dosdevices itself");
        assert!(pfx.join("drive_c/users/steamuser/AppData/keep.txt").is_file(), "nothing removed");
        assert_eq!(std::fs::read_dir(&home_docs).unwrap().count(), 0, "symlinked folder untouched");
        // Second run: nothing left to do.
        assert_eq!(repair_proton_prefix(&runner, &pfx).unwrap(), 0);
    }
}
