//! Runner downloads for the BSDs: FreeBSD packages only.
//!
//! Hearth installs Proton/Wine builds made for *this* OS: FreeBSD packages
//! (`.pkg`, from a pkg repository or a folder of packages), unpacked into
//! `~/.local/share/hearth/runners/<name>-<version>/` so no root is needed.
//! Linux builds (GE-Proton tarballs and the like) are never offered on
//! FreeBSD: every candidate must say `FreeBSD:<major>:<arch>` in its
//! manifest (`abi`), and after unpacking its `wine` must be a FreeBSD ELF
//! binary (OSABI 9), else the install is undone.
//!
//! Formats (checked on FreeBSD 15.1, pkg 2.x): a package is a zstd tar with
//! `+COMPACT_MANIFEST` (JSON: name, origin, version, abi, prefix, ...) and
//! absolute file paths (`/usr/local/proton-cachyos/...`). A repository has
//! `packagesite.pkg`, a zstd tar holding `packagesite.yaml`: one JSON object
//! per line with `path` (relative to the repo) and `pkgsize`. The repo's
//! `sum` hashes package metadata, not the file, so a download is checked by
//! size and by the manifest inside it (name, version, abi) instead. `tar`
//! is the base system's bsdtar (libarchive, reads zstd).
//!
//! Kernel modules (ntsync, winesud) and the system-wide pieces stay with the
//! system package; a user runner uses whatever modules are loaded.

use hearth_core::models::{RunnerKind, RunnerRecord};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The fields Hearth reads from a package manifest or repo entry.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PkgInfo {
    pub name: String,
    pub origin: String,
    pub version: String,
    pub abi: String,
    #[serde(default)]
    pub comment: String,
    #[serde(default = "default_prefix")]
    pub prefix: String,
    /// Repo entries: path inside the repo and package file size.
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub pkgsize: Option<u64>,
}

fn default_prefix() -> String {
    "/usr/local".into()
}

/// Ports Hearth knows how to use as a runner: origin → (kind, directory
/// under the package prefix that holds the runner).
pub fn runner_port(origin: &str) -> Option<(RunnerKind, &'static str)> {
    match origin {
        "emulators/proton-cachyos" => Some((RunnerKind::ProtonCachyos, "proton-cachyos")),
        "emulators/wine-proton" => Some((RunnerKind::WineProtonBsd, "wine-proton")),
        _ => None,
    }
}

/// This machine's package ABI, e.g. `FreeBSD:15:amd64`.
pub fn host_abi() -> String {
    let info = hearth_platform::os::current();
    let major = info.release.split(['.', '-']).next().unwrap_or("");
    format!("{}:{}:{}", info.name, major, info.machine)
}

/// A package can run here when it is for the same OS and CPU, built for
/// this major version or an older one (FreeBSD keeps old ABIs working).
pub fn abi_fits(pkg_abi: &str, host: &str) -> Result<(), String> {
    let p: Vec<&str> = pkg_abi.split(':').collect();
    let h: Vec<&str> = host.split(':').collect();
    let (Some(&[pos, pmaj, parch]), Some(&[hos, hmaj, harch])) = (p.get(..3), h.get(..3)) else {
        return Err(format!("unreadable ABI {pkg_abi:?}"));
    };
    if pos != hos {
        return Err(format!("built for {pos}, this machine runs {hos}"));
    }
    if parch != harch && parch != "*" {
        return Err(format!("built for {parch}, this machine is {harch}"));
    }
    match (pmaj.parse::<u32>(), hmaj.parse::<u32>()) {
        (Ok(a), Ok(b)) if a <= b => Ok(()),
        (Ok(a), Ok(b)) => Err(format!("built for {pos} {a}, this machine runs {b}")),
        _ => Err(format!("unreadable ABI {pkg_abi:?}")),
    }
}

/// Which OS an ELF binary was made for (EI_OSABI, byte 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElfOs {
    FreeBsd,
    Linux,
    /// SYSV (0) or another value: not branded for FreeBSD.
    Other(u8),
    NotElf,
}

pub fn elf_os(path: &Path) -> std::io::Result<ElfOs> {
    use std::io::Read;
    let mut head = [0u8; 8];
    let mut f = std::fs::File::open(path)?;
    if f.read(&mut head)? < 8 || &head[..4] != b"\x7fELF" {
        return Ok(ElfOs::NotElf);
    }
    Ok(match head[7] {
        9 => ElfOs::FreeBsd,
        3 => ElfOs::Linux,
        x => ElfOs::Other(x),
    })
}

/// Reads `+COMPACT_MANIFEST` from a `.pkg` file.
pub fn read_pkg(pkg: &Path) -> Result<PkgInfo, String> {
    let out = Command::new("tar").arg("-xOf").arg(pkg).arg("+COMPACT_MANIFEST").output().map_err(|e| format!("tar: {e}"))?;
    if !out.status.success() {
        return Err(format!("{}: not a FreeBSD package ({})", pkg.display(), String::from_utf8_lossy(&out.stderr).trim()));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("{}: manifest: {e}", pkg.display()))
}

/// Parses `packagesite.yaml` (JSON lines).
pub fn parse_packagesite(text: &str) -> Vec<PkgInfo> {
    text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// Where runners come from (`[runners] repos` in config.toml): a folder of
/// `.pkg` files, a local pkg repo, or an http(s) pkg repo URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Dir(PathBuf),
    Url(String),
}

impl Source {
    pub fn parse(s: &str) -> Source {
        if s.starts_with("http://") || s.starts_with("https://") {
            Source::Url(s.trim_end_matches('/').to_owned())
        } else {
            Source::Dir(PathBuf::from(s.strip_prefix("file://").unwrap_or(s)))
        }
    }
}

/// A runner build that could be installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub info: PkgInfo,
    pub kind: RunnerKind,
    pub location: Location,
    /// Why it cannot run here (wrong OS/major/CPU), if so.
    pub unfit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    File(PathBuf),
    Url(String),
}

impl Candidate {
    /// Directory name under the runners folder.
    pub fn dir_name(&self) -> String {
        format!("{}-{}", self.info.name, self.info.version)
    }
}

fn candidate(info: PkgInfo, location: Location, host: &str) -> Option<Candidate> {
    let (kind, _) = runner_port(&info.origin)?;
    let unfit = abi_fits(&info.abi, host).err();
    Some(Candidate { info, kind, location, unfit })
}

/// Runner packages in a folder: its `packagesite.pkg` if it is a repo, else
/// every `*.pkg` in it and in `All/`.
pub fn list_dir(dir: &Path, host: &str) -> Result<Vec<Candidate>, String> {
    let site = dir.join("packagesite.pkg");
    if site.is_file() {
        let text = read_packagesite(&site)?;
        return Ok(parse_packagesite(&text)
            .into_iter()
            .filter_map(|i| {
                let file = dir.join(i.path.clone().unwrap_or_default());
                candidate(i, Location::File(file), host)
            })
            .collect());
    }
    let mut out = Vec::new();
    for d in [dir.to_path_buf(), dir.join("All")] {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            // Only ports Hearth knows, judged by name first (reading a
            // manifest means a tar run per file).
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !name.ends_with(".pkg") || !(name.starts_with("proton-cachyos-") || name.starts_with("wine-proton-")) {
                continue;
            }
            if let Ok(info) = read_pkg(&p)
                && let Some(c) = candidate(info, Location::File(p), host)
            {
                out.push(c);
            }
        }
    }
    Ok(out)
}

fn read_packagesite(site: &Path) -> Result<String, String> {
    let out = Command::new("tar").arg("-xOf").arg(site).arg("packagesite.yaml").output().map_err(|e| format!("tar: {e}"))?;
    if !out.status.success() {
        return Err(format!("{}: {}", site.display(), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Runner packages in an http(s) pkg repo (`<url>/packagesite.pkg`).
pub async fn list_url(url: &str, host: &str, scratch: &Path) -> Result<Vec<Candidate>, String> {
    std::fs::create_dir_all(scratch).map_err(|e| e.to_string())?;
    let site = scratch.join("packagesite.pkg");
    download(&format!("{url}/packagesite.pkg"), &site, None, &mut |_, _| {}).await?;
    let text = read_packagesite(&site)?;
    Ok(parse_packagesite(&text)
        .into_iter()
        .filter_map(|i| {
            let u = format!("{url}/{}", i.path.clone().unwrap_or_default());
            candidate(i, Location::Url(u), host)
        })
        .collect())
}

/// Downloads `url` to `to` (via `<to>.part`); `progress(done, total)`.
/// A known `size` must match exactly.
pub async fn download(url: &str, to: &Path, size: Option<u64>, progress: &mut (dyn FnMut(u64, Option<u64>) + Send)) -> Result<(), String> {
    use std::io::Write;
    let client = reqwest::Client::builder()
        .user_agent(concat!("hearth/", env!("CARGO_PKG_VERSION"), " (BSD game launcher)"))
        .build()
        .map_err(|e| e.to_string())?;
    let mut resp = client.get(url).send().await.and_then(|r| r.error_for_status()).map_err(|e| format!("{url}: {e}"))?;
    let total = resp.content_length().or(size);
    let part = to.with_extension("part");
    let mut f = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut done = 0u64;
    while let Some(chunk) = resp.chunk().await.map_err(|e| format!("{url}: {e}"))? {
        f.write_all(&chunk).map_err(|e| e.to_string())?;
        done += chunk.len() as u64;
        progress(done, total);
    }
    f.sync_all().map_err(|e| e.to_string())?;
    if let Some(s) = size
        && s != done
    {
        let _ = std::fs::remove_file(&part);
        return Err(format!("{url}: got {done} bytes, the repository says {s}"));
    }
    std::fs::rename(&part, to).map_err(|e| e.to_string())
}

/// Unpacks a checked `.pkg` into `runners_dir/<name>-<version>/` and
/// returns the runner record. Refuses non-FreeBSD builds (manifest ABI and
/// the `wine` binary's ELF brand) and leaves nothing behind on failure.
pub fn install_pkg(pkg: &Path, expect: Option<&PkgInfo>, runners_dir: &Path, host: &str) -> Result<RunnerRecord, String> {
    let info = read_pkg(pkg)?;
    if let Some(e) = expect
        && (e.name != info.name || e.version != info.version || e.abi != info.abi)
    {
        return Err(format!(
            "{} is {} {} ({}), expected {} {} ({})",
            pkg.display(),
            info.name,
            info.version,
            info.abi,
            e.name,
            e.version,
            e.abi
        ));
    }
    abi_fits(&info.abi, host)?;
    let (kind, sub) = runner_port(&info.origin).ok_or_else(|| format!("{} is not a runner package Hearth knows", info.origin))?;
    let member = format!("{}/{sub}", info.prefix.trim_end_matches('/'));
    let dest = runners_dir.join(format!("{}-{}", info.name, info.version));
    if dest.exists() {
        return Err(format!("{} is already installed", dest.display()));
    }
    let staging = runners_dir.join(format!(".unpack-{}-{}", info.name, info.version));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let undo = |e: String| {
        let _ = std::fs::remove_dir_all(&staging);
        e
    };
    // Only the runner's own tree; bsdtar drops the leading "/".
    let st = Command::new("tar")
        .arg("-xf")
        .arg(pkg)
        .arg("-C")
        .arg(&staging)
        .arg(&member)
        .status()
        .map_err(|e| undo(format!("tar: {e}")))?;
    if !st.success() {
        return Err(undo(format!("unpacking {} failed", pkg.display())));
    }
    let tree = staging.join(member.trim_start_matches('/'));
    let wine = [tree.join("files/bin/wine"), tree.join("bin/wine")].into_iter().find(|p| p.is_file());
    match wine.as_deref().map(elf_os) {
        Some(Ok(ElfOs::FreeBsd)) => {}
        Some(Ok(other)) => return Err(undo(format!("{}: its wine is not a FreeBSD program ({other:?})", info.name))),
        Some(Err(e)) => return Err(undo(e.to_string())),
        None => return Err(undo(format!("{}: no wine binary inside", info.name))),
    }
    std::fs::rename(&tree, &dest).map_err(|e| undo(e.to_string()))?;
    let _ = std::fs::remove_dir_all(&staging);
    let record = serde_json::json!({ "name": info.name, "origin": info.origin, "version": info.version, "abi": info.abi });
    let _ = std::fs::write(dest.join("hearth-runner.json"), record.to_string());
    Ok(RunnerRecord {
        kind,
        name: format!("{} {}", info.name, info.version),
        version: Some(info.version),
        path: if kind == RunnerKind::WineProtonBsd { dest.join("bin/wine") } else { dest },
        detected: false,
    })
}

/// Runners installed by Hearth (`runners_dir/*/hearth-runner.json`).
pub fn installed(runners_dir: &Path) -> Vec<RunnerRecord> {
    let Ok(rd) = std::fs::read_dir(runners_dir) else { return Vec::new() };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let dir = e.path();
        let Ok(text) = std::fs::read_to_string(dir.join("hearth-runner.json")) else { continue };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
        let origin = v["origin"].as_str().unwrap_or("");
        let Some((kind, _)) = runner_port(origin) else { continue };
        let version = v["version"].as_str().map(str::to_owned);
        out.push(RunnerRecord {
            kind,
            name: format!("{} {}", v["name"].as_str().unwrap_or("runner"), version.as_deref().unwrap_or("")),
            version,
            path: if kind == RunnerKind::WineProtonBsd { dir.join("bin/wine") } else { dir },
            detected: false,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abi_must_match_os_and_cpu() {
        assert!(abi_fits("FreeBSD:15:amd64", "FreeBSD:15:amd64").is_ok());
        assert!(abi_fits("FreeBSD:14:amd64", "FreeBSD:15:amd64").is_ok());
        assert!(abi_fits("FreeBSD:15:*", "FreeBSD:15:amd64").is_ok());
        assert!(abi_fits("FreeBSD:16:amd64", "FreeBSD:15:amd64").unwrap_err().contains("16"));
        assert!(abi_fits("FreeBSD:15:aarch64", "FreeBSD:15:amd64").is_err());
        assert!(abi_fits("Linux:6:x86_64", "FreeBSD:15:amd64").unwrap_err().contains("Linux"));
        assert!(abi_fits("junk", "FreeBSD:15:amd64").is_err());
    }

    #[test]
    fn host_abi_looks_right() {
        let a = host_abi();
        assert_eq!(a.split(':').count(), 3, "{a}");
        #[cfg(target_os = "freebsd")]
        assert!(a.starts_with("FreeBSD:"), "{a}");
    }

    #[test]
    fn repo_lines_become_candidates() {
        let site = r#"{"name":"fossilize","origin":"graphics/fossilize","version":"g1","abi":"FreeBSD:15:amd64","path":"All/fossilize-g1.pkg","pkgsize":10}
{"name":"proton-cachyos","origin":"emulators/proton-cachyos","version":"11.0_1","abi":"FreeBSD:15:amd64","prefix":"/usr/local","path":"All/proton-cachyos-11.0_1.pkg","pkgsize":448}
{"name":"proton-cachyos","origin":"emulators/proton-cachyos","version":"11.0_2","abi":"FreeBSD:16:amd64","path":"All/p.pkg","pkgsize":1}"#;
        let infos = parse_packagesite(site);
        assert_eq!(infos.len(), 3);
        let c: Vec<Candidate> = infos.into_iter().filter_map(|i| candidate(i, Location::Url("u".into()), "FreeBSD:15:amd64")).collect();
        assert_eq!(c.len(), 2, "fossilize is not a runner");
        assert_eq!(c[0].kind, RunnerKind::ProtonCachyos);
        assert!(c[0].unfit.is_none() && c[1].unfit.is_some());
        assert_eq!(c[0].dir_name(), "proton-cachyos-11.0_1");
        assert_eq!(Source::parse("https://pkg.example/FreeBSD:15:amd64/latest/"), Source::Url("https://pkg.example/FreeBSD:15:amd64/latest".into()));
        assert_eq!(Source::parse("file:///srv/pkgs"), Source::Dir("/srv/pkgs".into()));
    }

    #[test]
    fn elf_brand_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x");
        std::fs::write(&p, b"\x7fELF\x02\x01\x01\x03rest").unwrap();
        assert_eq!(elf_os(&p).unwrap(), ElfOs::Linux);
        std::fs::write(&p, b"#!/bin/sh\n").unwrap();
        assert_eq!(elf_os(&p).unwrap(), ElfOs::NotElf);
        #[cfg(target_os = "freebsd")]
        assert_eq!(elf_os(Path::new("/bin/sh")).unwrap(), ElfOs::FreeBsd);
    }
}
