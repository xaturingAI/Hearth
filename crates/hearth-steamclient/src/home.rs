//! The `HOME` a game gets when Hearth's steamclient serves it.
//!
//! Proton's bridge loads `"$HOME/.steam/sdk64/steamclient.so"`. Hearth gives
//! the game a home folder of its own whose `.steam/sdk64/steamclient.so`
//! is Hearth's library, and whose every other top-level entry is a link to
//! the user's real home entry (config, caches, saves outside the prefix),
//! so only the Steam client changes. The real `~/.steam` is never touched;
//! the real Steam client keeps working for the games that still use it.

use std::io;
use std::path::{Path, PathBuf};

/// Builds (or refreshes) `dir` as a home for a game: `dir/.steam/sdk64/
/// steamclient.so` → `lib`, and a link for every other entry of `real`.
/// Links that point at entries `real` no longer has are removed. Nothing in
/// `real` is created, changed or removed.
pub fn build(real: &Path, lib: &Path, dir: &Path) -> io::Result<PathBuf> {
    if !lib.is_file() {
        return Err(io::Error::new(io::ErrorKind::NotFound, format!("Hearth's steamclient library is missing: {}", lib.display())));
    }
    let real = real.canonicalize()?;
    let lib = lib.canonicalize()?;
    if dir.starts_with(real.join(".steam")) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "the game's home may not be inside the real ~/.steam"));
    }
    std::fs::create_dir_all(dir)?;
    // Hearth's own .steam (a real folder here, never a link to the real one).
    let steam = dir.join(".steam");
    if steam.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
        std::fs::remove_file(&steam)?;
    }
    let sdk64 = steam.join("sdk64");
    std::fs::create_dir_all(&sdk64)?;
    replace_link(&lib, &sdk64.join("steamclient.so"))?;
    // Mirror the rest of the real home.
    let mut wanted = std::collections::HashSet::new();
    for e in std::fs::read_dir(&real)? {
        let e = e?;
        let name = e.file_name();
        if name == ".steam" {
            continue;
        }
        wanted.insert(name.clone());
        replace_link(&e.path(), &dir.join(&name))?;
    }
    // Drop links to entries that are gone (only links Hearth made: links
    // into the real home).
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name();
        if name == ".steam" || wanted.contains(&name) {
            continue;
        }
        let p = e.path();
        if let Ok(t) = std::fs::read_link(&p)
            && t.starts_with(&real)
        {
            std::fs::remove_file(&p)?;
        }
    }
    Ok(sdk64.join("steamclient.so"))
}

/// Makes `link` a symlink to `target`, replacing an older link. Refuses
/// to replace anything that is not a symlink.
fn replace_link(target: &Path, link: &Path) -> io::Result<()> {
    match link.symlink_metadata() {
        Ok(m) if m.file_type().is_symlink() => {
            if std::fs::read_link(link)? == target {
                return Ok(());
            }
            std::fs::remove_file(link)?;
        }
        Ok(_) => return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{} exists and is not a link", link.display()))),
        Err(_) => {}
    }
    std::os::unix::fs::symlink(target, link)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// Every path under `root` (not following links) with what it is.
    fn snapshot(root: &Path) -> BTreeMap<PathBuf, String> {
        let mut out = BTreeMap::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap() {
                let p = e.unwrap().path();
                let m = p.symlink_metadata().unwrap();
                let what = if m.file_type().is_symlink() {
                    format!("link {}", std::fs::read_link(&p).unwrap().display())
                } else if m.is_dir() {
                    stack.push(p.clone());
                    "dir".into()
                } else {
                    format!("file {}", std::fs::read_to_string(&p).unwrap_or_default())
                };
                out.insert(p.strip_prefix(root).unwrap().to_path_buf(), what);
            }
        }
        out
    }

    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let real = t.path().join("home");
        std::fs::create_dir_all(real.join(".steam/sdk64")).unwrap();
        std::fs::write(real.join(".steam/sdk64/steamclient.so"), "valve").unwrap();
        std::fs::create_dir_all(real.join(".config/app")).unwrap();
        std::fs::write(real.join(".bashrc"), "rc").unwrap();
        std::fs::create_dir_all(real.join("Games")).unwrap();
        let lib = t.path().join("lib/libhearth_steamclient.so");
        std::fs::create_dir_all(lib.parent().unwrap()).unwrap();
        std::fs::write(&lib, "hearth").unwrap();
        let dir = t.path().join("data/steamclient/home");
        (t, real, lib, dir)
    }

    /// sh-points-at-hearth + sh-mirrors-home + sh-real-untouched.
    #[test]
    fn builds_a_home_that_points_at_hearth() {
        let (_t, real, lib, dir) = setup();
        let before = snapshot(&real);
        let so = build(&real, &lib, &dir).unwrap();
        assert_eq!(so, dir.join(".steam/sdk64/steamclient.so"));
        assert_eq!(std::fs::read_to_string(&so).unwrap(), "hearth");
        assert_eq!(so.canonicalize().unwrap(), lib.canonicalize().unwrap());
        // Every other real entry is reachable and is a link to it.
        let realc = real.canonicalize().unwrap();
        for name in [".config", ".bashrc", "Games"] {
            assert_eq!(std::fs::read_link(dir.join(name)).unwrap(), realc.join(name), "{name}");
        }
        assert_eq!(std::fs::read_to_string(dir.join(".bashrc")).unwrap(), "rc");
        // .steam is Hearth's own folder, not a link to the real one.
        assert!(!dir.join(".steam").symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_dir(dir.join(".steam")).unwrap().count(), 1);
        assert_eq!(snapshot(&real), before, "the real home must not change");
    }

    /// sh-refuses-missing-lib.
    #[test]
    fn refuses_without_the_library() {
        let (_t, real, lib, dir) = setup();
        std::fs::remove_file(&lib).unwrap();
        let before = snapshot(&real);
        let err = build(&real, &lib, &dir).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert!(err.to_string().contains("steamclient library is missing"), "{err}");
        assert!(!dir.exists());
        assert_eq!(snapshot(&real), before);
        // Inside the real ~/.steam is refused too.
        std::fs::write(&lib, "hearth").unwrap();
        assert!(build(&real, &lib, &real.join(".steam/hearth")).is_err());
        assert_eq!(snapshot(&real), before);
    }

    /// sh-stays-current.
    #[test]
    fn refresh_adds_and_drops_links() {
        let (_t, real, lib, dir) = setup();
        build(&real, &lib, &dir).unwrap();
        std::fs::write(real.join(".newrc"), "n").unwrap();
        std::fs::remove_file(real.join(".bashrc")).unwrap();
        // A file the user put in Hearth's home is never removed.
        std::fs::write(dir.join("mine.txt"), "keep").unwrap();
        // The library moved: the link follows.
        let lib2 = lib.with_file_name("v2.so");
        std::fs::write(&lib2, "hearth2").unwrap();
        build(&real, &lib2, &dir).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join(".newrc")).unwrap(), "n");
        assert!(dir.join(".bashrc").symlink_metadata().is_err());
        assert_eq!(std::fs::read_to_string(dir.join("mine.txt")).unwrap(), "keep");
        assert_eq!(std::fs::read_to_string(dir.join(".steam/sdk64/steamclient.so")).unwrap(), "hearth2");
        // Running twice changes nothing.
        let once = snapshot(&dir);
        build(&real, &lib2, &dir).unwrap();
        assert_eq!(snapshot(&dir), once);
    }
}
