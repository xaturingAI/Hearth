//! Controller backends available on this machine (build prompt §8):
//! evdev nodes, the SDL3 library, and FreeBSD's gamepad drivers.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvdevNodes {
    pub total: usize,
    pub readable: usize,
}

/// Counts `/dev/input/event*` and how many this user can open for reading.
pub fn evdev_nodes(dir: &Path) -> EvdevNodes {
    let Ok(entries) = std::fs::read_dir(dir) else { return EvdevNodes { total: 0, readable: 0 } };
    let nodes: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("event")))
        .collect();
    let readable = nodes.iter().filter(|p| std::fs::File::open(p).is_ok()).count();
    EvdevNodes { total: nodes.len(), readable }
}

/// Path of an installed SDL3 shared library, if any.
pub fn sdl3_library() -> Option<PathBuf> {
    ["/usr/local/lib", "/usr/lib", "/usr/pkg/lib"].iter().find_map(|dir| {
        std::fs::read_dir(dir).ok()?.filter_map(Result::ok).map(|e| e.path()).find(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("libSDL3.so"))
        })
    })
}

/// FreeBSD kernel drivers for game controllers (hgame(4), xb360gp(4),
/// ps4dshock(4), usbhid(4)). Names are the kernel module names.
pub const FREEBSD_PAD_DRIVERS: &[&str] = &["usbhid", "hgame", "xb360gp", "ps4dshock"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_event_nodes_only() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("event0"), b"").unwrap();
        std::fs::write(dir.path().join("event1"), b"").unwrap();
        std::fs::write(dir.path().join("mouse0"), b"").unwrap();
        assert_eq!(evdev_nodes(dir.path()), EvdevNodes { total: 2, readable: 2 });
        assert_eq!(evdev_nodes(&dir.path().join("none")).total, 0);
    }
}
