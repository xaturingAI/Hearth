//! The `HOME` a game gets when Hearth's steamclient serves it.
//!
//! Proton's bridge loads `"$HOME/.steam/sdk64/steamclient.so"`. Hearth gives
//! the game a home folder of its own whose `.steam/sdk64/steamclient.so`
//! is Hearth's library, and whose every other top-level entry is a link to
//! the user's real home entry (config, caches, saves outside the prefix),
//! so only the Steam client changes. The real `~/.steam` is never touched;
//! the real Steam client keeps working for the games that still use it.
//!
//! The game home must be **outside** the real home (Hearth uses
//! `$XDG_RUNTIME_DIR`): paths are resolved first, so a link that leads into
//! the real home or `~/.steam` is refused, and no folder loop can form
//! (`home/.local/share/hearth/.../home/...`).

use std::io;
use std::path::{Path, PathBuf};

/// What [`build`] made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Built {
    /// `<home>/.steam/sdk64/steamclient.so`.
    pub steamclient: PathBuf,
    /// Entries a program replaced with a real file or folder inside the
    /// game home (e.g. a config rewritten by rename). They are kept as they
    /// are, not linked; the launch goes on.
    pub skipped: Vec<PathBuf>,
}

fn refuse(msg: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg)
}

/// Builds (or refreshes) `dir` as a home for a game: `dir/.steam/sdk64/
/// steamclient.so` → `lib`, and a link for every other entry of `real`.
/// Links Hearth made to entries `real` no longer has are removed. Nothing
/// in `real` is created, changed or removed.
pub fn build(real: &Path, lib: &Path, dir: &Path) -> io::Result<Built> {
    if !lib.is_file() {
        return Err(io::Error::new(io::ErrorKind::NotFound, format!("Hearth's steamclient library is missing: {}", lib.display())));
    }
    let real = real.canonicalize()?;
    let lib = lib.canonicalize()?;
    // Where `dir` really is (through any links), before creating anything.
    let resolved = resolve_new(dir)?;
    if resolved.starts_with(&real) || real.starts_with(&resolved) {
        return Err(refuse(format!("the game's home ({}) must be outside the real home ({})", resolved.display(), real.display())));
    }
    std::fs::create_dir_all(&resolved)?;
    let dir = resolved;
    // Hearth's own .steam: a real folder here, never a link anywhere else.
    let steam = dir.join(".steam");
    if steam.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
        std::fs::remove_file(&steam)?;
    }
    let sdk64 = steam.join("sdk64");
    std::fs::create_dir_all(&sdk64)?;
    if !sdk64.canonicalize()?.starts_with(&dir) {
        return Err(refuse(format!("{} leads outside the game's home", sdk64.display())));
    }
    let so = sdk64.join("steamclient.so");
    if !replace_link(&lib, &so)? {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{} exists and is not a link; remove it", so.display())));
    }
    // Mirror the rest of the real home.
    let mut skipped = Vec::new();
    let mut wanted = std::collections::HashSet::new();
    for e in std::fs::read_dir(&real)? {
        let e = e?;
        let name = e.file_name();
        if name == ".steam" {
            continue;
        }
        wanted.insert(name.clone());
        let link = dir.join(&name);
        if !replace_link(&e.path(), &link)? {
            skipped.push(link);
        }
    }
    // Drop links Hearth made (exactly `<real>/<name>`) whose entry is gone.
    for e in std::fs::read_dir(&dir)? {
        let e = e?;
        let name = e.file_name();
        if name == ".steam" || wanted.contains(&name) {
            continue;
        }
        let p = e.path();
        if std::fs::read_link(&p).is_ok_and(|t| t == real.join(&name)) {
            std::fs::remove_file(&p)?;
        }
    }
    skipped.sort();
    Ok(Built { steamclient: so, skipped })
}

/// `p` with every existing part resolved through links (the rest appended
/// as written). A missing part ending in `..` has no file name and is
/// refused, so `..` cannot step out of a resolved folder.
fn resolve_new(p: &Path) -> io::Result<PathBuf> {
    let mut missing = Vec::new();
    let mut cur = p.to_path_buf();
    loop {
        match cur.canonicalize() {
            Ok(base) => {
                let mut out = base;
                for part in missing.iter().rev() {
                    out.push(part);
                }
                return Ok(out);
            }
            Err(_) => {
                let name = cur.file_name().ok_or_else(|| refuse(format!("cannot place a folder at {}", p.display())))?.to_owned();
                missing.push(name);
                cur = cur.parent().map(Path::to_path_buf).filter(|x| !x.as_os_str().is_empty()).unwrap_or_else(|| PathBuf::from("."));
            }
        }
    }
}

/// Makes `link` a symlink to `target`, replacing an older link. Returns
/// false (and leaves it alone) when `link` is a real file or folder.
/// Another process making the same link at the same time is fine.
fn replace_link(target: &Path, link: &Path) -> io::Result<bool> {
    match link.symlink_metadata() {
        Ok(m) if m.file_type().is_symlink() => {
            if std::fs::read_link(link)? == target {
                return Ok(true);
            }
            std::fs::remove_file(link)?;
        }
        Ok(_) => return Ok(false),
        Err(_) => {}
    }
    match std::os::unix::fs::symlink(target, link) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && std::fs::read_link(link).is_ok_and(|t| t == target) => Ok(true),
        Err(e) => Err(e),
    }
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

    /// A real home with the common layout: `.steam` is itself a link to
    /// the Steam folder, `sdk64` links to Valve's client.
    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let real = t.path().join("home");
        std::fs::create_dir_all(real.join(".local/share/Steam/linux64")).unwrap();
        std::fs::write(real.join(".local/share/Steam/linux64/steamclient.so"), "valve").unwrap();
        std::fs::create_dir_all(real.join(".steamdir")).unwrap();
        std::os::unix::fs::symlink(real.join(".local/share/Steam/linux64"), real.join(".steamdir/sdk64")).unwrap();
        std::os::unix::fs::symlink(real.join(".steamdir"), real.join(".steam")).unwrap();
        std::fs::create_dir_all(real.join(".config/app")).unwrap();
        std::fs::write(real.join(".bashrc"), "rc").unwrap();
        std::fs::create_dir_all(real.join("Games")).unwrap();
        let lib = t.path().join("lib/libhearth_steamclient.so");
        std::fs::create_dir_all(lib.parent().unwrap()).unwrap();
        std::fs::write(&lib, "hearth").unwrap();
        let dir = t.path().join("run/hearth-steamclient-home");
        (t, real, lib, dir)
    }

    /// sh-points-at-hearth + sh-real-untouched (normal case).
    #[test]
    fn builds_a_home_that_points_at_hearth() {
        let (_t, real, lib, dir) = setup();
        let before = snapshot(&real);
        let b = build(&real, &lib, &dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        assert_eq!(b.steamclient, dir.join(".steam/sdk64/steamclient.so"));
        assert!(b.skipped.is_empty());
        assert_eq!(std::fs::read_to_string(&b.steamclient).unwrap(), "hearth");
        assert_eq!(b.steamclient.canonicalize().unwrap(), lib.canonicalize().unwrap());
        let realc = real.canonicalize().unwrap();
        for name in [".config", ".bashrc", "Games", ".local", ".steamdir"] {
            assert_eq!(std::fs::read_link(dir.join(name)).unwrap(), realc.join(name), "{name}");
        }
        assert_eq!(std::fs::read_to_string(dir.join(".bashrc")).unwrap(), "rc");
        assert!(!dir.join(".steam").symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_dir(dir.join(".steam")).unwrap().count(), 1);
        assert_eq!(snapshot(&real), before, "the real home must not change");
        assert_eq!(std::fs::read_to_string(real.join(".steam/sdk64/steamclient.so")).unwrap(), "valve");
    }

    /// sh-real-untouched: every way into the real home is refused, and the
    /// real home (and Valve's client behind ~/.steam) stays as it was.
    #[test]
    fn never_builds_inside_the_real_home() {
        let (t, real, lib, _dir) = setup();
        let before = snapshot(&real);
        // Inside the real home, inside ~/.steam (a link), and the home itself.
        for d in [real.join(".local/share/hearth/steamclient/home"), real.join(".steam/hearth"), real.clone()] {
            assert!(build(&real, &lib, &d).is_err(), "{}", d.display());
        }
        // A link outside that leads into the real home.
        let sneaky = t.path().join("sneaky");
        std::os::unix::fs::symlink(&real, &sneaky).unwrap();
        assert!(build(&real, &lib, &sneaky.join("home")).is_err());
        let sneaky2 = t.path().join("sneaky2");
        std::os::unix::fs::symlink(real.join(".steam"), &sneaky2).unwrap();
        assert!(build(&real, &lib, &sneaky2).is_err());
        // A home that contains the real home.
        assert!(build(&real, &lib, t.path()).is_err());
        // '..' in the part that does not exist yet.
        assert!(build(&real, &lib, &t.path().join("run/x/../../home/y")).is_err());
        assert_eq!(snapshot(&real), before);
        assert_eq!(std::fs::read_to_string(real.join(".steam/sdk64/steamclient.so")).unwrap(), "valve");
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
    }

    /// sh-stays-current: refresh adds and drops links, keeps the player's
    /// and programs' own files (and their own links), follows a moved
    /// library, and is idempotent.
    #[test]
    fn refresh_adds_and_drops_links() {
        let (t, real, lib, dir) = setup();
        build(&real, &lib, &dir).unwrap();
        std::fs::write(real.join(".newrc"), "n").unwrap();
        std::fs::remove_file(real.join(".bashrc")).unwrap();
        std::fs::write(dir.join("mine.txt"), "keep").unwrap();
        // A link a program made that points into the real home (not one of ours).
        std::os::unix::fs::symlink(real.join("Games"), dir.join("MyGames")).unwrap();
        let lib2 = lib.with_file_name("v2.so");
        std::fs::write(&lib2, "hearth2").unwrap();
        build(&real, &lib2, &dir).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join(".newrc")).unwrap(), "n");
        assert!(dir.join(".bashrc").symlink_metadata().is_err());
        assert_eq!(std::fs::read_to_string(dir.join("mine.txt")).unwrap(), "keep");
        assert!(dir.join("MyGames").symlink_metadata().is_ok(), "someone else's link was removed");
        assert_eq!(std::fs::read_to_string(dir.join(".steam/sdk64/steamclient.so")).unwrap(), "hearth2");
        let once = snapshot(&dir);
        build(&real, &lib2, &dir).unwrap();
        assert_eq!(snapshot(&dir), once);
        drop(t);
    }

    /// A program replaced a mirrored entry with a real file: the launch
    /// goes on and the entry is reported, not overwritten.
    #[test]
    fn replaced_entries_are_skipped_not_fatal() {
        let (_t, real, lib, dir) = setup();
        build(&real, &lib, &dir).unwrap();
        std::fs::remove_file(dir.join(".bashrc")).unwrap();
        std::fs::write(dir.join(".bashrc"), "rewritten").unwrap();
        let b = build(&real, &lib, &dir).unwrap();
        assert_eq!(b.skipped, [dir.canonicalize().unwrap().join(".bashrc")]);
        assert_eq!(std::fs::read_to_string(dir.join(".bashrc")).unwrap(), "rewritten");
        // But Hearth's own steamclient.so must be the link.
        std::fs::remove_file(dir.join(".steam/sdk64/steamclient.so")).unwrap();
        std::fs::write(dir.join(".steam/sdk64/steamclient.so"), "x").unwrap();
        assert_eq!(build(&real, &lib, &dir).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    }

    /// Launches building the same home at once all succeed (fresh homes,
    /// many rounds, so link creation really races).
    #[test]
    fn concurrent_builds_both_succeed() {
        let (_t, real, lib, dir) = setup();
        let start = std::sync::Barrier::new(8);
        for round in 0..100 {
            let d = dir.with_file_name(format!("race{round}"));
            let results = std::thread::scope(|s| {
                let hs: Vec<_> = (0..8)
                    .map(|_| {
                        s.spawn(|| {
                            start.wait();
                            build(&real, &lib, &d).map(|_| ())
                        })
                    })
                    .collect();
                hs.into_iter().map(|h| h.join().unwrap()).collect::<Vec<_>>()
            });
            assert!(results.iter().all(Result::is_ok), "round {round}: {results:?}");
        }
    }
}
