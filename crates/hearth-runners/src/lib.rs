//! Runners: what runs a game (build prompt §5). Phase 1 = detection and the
//! support table; Phase 4: launch commands (`launch`) and PE headers (`pe`).

pub mod catalog;
pub mod launch;
pub mod pe;
pub mod shaders;
pub mod tricks;

use hearth_core::models::{PeArch, RunnerKind, RunnerRecord};
use hearth_platform::os::Os;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Our FreeBSD-native Proton build (emulators/proton-cachyos).
pub const PROTON_CACHYOS_DIR: &str = "/usr/local/proton-cachyos";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Support {
    Yes,
    No(&'static str),
    Partial(&'static str),
}

/// Can a runner of this kind run a game of this architecture on this OS?
/// Encodes the platform table of the build prompt §2.
pub fn supports(kind: RunnerKind, os: Os, arch: PeArch) -> Support {
    use RunnerKind as K;
    match (kind, os) {
        (K::Native | K::Custom, _) => Support::Yes,
        (K::ProtonCachyos, Os::FreeBsd) => Support::Yes,
        (K::ProtonCachyos, _) => Support::No("proton-cachyos here is a FreeBSD-native build"),
        (K::WineProtonBsd | K::Linuxulator, Os::FreeBsd) => Support::Yes,
        (K::WineProtonBsd | K::Linuxulator, _) => Support::No("FreeBSD only"),
        (K::ProtonLinux, Os::Linux) => Support::Yes,
        (K::ProtonLinux, Os::FreeBsd) => Support::Partial("only inside the Linuxulator (Steam via linux-steam-utils)"),
        (K::ProtonLinux, _) => Support::No("needs Linux or the FreeBSD Linuxulator"),
        (K::Wine, Os::OpenBsd | Os::NetBsd) if arch == PeArch::X86 => {
            Support::No("only 64-bit Windows programs run on this OS (no WoW64)")
        }
        (K::Wine, Os::OpenBsd) => Support::Partial("experimental Wine, -current/snapshots only"),
        (K::Wine, _) => Support::Yes,
    }
}

/// Something detection noticed that the user should know (shown by --doctor).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub path: PathBuf,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct Detection {
    pub runners: Vec<RunnerRecord>,
    pub notes: Vec<Note>,
}

/// Reads a Proton `version` file: "<timestamp> <name>" -> "<name>".
pub fn parse_proton_version(text: &str) -> Option<String> {
    let line = text.lines().next()?.trim();
    Some(line.split_once(' ').map_or(line, |(_, name)| name).trim().to_owned()).filter(|s| !s.is_empty())
}

fn proton_dir(dir: &Path, kind: RunnerKind, name: &str) -> Result<RunnerRecord, String> {
    if !dir.join("proton").is_file() {
        return Err("no `proton` script".into());
    }
    let version = std::fs::read_to_string(dir.join("version")).ok().and_then(|t| parse_proton_version(&t));
    Ok(RunnerRecord { kind, name: name.to_owned(), version, path: dir.to_path_buf(), detected: true })
}

/// Version of a FreeBSD package, from `pkg query`. None if not installed.
fn pkg_version(name: &str) -> Option<String> {
    let out = Command::new("pkg").args(["query", "%v", name]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let v = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!v.is_empty()).then_some(v)
}

/// `wine --version` -> "wine-11.23" -> "11.23".
fn wine_version(wine: &Path) -> Option<String> {
    let out = Command::new(wine).arg("--version").output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!s.is_empty()).then(|| s.trim_start_matches("wine-").to_owned())
}

/// Finds runners on this machine plus the user's custom directories.
pub fn detect(os: Os, custom_dirs: &[PathBuf]) -> Detection {
    let mut d = Detection::default();

    if os == Os::FreeBsd {
        match proton_dir(Path::new(PROTON_CACHYOS_DIR), RunnerKind::ProtonCachyos, "proton-cachyos") {
            Ok(r) => d.runners.push(r),
            Err(_) if !Path::new(PROTON_CACHYOS_DIR).exists() => {}
            Err(e) => d.notes.push(Note { path: PROTON_CACHYOS_DIR.into(), message: e }),
        }
        // wine and wine-devel both install /usr/local/bin/wine (they conflict);
        // wine-proton installs its own tree.
        for (pkg, kind, path) in [
            ("wine", RunnerKind::Wine, "/usr/local/bin/wine"),
            ("wine-devel", RunnerKind::Wine, "/usr/local/bin/wine"),
            ("wine-proton", RunnerKind::WineProtonBsd, "/usr/local/wine-proton/bin/wine"),
        ] {
            if let Some(version) = pkg_version(pkg) {
                if Path::new(path).is_file() {
                    d.runners.push(RunnerRecord {
                        kind,
                        name: pkg.to_owned(),
                        version: Some(version),
                        path: path.into(),
                        detected: true,
                    });
                } else {
                    d.notes.push(Note { path: path.into(), message: format!("package {pkg} is installed but {path} is missing") });
                }
            }
        }
    }

    // A `wine` on PATH that no package explained (self-built, pkgsrc, ...).
    if let Some(wine) = which("wine") {
        let real = std::fs::canonicalize(&wine).unwrap_or(wine.clone());
        let known = d.runners.iter().any(|r| std::fs::canonicalize(&r.path).ok().as_ref() == Some(&real));
        if !known {
            d.runners.push(RunnerRecord {
                kind: RunnerKind::Wine,
                name: "wine (PATH)".into(),
                version: wine_version(&wine),
                path: wine,
                detected: true,
            });
        }
    }

    for dir in custom_dirs {
        let rec = if dir.join("proton").is_file() {
            proton_dir(dir, RunnerKind::Custom, "custom proton")
        } else if dir.join("bin/wine").is_file() {
            Ok(RunnerRecord {
                kind: RunnerKind::Custom,
                name: "custom wine".into(),
                version: wine_version(&dir.join("bin/wine")),
                path: dir.clone(),
                detected: false,
            })
        } else {
            Err("neither a `proton` script nor `bin/wine` found".into())
        };
        match rec {
            Ok(mut r) => {
                r.detected = false;
                d.runners.push(r)
            }
            Err(message) => d.notes.push(Note { path: dir.clone(), message }),
        }
    }
    d
}

/// First executable `name` on PATH.
pub fn which(name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    std::env::var_os("PATH").and_then(|p| {
        std::env::split_paths(&p).map(|d| d.join(name)).find(|c| {
            std::fs::metadata(c).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proton_version_file() {
        assert_eq!(
            parse_proton_version("1792530497 cachyos-11.0-20261015-slr\n").as_deref(),
            Some("cachyos-11.0-20261015-slr")
        );
        assert_eq!(parse_proton_version("GE-Proton9-20").as_deref(), Some("GE-Proton9-20"));
        assert_eq!(parse_proton_version(""), None);
    }

    #[test]
    fn support_table() {
        assert_eq!(supports(RunnerKind::ProtonCachyos, Os::FreeBsd, PeArch::X86_64), Support::Yes);
        assert!(matches!(supports(RunnerKind::Wine, Os::OpenBsd, PeArch::X86), Support::No(_)));
        assert!(matches!(supports(RunnerKind::Wine, Os::NetBsd, PeArch::X86), Support::No(_)));
        assert_eq!(supports(RunnerKind::Wine, Os::NetBsd, PeArch::X86_64), Support::Yes);
        assert!(matches!(supports(RunnerKind::ProtonLinux, Os::FreeBsd, PeArch::X86_64), Support::Partial(_)));
    }

    #[test]
    fn custom_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("my-proton");
        std::fs::create_dir(&good).unwrap();
        std::fs::write(good.join("proton"), "#!/bin/sh\n").unwrap();
        std::fs::write(good.join("version"), "1 my-build-1\n").unwrap();
        let bad = dir.path().join("empty");
        std::fs::create_dir(&bad).unwrap();

        let d = detect(Os::Other, &[good.clone(), bad.clone()]);
        let r = d.runners.iter().find(|r| r.path == good).unwrap();
        assert_eq!(r.kind, RunnerKind::Custom);
        assert_eq!(r.version.as_deref(), Some("my-build-1"));
        assert!(!r.detected);
        assert!(d.notes.iter().any(|n| n.path == bad));
    }
}
