//! Hearth as a login-screen session (like Steam's Big Picture session on a
//! Steam Deck): the display manager (SDDM) starts `hearth session run`,
//! which runs Hearth's console mode inside gamescope (Cage if gamescope is
//! missing, else plain fullscreen). No compositor of Hearth's own.
//!
//! From the console the user can power off, restart, log out, or switch to
//! a desktop they have installed (Plasma, Hyprland, ...): Hearth writes
//! the choice to a hand-over file and exits; `run` then starts that
//! desktop's own session command in place of itself.

use std::path::{Path, PathBuf};

/// A desktop session the display manager offers (a `.desktop` file in
/// `wayland-sessions` or `xsessions`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Desktop {
    /// File stem, e.g. `plasma` (what the config stores).
    pub id: String,
    pub name: String,
    pub exec: String,
    pub wayland: bool,
}

/// Where session files live on the BSDs and Linux.
pub const SESSION_DIRS: [(&str, bool); 4] =
    [("/usr/local/share/wayland-sessions", true), ("/usr/local/share/xsessions", false), ("/usr/share/wayland-sessions", true), ("/usr/share/xsessions", false)];

/// Reads one session file: `Name=` and `Exec=` from `[Desktop Entry]`;
/// `Hidden=true`/`NoDisplay=true` and Hearth's own session are left out.
pub fn parse_session(id: &str, text: &str, wayland: bool) -> Option<Desktop> {
    let mut in_entry = false;
    let (mut name, mut exec, mut hidden) = (None, None, false);
    for l in text.lines() {
        let l = l.trim();
        if l.starts_with('[') {
            in_entry = l == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        if let Some(v) = l.strip_prefix("Name=") {
            name.get_or_insert_with(|| v.to_owned());
        } else if let Some(v) = l.strip_prefix("Exec=") {
            exec = Some(v.to_owned());
        } else if l == "Hidden=true" || l == "NoDisplay=true" {
            hidden = true;
        }
    }
    let exec = exec.filter(|e| !e.trim().is_empty())?;
    if hidden || id == "hearth" || exec.contains("hearth session") {
        return None;
    }
    Some(Desktop { id: id.to_owned(), name: name.unwrap_or_else(|| id.to_owned()), exec, wayland })
}

/// The desktops installed on this machine, Wayland first, each id once.
pub fn desktops() -> Vec<Desktop> {
    desktops_in(&SESSION_DIRS.iter().map(|(d, w)| (PathBuf::from(d), *w)).collect::<Vec<_>>())
}

pub fn desktops_in(dirs: &[(PathBuf, bool)]) -> Vec<Desktop> {
    let mut out: Vec<Desktop> = Vec::new();
    for (dir, wayland) in dirs {
        let Ok(rd) = std::fs::read_dir(dir) else { continue };
        let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "desktop")).collect();
        files.sort();
        for f in files {
            let Some(id) = f.file_stem().map(|s| s.to_string_lossy().into_owned()) else { continue };
            if out.iter().any(|d| d.id == id) {
                continue;
            }
            if let Some(d) = std::fs::read_to_string(&f).ok().and_then(|t| parse_session(&id, &t, *wayland)) {
                out.push(d);
            }
        }
    }
    out
}

/// Is this Hearth running as the login session (`hearth session run`)?
pub fn in_session() -> bool {
    std::env::var_os("HEARTH_SESSION").is_some()
}

/// The hand-over file: the desktop to start after Hearth exits.
fn next_file() -> Option<PathBuf> {
    std::env::var_os("HEARTH_SESSION_NEXT").map(PathBuf::from)
}

/// Asks the session to start `desktop` once Hearth has exited.
pub fn request_desktop(desktop: &Desktop) -> std::io::Result<()> {
    let f = next_file().ok_or_else(|| std::io::Error::other("not running as Hearth's login session"))?;
    std::fs::write(f, &desktop.id)
}

/// Power actions through ConsoleKit2 (FreeBSD; the active session may use
/// them without root), else systemd-logind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Power {
    Off,
    Restart,
}

pub fn power_command(p: Power, consolekit: bool) -> Vec<String> {
    let (ck, logind) = match p {
        Power::Off => ("PowerOff", "PowerOff"),
        Power::Restart => ("Reboot", "Reboot"),
    };
    let v: Vec<&str> = if consolekit {
        vec!["dbus-send", "--system", "--print-reply", "--dest=org.freedesktop.ConsoleKit", "/org/freedesktop/ConsoleKit/Manager", ck, "boolean:true"]
    } else {
        vec!["dbus-send", "--system", "--print-reply", "--dest=org.freedesktop.login1", "/org/freedesktop/login1", logind, "boolean:true"]
    };
    let mut v: Vec<String> = v.into_iter().map(str::to_owned).collect();
    // The method name is interface-qualified.
    let iface = if consolekit { "org.freedesktop.ConsoleKit.Manager." } else { "org.freedesktop.login1.Manager." };
    let i = v.len() - 2;
    v[i] = format!("{iface}{}", v[i]);
    v
}

pub fn power(p: Power) -> std::io::Result<()> {
    let ck = std::process::Command::new("dbus-send")
        .args(["--system", "--print-reply", "--dest=org.freedesktop.ConsoleKit", "/org/freedesktop/ConsoleKit/Manager", "org.freedesktop.ConsoleKit.Manager.CanPowerOff"])
        .output()
        .is_ok_and(|o| o.status.success());
    let cmd = power_command(p, ck);
    let st = std::process::Command::new(&cmd[0]).args(&cmd[1..]).status()?;
    if st.success() { Ok(()) } else { Err(std::io::Error::other(format!("{} said no", cmd[0]))) }
}

/// The ways `run` can show Hearth's console, best first: gamescope
/// (fullscreen), then Cage. (Hearth alone cannot run at the login screen:
/// it needs a display server.)
pub fn wrappers(hearth: &Path, have: impl Fn(&str) -> bool) -> Vec<Vec<String>> {
    let h = hearth.to_string_lossy().into_owned();
    let mut v = Vec::new();
    if have("gamescope") {
        v.push(vec!["gamescope".into(), "-f".into(), "--".into(), h.clone(), "--console".into()]);
    }
    if have("cage") {
        v.push(vec!["cage".into(), "--".into(), h, "--console".into()]);
    }
    v
}

/// A wrapper that ended this fast without success never showed Hearth.
pub const FAILED_START: std::time::Duration = std::time::Duration::from_secs(5);

/// The desktop to fall back to when no wrapper works: the remembered one,
/// else the first installed (Wayland first).
pub fn fallback_desktop(remembered: &str, all: &[Desktop]) -> Option<Desktop> {
    all.iter().find(|d| d.id == remembered).or_else(|| all.first()).cloned()
}

fn on_path(prog: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(prog).is_file()))
}

/// `hearth session run`: the login session. Returns only on failure (it
/// ends by exiting, or by becoming the chosen desktop).
pub fn run() -> anyhow::Result<()> {
    use std::os::unix::process::CommandExt;
    let hearth = std::env::current_exe()?;
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let next = dir.join(format!("hearth-session-next-{}", std::process::id()));
    let _ = std::fs::remove_file(&next);
    let mut shown = false;
    for cmd in wrappers(&hearth, on_path) {
        let started = std::time::Instant::now();
        let status = std::process::Command::new(&cmd[0]).args(&cmd[1..]).env("HEARTH_SESSION", "1").env("HEARTH_SESSION_NEXT", &next).status();
        let failed_fast = started.elapsed() < FAILED_START && !status.as_ref().is_ok_and(|s| s.success());
        if !failed_fast {
            shown = true;
            break;
        }
        tracing::warn!("{} could not show Hearth ({status:?}); trying the next way", cmd[0]);
    }
    let mut chosen = std::fs::read_to_string(&next).ok().map(|s| s.trim().to_owned());
    if !shown {
        // Never leave the user at a black screen: start a desktop.
        let remembered = crate::context::Context::open().map(|c| c.config.console.desktop_session.clone()).unwrap_or_default();
        chosen = fallback_desktop(&remembered, &desktops()).map(|d| d.id);
    }
    let _ = std::fs::remove_file(&next);
    if let Some(d) = chosen.and_then(|id| desktops().into_iter().find(|d| d.id == id)) {
        // Become the desktop session, as the display manager would start it.
        let err = std::process::Command::new("/bin/sh").args(["-c", &format!("exec {}", d.exec)]).exec();
        anyhow::bail!("starting {}: {err}", d.name);
    }
    Ok(())
}

/// The session file for the display manager (install it as root into
/// `/usr/local/share/wayland-sessions/hearth.desktop`).
/// Started like Plasma's session: in a ConsoleKit session (power off from
/// the console) with a D-Bus session bus, when those tools exist.
pub fn desktop_file(hearth: &Path) -> String {
    desktop_file_with(hearth, |p| Path::new(p).is_file())
}

pub fn desktop_file_with(hearth: &Path, exists: impl Fn(&str) -> bool) -> String {
    let mut exec = String::new();
    for helper in ["/usr/local/bin/ck-launch-session", "/usr/local/bin/dbus-run-session"] {
        if exists(helper) {
            exec.push_str(helper);
            exec.push(' ');
        }
    }
    exec.push_str(&format!("{} session run", hearth.display()));
    format!("[Desktop Entry]\nName=Hearth (console)\nComment=Hearth's game console, full screen\nExec={exec}\nType=Application\nDesktopNames=Hearth\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_files_are_read_and_hearth_left_out() {
        let plasma = "[Desktop Entry]\nExec=/usr/local/bin/startplasma-wayland\nName=Plasma (Wayland)\nName[de]=Plasma\n";
        assert_eq!(parse_session("plasma", plasma, true), Some(Desktop { id: "plasma".into(), name: "Plasma (Wayland)".into(), exec: "/usr/local/bin/startplasma-wayland".into(), wayland: true }));
        assert_eq!(parse_session("hearth", &desktop_file(Path::new("/h/bin/hearth")), true), None);
        assert_eq!(parse_session("x", &desktop_file(Path::new("/h/bin/hearth")), true), None, "Hearth's own session by its command");
        assert_eq!(parse_session("x", "[Desktop Entry]\nName=X\nExec=x\nNoDisplay=true\n", false), None);
        assert_eq!(parse_session("x", "[Desktop Entry]\nName=X\n", false), None, "no Exec");
        assert_eq!(parse_session("x", "[Other]\nExec=evil\n[Desktop Entry]\nName=X\nExec=good\n", false).unwrap().exec, "good");
        let d = tempfile::tempdir().unwrap();
        let (w, x) = (d.path().join("w"), d.path().join("x"));
        std::fs::create_dir_all(&w).unwrap();
        std::fs::create_dir_all(&x).unwrap();
        std::fs::write(w.join("plasma.desktop"), plasma).unwrap();
        std::fs::write(w.join("hearth.desktop"), desktop_file(Path::new("/h"))).unwrap();
        std::fs::write(x.join("plasma.desktop"), "[Desktop Entry]\nName=Plasma X11\nExec=startplasma-x11\n").unwrap();
        std::fs::write(x.join("xinitrc.desktop"), "[Desktop Entry]\nName=xinitrc\nExec=xinitsession\n").unwrap();
        std::fs::write(x.join("notes.txt"), "x").unwrap();
        let all = desktops_in(&[(w, true), (x, false)]);
        assert_eq!(all.iter().map(|d| (d.id.as_str(), d.wayland)).collect::<Vec<_>>(), [("plasma", true), ("xinitrc", false)]);
    }

    #[test]
    fn wrappers_gamescope_then_cage_and_a_desktop_fallback() {
        let h = Path::new("/h/bin/hearth");
        assert_eq!(wrappers(h, |p| p == "gamescope" || p == "cage"), [vec!["gamescope", "-f", "--", "/h/bin/hearth", "--console"], vec!["cage", "--", "/h/bin/hearth", "--console"]]);
        assert_eq!(wrappers(h, |p| p == "cage"), [vec!["cage", "--", "/h/bin/hearth", "--console"]]);
        assert!(wrappers(h, |_| false).is_empty());
        let d = |id: &str| Desktop { id: id.into(), name: id.into(), exec: id.into(), wayland: true };
        let all = [d("hyprland"), d("plasma")];
        assert_eq!(fallback_desktop("plasma", &all).unwrap().id, "plasma");
        assert_eq!(fallback_desktop("", &all).unwrap().id, "hyprland");
        assert_eq!(fallback_desktop("gone", &[]), None);
    }

    #[test]
    fn session_file_starts_in_consolekit_and_dbus() {
        let f = desktop_file_with(Path::new("/h/bin/hearth"), |_| true);
        assert!(f.contains("Exec=/usr/local/bin/ck-launch-session /usr/local/bin/dbus-run-session /h/bin/hearth session run\n"), "{f}");
        let bare = desktop_file_with(Path::new("/h/bin/hearth"), |_| false);
        assert!(bare.contains("Exec=/h/bin/hearth session run\n"));
        assert_eq!(parse_session("x", &f, true), None, "never listed as a desktop to switch to");
    }

    #[test]
    fn power_goes_through_consolekit_or_logind() {
        let c = power_command(Power::Off, true);
        assert_eq!(c[c.len() - 2], "org.freedesktop.ConsoleKit.Manager.PowerOff");
        assert!(c.contains(&"--dest=org.freedesktop.ConsoleKit".to_owned()));
        let r = power_command(Power::Restart, false);
        assert_eq!(r[r.len() - 2], "org.freedesktop.login1.Manager.Reboot");
        assert_eq!(r.last().unwrap(), "boolean:true");
    }
}
