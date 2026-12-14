//! Hearth as a login-screen session (like Steam's Big Picture session on a
//! Steam Deck): the display manager (SDDM) starts `hearth session run`,
//! which runs Hearth's console mode inside a compositor Hearth configures
//! for the job: Hyprland (every screen, mirrored by default), else Cage,
//! else gamescope. No compositor of Hearth's own (yet).
//!
//! From the console the user can power off, restart, log out, or switch to
//! a desktop they have installed (Plasma, Hyprland, ...): Hearth writes
//! the choice to a hand-over file and exits; `run` then starts that
//! desktop's own session command in place of itself.
//!
//! Everything the session does is written to
//! `~/.local/state/hearth/logs/session.log` (the previous login's log is
//! kept as `session.prev.log`): SDDM's own log is overwritten at the next
//! login, so it cannot tell what went wrong.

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
    /// `DesktopNames=` as `XDG_CURRENT_DESKTOP` wants it ("KDE",
    /// "Hyprland"); empty when the file has none.
    pub names: String,
}

impl Desktop {
    /// Hearth's session has no X server, so only Wayland desktops can be
    /// started from it (an X11 one needs the login screen).
    pub fn switchable(&self) -> bool {
        self.wayland
    }
}

/// Where session files live on the BSDs and Linux (HyprBSD's own folder
/// first, as its SDDM config lists it).
pub const SESSION_DIRS: [(&str, bool); 5] =
    [("/usr/local/share/hyprbsd/sddm/sessions", true), ("/usr/local/share/wayland-sessions", true), ("/usr/local/share/xsessions", false), ("/usr/share/wayland-sessions", true), ("/usr/share/xsessions", false)];

/// Reads one session file: `Name=`, `Exec=` and `DesktopNames=` from
/// `[Desktop Entry]`; `Hidden=true`/`NoDisplay=true` and Hearth's own
/// session are left out.
pub fn parse_session(id: &str, text: &str, wayland: bool) -> Option<Desktop> {
    let mut in_entry = false;
    let (mut name, mut exec, mut names, mut hidden) = (None, None, String::new(), false);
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
        } else if let Some(v) = l.strip_prefix("DesktopNames=") {
            names = v.split(';').filter(|s| !s.is_empty()).collect::<Vec<_>>().join(":");
        } else if l == "Hidden=true" || l == "NoDisplay=true" {
            hidden = true;
        }
    }
    let exec = exec.filter(|e| !e.trim().is_empty())?;
    if hidden || id == "hearth" || exec.contains("hearth session") {
        return None;
    }
    Some(Desktop { id: id.to_owned(), name: name.unwrap_or_else(|| id.to_owned()), exec, wayland, names })
}

/// The desktops installed on this machine, Wayland first, each id once.
pub fn desktops() -> Vec<Desktop> {
    // Test hook: `HEARTH_SESSION_DIRS=<dir>:<dir>` lists Wayland session
    // files from those folders only (nested tests with fake desktops).
    if let Some(dirs) = std::env::var_os("HEARTH_SESSION_DIRS") {
        return desktops_in(&std::env::split_paths(&dirs).map(|d| (d, true)).collect::<Vec<_>>());
    }
    desktops_in(&SESSION_DIRS.iter().map(|(d, w)| (PathBuf::from(d), *w)).collect::<Vec<_>>())
}

/// Set by `run` for Hearth: "1" when the session runs nested in a desktop.
pub const NESTED_VAR: &str = "HEARTH_SESSION_NESTED";

/// Power requests go to the system from a real login session; from a
/// nested test only with the test's fake `dbus-send` (`HEARTH_FAKE_POWER`).
pub fn power_allowed(nested_var: Option<&std::ffi::OsStr>, fake: bool) -> bool {
    !nested_var.is_some_and(|v| v == "1") || fake
}

/// Whether `hearth session run` was started inside another desktop (a
/// test) rather than by the login screen: the login screen sets neither
/// variable. A desktop started from a nested run would take the real
/// screens from the desktop around it (seen 2026-12-13: the machine hung).
pub fn nested(wayland_display: Option<&std::ffi::OsStr>, display: Option<&std::ffi::OsStr>) -> bool {
    wayland_display.is_some_and(|v| !v.is_empty()) || display.is_some_and(|v| !v.is_empty())
}

/// Starting `d` from this run is allowed: always from the login screen;
/// from a nested run only for the test hook's own session files.
pub fn may_start_desktop(nested: bool, test_dirs: bool) -> bool {
    !nested || test_dirs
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
    if !desktop.switchable() {
        return Err(std::io::Error::other("X11 desktops can only be started from the login screen"));
    }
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

/// Asks the system to power off or restart. Blocks until it answers; the
/// error says why it refused (dbus-send's own message).
pub fn power(p: Power) -> std::io::Result<()> {
    if !power_allowed(std::env::var_os(NESTED_VAR).as_deref(), std::env::var_os("HEARTH_FAKE_POWER").is_some()) {
        return Err(std::io::Error::other("a test session inside another desktop does not power off or restart the machine"));
    }
    let ck = std::process::Command::new("dbus-send")
        .args(["--system", "--print-reply", "--dest=org.freedesktop.ConsoleKit", "/org/freedesktop/ConsoleKit/Manager", "org.freedesktop.ConsoleKit.Manager.CanPowerOff"])
        .output()
        .is_ok_and(|o| o.status.success());
    let cmd = power_command(p, ck);
    tracing::warn!("session: asking the system: {}", cmd.join(" "));
    let out = std::process::Command::new(&cmd[0]).args(&cmd[1..]).output()?;
    if out.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    Err(std::io::Error::other(if why.is_empty() { format!("{} said no ({})", cmd[0], out.status) } else { why }))
}

/// How the console uses more than one screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screens {
    /// The same picture on every screen (a console on a TV and a monitor).
    Mirror,
    /// The console on the main screen, the others beside it.
    Extend,
    /// The main screen only; the others are off.
    Single,
}

impl Screens {
    pub fn parse(s: &str) -> Self {
        match s {
            "extend" => Self::Extend,
            "single" => Self::Single,
            _ => Self::Mirror,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Mirror => "Same picture on every screen",
            Self::Extend => "Console on the main screen, others beside it",
            Self::Single => "Main screen only",
        }
    }
    pub fn config(self) -> &'static str {
        self.lua()
    }
    fn lua(self) -> &'static str {
        match self {
            Self::Mirror => "mirror",
            Self::Extend => "extend",
            Self::Single => "single",
        }
    }
}

/// What `run` needs to start the console: from the config and the machine.
#[derive(Debug, Clone)]
pub struct Setup {
    pub hearth: PathBuf,
    /// `auto`, `hyprland`, `cage` or `gamescope` (tried first, the others
    /// after it).
    pub compositor: String,
    pub screens: Screens,
    pub main_screen: String,
    /// GPU order for the compositor, `None` = let it choose.
    pub drm_devices: Option<String>,
    /// Folder for the generated files (Hyprland config, start script).
    pub dir: PathBuf,
}

/// One way to show Hearth's console: a compositor command and its
/// environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wrapper {
    pub name: &'static str,
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// The ways `run` can show Hearth's console, best first: Hyprland (every
/// screen, Hearth's own config), Cage (one app, screens side by side),
/// gamescope (one screen; crashes on FreeBSD for now). A chosen compositor
/// goes first. (Hearth alone cannot run at the login screen: it needs a
/// display server.)
pub fn wrappers(s: &Setup, have: impl Fn(&str) -> bool) -> Vec<Wrapper> {
    let h = s.hearth.to_string_lossy().into_owned();
    let drm = |var: &str| s.drm_devices.iter().map(|d| (var.to_owned(), d.clone())).collect::<Vec<_>>();
    let mut v = Vec::new();
    if have("Hyprland") {
        let config = s.dir.join("hyprland.lua").to_string_lossy().into_owned();
        // start-hyprland is Hyprland's watchdog (what its own session uses).
        let argv = if have("start-hyprland") { vec!["start-hyprland".into(), "--".into(), "--config".into(), config] } else { vec!["Hyprland".into(), "--config".into(), config] };
        v.push(Wrapper { name: "hyprland", argv, env: drm("AQ_DRM_DEVICES") });
    }
    if have("cage") {
        // -s: Ctrl+Alt+F<n> still reaches a text console (a way out).
        v.push(Wrapper { name: "cage", argv: vec!["cage".into(), "-s".into(), "--".into(), h.clone(), "--console".into()], env: drm("WLR_DRM_DEVICES") });
    }
    if have("gamescope") {
        v.push(Wrapper { name: "gamescope", argv: vec!["gamescope".into(), "-f".into(), "--".into(), h, "--console".into()], env: vec![] });
    }
    if let Some(i) = v.iter().position(|w| w.name == s.compositor) {
        let w = v.remove(i);
        v.insert(0, w);
    }
    v
}

/// GPU order for the compositor from `(card number, driver name)` pairs
/// (`hw.dri.<n>.name`): with several cards and one of them NVIDIA, NVIDIA
/// goes first. A compositor rendering on the Intel card has to copy every
/// frame into the NVIDIA card for the screens wired to it, and that copy
/// fails on FreeBSD (the screen stays black; owner's machine, see
/// ~/.config/hypr/custom.lua). `None` = one card, or no NVIDIA: let the
/// compositor choose.
pub fn drm_order(cards: &[(u32, String)]) -> Option<String> {
    if cards.len() < 2 {
        return None;
    }
    let nvidia = |n: &str| n.starts_with("nvidia");
    if !cards.iter().any(|(_, n)| nvidia(n)) {
        return None;
    }
    let mut c: Vec<&(u32, String)> = cards.iter().collect();
    c.sort_by_key(|(i, n)| (!nvidia(n), *i));
    Some(c.iter().map(|(i, _)| format!("/dev/dri/card{i}")).collect::<Vec<_>>().join(":"))
}

/// The DRM cards of this machine with their driver (FreeBSD sysctl).
fn drm_cards() -> Vec<(u32, String)> {
    (0..8)
        .filter_map(|i| {
            let o = std::process::Command::new("sysctl").args(["-n", &format!("hw.dri.{i}.name")]).output().ok()?;
            let name = String::from_utf8_lossy(&o.stdout).trim().to_owned();
            (o.status.success() && !name.is_empty() && Path::new(&format!("/dev/dri/card{i}")).exists()).then_some((i, name))
        })
        .collect()
}

/// Quotes `s` for a POSIX shell (single quotes).
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Quotes `s` as a Lua string.
fn lua_quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The script Hyprland starts: the session's environment for D-Bus
/// services, then Hearth's console (which starts the sound server:
/// PipeWire first, see `hearth_audio::server::ensure_running`). When Hearth ends (log out,
/// switch, or a crash) Hyprland is told to exit, so the session never
/// stays on a black screen.
pub fn start_script(hearth: &Path) -> String {
    format!(
        "#!/bin/sh\n\
         # Hearth's login session inside Hyprland. Written by `hearth session run` at\n\
         # every login; edits are lost.\n\
         command -v dbus-update-activation-environment >/dev/null && dbus-update-activation-environment WAYLAND_DISPLAY DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_TYPE\n\
         {} --console\n\
         status=$?\n\
         echo \"hearth session: Hearth ended ($status), closing Hyprland\" >&2\n\
         hyprctl eval 'hl.dispatch(hl.dsp.exit())' >/dev/null 2>&1 || hyprctl dispatch exit >/dev/null 2>&1\n\
         exit $status\n",
        sh_quote(&hearth.to_string_lossy())
    )
}

/// Hyprland's config for the session (Lua, Hyprland 0.57+): no gaps,
/// borders, animations or wallpaper; every screen on; the others mirror
/// the main screen (or sit beside it, or are off), also for a screen
/// plugged in later; Hearth full screen; the start script once Hyprland
/// is up.
pub fn hyprland_config(start_script: &Path, screens: Screens, main_screen: &str) -> String {
    format!(
        r#"-- Hearth's login session (written by `hearth session run` at every login;
-- edits are lost: change [console] in ~/.config/hearth/config.toml).
local screens = {screens}
local main_name = {main}

hl.config({{
    general = {{ gaps_in = 0, gaps_out = 0, border_size = 0 }},
    decoration = {{ rounding = 0 }},
    animations = {{ enabled = false }},
    misc = {{ disable_hyprland_logo = true, disable_splash_rendering = true, force_default_wallpaper = 0 }},
    cursor = {{ inactive_timeout = 3 }},
}})

-- A software cursor while NVIDIA's driver is loaded (as HyprBSD does).
local nvidia = io.open("/dev/nvidiactl", "r")
if nvidia then
    nvidia:close()
    hl.config({{ cursor = {{ no_hardware_cursors = 1 }} }})
    hl.env("__GLX_VENDOR_LIBRARY_NAME", "nvidia")
end

hl.monitor({{ output = "", mode = "preferred", position = "auto", scale = 1 }})

-- The main screen: the one named in the config, else an external screen
-- (a TV or monitor), else the built-in panel.
local function builtin(name)
    return name:match("^eDP") or name:match("^LVDS") or name:match("^DSI")
end
local function main_screen(mons)
    for _, m in ipairs(mons) do
        if m.name == main_name then return m end
    end
    for _, m in ipairs(mons) do
        if not builtin(m.name) then return m end
    end
    return mons[1]
end

-- What was last asked of each screen. A screen is changed only when what it
-- should be differs: changing a screen raises monitor.added again, which
-- must not loop. Kept across config reloads when Hyprland keeps Lua's state;
-- otherwise every screen is set once more, which is also right.
hearth_applied = hearth_applied or {{}}
local function want(name, key, spec)
    if hearth_applied[name] ~= key then
        hearth_applied[name] = key
        hl.monitor(spec)
    end
end

local function arrange()
    local ok, mons = pcall(hl.get_monitors, {{ all = true }})
    if not ok or not mons or #mons == 0 then return end
    local main = main_screen(mons)
    -- The main screen is always on and shows its own picture, also when it
    -- is the only screen left (one unplugged while the others were off).
    -- "highrr": its fastest refresh at its best size (a 200 Hz monitor's
    -- preferred mode is often 60 Hz).
    want(main.name, "main", {{ output = main.name, mode = "highrr", position = "auto", scale = 1 }})
    for _, m in ipairs(mons) do
        if m.name ~= main.name then
            if screens == "mirror" then
                want(m.name, "mirror:" .. main.name, {{ output = m.name, mode = "preferred", position = "auto", scale = 1, mirror = main.name }})
            elseif screens == "single" then
                want(m.name, "off", {{ output = m.name, disabled = true }})
            else
                want(m.name, "extend", {{ output = m.name, mode = "preferred", position = "auto", scale = 1 }})
            end
        end
    end
    -- Hearth full screen, on the main screen.
    if hearth_applied["__hearth_window"] ~= main.name then
        hearth_applied["__hearth_window"] = main.name
        hl.window_rule({{ name = "hearth-console", match = {{ class = "^(hearth|Hearth)$" }}, fullscreen = true, monitor = main.name }})
    end
end

hl.window_rule({{ name = "hearth-console", match = {{ class = "^(hearth|Hearth)$" }}, fullscreen = true }})

hl.on("hyprland.start", function()
    arrange()
    hl.exec_cmd({script})
end)
hl.on("monitor.added", function()
    arrange()
end)
hl.on("monitor.removed", function(m)
    if type(m) == "table" and m.name then hearth_applied[m.name] = nil end
    arrange()
end)

-- Also when the config is reloaded (Hearth's Screens setting).
arrange()
"#,
        screens = lua_quote(screens.lua()),
        main = lua_quote(main_screen),
        script = lua_quote(&start_script.to_string_lossy()),
    )
}

/// Writes the files the Hyprland way needs into `dir`.
pub fn write_session_files(s: &Setup) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(&s.dir)?;
    let script = s.dir.join("start.sh");
    std::fs::write(&script, start_script(&s.hearth))?;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))?;
    std::fs::write(s.dir.join("hyprland.lua"), hyprland_config(&script, s.screens, &s.main_screen))
}

/// Inside the login session: the folder with the session's files (the
/// hand-over file's folder).
pub fn session_dir() -> Option<PathBuf> {
    next_file().and_then(|f| f.parent().map(Path::to_path_buf))
}

/// Screen names from `hyprctl monitors all -j`.
pub fn parse_screen_names(json: &str) -> Vec<String> {
    serde_json::from_str::<Vec<serde_json::Value>>(json)
        .unwrap_or_default()
        .iter()
        .filter_map(|m| m.get("name").and_then(|n| n.as_str()).map(str::to_owned))
        .collect()
}

/// The screens connected now (Hyprland only; empty elsewhere).
pub fn screen_names() -> Vec<String> {
    std::process::Command::new("hyprctl")
        .args(["monitors", "all", "-j"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_screen_names(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default()
}

/// Applies a Screens choice to the running session: rewrites the session's
/// Hyprland config and reloads it. `Err` says why it waits for the next
/// login (another compositor, or Hyprland said no).
pub fn apply_screens(screens: Screens, main_screen: &str) -> Result<(), String> {
    let later = "saved; it takes effect at the next login";
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        return Err(format!("this compositor cannot change screens: {later}"));
    }
    let dir = session_dir().ok_or_else(|| format!("not in Hearth's login session: {later}"))?;
    std::fs::write(dir.join("hyprland.lua"), hyprland_config(&dir.join("start.sh"), screens, main_screen)).map_err(|e| format!("{e}: {later}"))?;
    let out = std::process::Command::new("hyprctl").arg("reload").output().map_err(|e| format!("hyprctl: {e}: {later}"))?;
    let said = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    tracing::warn!("session: screens {screens:?} main {main_screen:?}: hyprctl reload said {said:?}");
    if out.status.success() && (said.is_empty() || said == "ok") { Ok(()) } else { Err(format!("Hyprland said {said:?}: {later}")) }
}

/// A wrapper that ended this fast without success never showed Hearth.
pub const FAILED_START: std::time::Duration = std::time::Duration::from_secs(5);

/// The desktop to fall back to when no wrapper works: the remembered one,
/// else the first installed Wayland desktop.
pub fn fallback_desktop(remembered: &str, all: &[Desktop]) -> Option<Desktop> {
    all.iter().filter(|d| d.switchable()).find(|d| d.id == remembered).or_else(|| all.iter().find(|d| d.switchable())).cloned()
}

/// The environment changes to start `d` in place of Hearth's session, as
/// the display manager would have started it: its own desktop names, and
/// none of Hearth's session variables.
pub fn desktop_env(d: &Desktop) -> (Vec<(&'static str, String)>, [&'static str; 2]) {
    let mut set = vec![("XDG_SESSION_DESKTOP", d.id.clone()), ("XDG_SESSION_TYPE", if d.wayland { "wayland" } else { "x11" }.to_owned())];
    if !d.names.is_empty() {
        set.push(("XDG_CURRENT_DESKTOP", d.names.clone()));
    }
    (set, ["HEARTH_SESSION", "HEARTH_SESSION_NEXT"])
}

pub fn on_path(prog: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(prog).is_file()))
}

/// The session log: `<state>/hearth/logs/session.log`, the previous one
/// moved to `session.prev.log`.
pub fn open_log() -> Option<std::fs::File> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    let dir = base.join("hearth/logs");
    std::fs::create_dir_all(&dir).ok()?;
    let log = dir.join("session.log");
    let _ = std::fs::rename(&log, dir.join("session.prev.log"));
    std::fs::File::create(log).ok()
}

fn load_config() -> hearth_core::Config {
    hearth_core::Paths::for_user()
        .and_then(|p| hearth_core::Config::load(&p.config_file()).map_err(|e| tracing::warn!("session: reading the config: {e:#}")).ok())
        .unwrap_or_default()
}

/// The session's setup from the config and this machine; files go to `dir`.
pub fn setup(dir: PathBuf) -> anyhow::Result<Setup> {
    let config = load_config();
    Ok(Setup {
        hearth: std::env::current_exe()?,
        compositor: config.console.compositor.clone(),
        screens: Screens::parse(&config.console.screens),
        main_screen: config.console.main_screen.clone(),
        drm_devices: Some(config.console.drm_devices.clone()).filter(|d| !d.is_empty()).or_else(|| drm_order(&drm_cards())),
        dir,
    })
}

/// `hearth session run`: the login session. Returns only on failure (it
/// ends by exiting, or by becoming the chosen desktop).
pub fn run(log: Option<&std::fs::File>) -> anyhow::Result<()> {
    use std::os::unix::process::CommandExt;
    let stdio = || log.and_then(|f| f.try_clone().ok()).map(std::process::Stdio::from).unwrap_or_else(std::process::Stdio::inherit);
    let config = load_config();
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let setup = setup(runtime.join(format!("hearth-session-{}", std::process::id())))?;
    tracing::info!("session: {setup:?}");
    if let Err(e) = write_session_files(&setup) {
        tracing::warn!("session: writing {}: {e}", setup.dir.display());
    }
    let next = setup.dir.join("next");
    let is_nested = nested(std::env::var_os("WAYLAND_DISPLAY").as_deref(), std::env::var_os("DISPLAY").as_deref());
    let _ = std::fs::remove_file(&next);
    let mut shown = false;
    for w in wrappers(&setup, on_path) {
        let started = std::time::Instant::now();
        tracing::info!("session: starting {} ({})", w.name, w.argv.join(" "));
        let status = std::process::Command::new(&w.argv[0])
            .args(&w.argv[1..])
            .envs(w.env.iter().map(|(k, v)| (k, v)))
            .env("HEARTH_SESSION", "1")
            .env("HEARTH_SESSION_NEXT", &next)
            // The session's own compositor sets this; one inherited from a
            // desktop around a nested test would point at that desktop.
            .env_remove("HYPRLAND_INSTANCE_SIGNATURE")
            .env(NESTED_VAR, if is_nested { "1" } else { "" })
            .stdout(stdio())
            .stderr(stdio())
            .status();
        let took = started.elapsed();
        tracing::info!("session: {} ended after {:.1} s: {status:?}", w.name, took.as_secs_f32());
        let failed_fast = took < FAILED_START && !status.as_ref().is_ok_and(|s| s.success());
        if !failed_fast {
            shown = true;
            break;
        }
        tracing::warn!("session: {} could not show Hearth; trying the next way", w.name);
    }
    let mut chosen = std::fs::read_to_string(&next).ok().map(|s| s.trim().to_owned());
    if !shown {
        // Never leave the user at a black screen: start a desktop.
        chosen = fallback_desktop(&config.console.desktop_session, &desktops()).map(|d| d.id);
        tracing::warn!("session: no compositor showed Hearth; falling back to {chosen:?}");
    }
    let _ = std::fs::remove_dir_all(&setup.dir);
    if let Some(d) = chosen.and_then(|id| desktops().into_iter().find(|d| d.id == id)) {
        if !d.switchable() {
            anyhow::bail!("{} is an X11 desktop: start it from the login screen", d.name);
        }
        if !may_start_desktop(is_nested, std::env::var_os("HEARTH_SESSION_DIRS").is_some()) {
            tracing::warn!("session: nested inside another desktop; not starting {} ({})", d.name, d.exec);
            anyhow::bail!("not starting {} from inside another desktop (it would take the real screens)", d.name);
        }
        tracing::info!("session: starting {} ({})", d.name, d.exec);
        // Become the desktop session, as the display manager would start it.
        let (set, unset) = desktop_env(&d);
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", &format!("exec {}", d.exec)]).envs(set);
        for k in unset {
            cmd.env_remove(k);
        }
        let err = cmd.exec();
        anyhow::bail!("starting {}: {err}", d.name);
    }
    tracing::info!("session: logged out");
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

    fn setup(compositor: &str, drm: Option<&str>) -> Setup {
        Setup { hearth: "/h/bin/hearth".into(), compositor: compositor.into(), screens: Screens::Mirror, main_screen: String::new(), drm_devices: drm.map(str::to_owned), dir: "/run/hs".into() }
    }

    #[test]
    fn session_files_are_read_and_hearth_left_out() {
        let plasma = "[Desktop Entry]\nExec=/usr/local/bin/startplasma-wayland\nName=Plasma (Wayland)\nName[de]=Plasma\nDesktopNames=KDE\n";
        assert_eq!(parse_session("plasma", plasma, true), Some(Desktop { id: "plasma".into(), name: "Plasma (Wayland)".into(), exec: "/usr/local/bin/startplasma-wayland".into(), wayland: true, names: "KDE".into() }));
        assert_eq!(parse_session("x", "[Desktop Entry]\nName=X\nExec=x\nDesktopNames=GNOME;GNOME-Classic;\n", true).unwrap().names, "GNOME:GNOME-Classic");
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
    fn wrappers_hyprland_then_cage_then_gamescope() {
        let all = |p: &str| ["Hyprland", "start-hyprland", "gamescope", "cage"].contains(&p);
        let w = wrappers(&setup("auto", Some("/dev/dri/card1:/dev/dri/card0")), all);
        assert_eq!(w.iter().map(|w| w.name).collect::<Vec<_>>(), ["hyprland", "cage", "gamescope"]);
        assert_eq!(w[0].argv, ["start-hyprland", "--", "--config", "/run/hs/hyprland.lua"]);
        assert_eq!(w[0].env, [("AQ_DRM_DEVICES".to_owned(), "/dev/dri/card1:/dev/dri/card0".to_owned())]);
        assert_eq!(w[1].argv, ["cage", "-s", "--", "/h/bin/hearth", "--console"]);
        assert_eq!(w[1].env, [("WLR_DRM_DEVICES".to_owned(), "/dev/dri/card1:/dev/dri/card0".to_owned())]);
        assert_eq!(w[2].argv, ["gamescope", "-f", "--", "/h/bin/hearth", "--console"]);
        // Without the watchdog, Hyprland itself; no GPU order, no variable.
        let w = wrappers(&setup("auto", None), |p| p == "Hyprland");
        assert_eq!(w[0].argv, ["Hyprland", "--config", "/run/hs/hyprland.lua"]);
        assert!(w[0].env.is_empty());
        // A chosen compositor goes first; the others stay as fallbacks.
        assert_eq!(wrappers(&setup("cage", None), all).iter().map(|w| w.name).collect::<Vec<_>>(), ["cage", "hyprland", "gamescope"]);
        assert_eq!(wrappers(&setup("hyprland", None), |p| p == "cage").iter().map(|w| w.name).collect::<Vec<_>>(), ["cage"], "chosen but missing");
        assert!(wrappers(&setup("auto", None), |_| false).is_empty());
    }

    #[test]
    fn nvidia_card_renders_first() {
        let cards = |v: &[(u32, &str)]| v.iter().map(|(i, n)| (*i, (*n).to_owned())).collect::<Vec<_>>();
        assert_eq!(drm_order(&cards(&[(0, "i915 0x8e"), (1, "nvidia-drm 0x8f")])).as_deref(), Some("/dev/dri/card1:/dev/dri/card0"));
        assert_eq!(drm_order(&cards(&[(0, "nvidia-drm"), (1, "i915")])).as_deref(), Some("/dev/dri/card0:/dev/dri/card1"));
        assert_eq!(drm_order(&cards(&[(0, "i915"), (1, "amdgpu")])), None, "no NVIDIA: the compositor chooses");
        assert_eq!(drm_order(&cards(&[(0, "nvidia-drm")])), None, "one card");
        assert_eq!(drm_order(&[]), None);
    }

    #[test]
    fn hyprland_files_start_hearth_and_end_with_it() {
        let s = start_script(Path::new("/home/o'k/bin/hearth"));
        assert!(s.contains("'/home/o'\\''k/bin/hearth' --console\n"), "{s}");
        // Hyprland is told to exit after Hearth, whatever Hearth's status.
        let (run, exit) = (s.find("--console").unwrap(), s.find("hl.dsp.exit()").unwrap());
        assert!(run < exit);
        assert!(!s.contains("set -e"));
        assert!(!s.contains("pulseaudio"), "Hearth starts the sound server itself (PipeWire first)");
        let c = hyprland_config(Path::new("/run/hs/start.sh"), Screens::Mirror, "HDMI-A-1");
        assert!(c.contains("local screens = \"mirror\""));
        assert!(c.contains("local main_name = \"HDMI-A-1\""));
        assert!(c.contains("hl.exec_cmd(\"/run/hs/start.sh\")"));
        assert!(c.contains("mirror = main.name"));
        assert!(c.contains("hl.on(\"monitor.added\""), "screens plugged in later");
        assert!(hyprland_config(Path::new("/x"), Screens::Single, "").contains("local screens = \"single\""));
        assert!(hyprland_config(Path::new("/x"), Screens::Mirror, "a\"b").contains("local main_name = \"a\\\"b\""));
        assert_eq!([Screens::parse("extend"), Screens::parse("single"), Screens::parse(""), Screens::parse("x")], [Screens::Extend, Screens::Single, Screens::Mirror, Screens::Mirror]);
    }

    #[test]
    fn desktop_fallback_and_environment() {
        let d = |id: &str, wayland: bool| Desktop { id: id.into(), name: id.into(), exec: id.into(), wayland, names: String::new() };
        let all = [d("xfce", false), d("hyprland", true), d("plasma", true)];
        assert_eq!(fallback_desktop("plasma", &all).unwrap().id, "plasma");
        assert_eq!(fallback_desktop("", &all).unwrap().id, "hyprland", "the first Wayland one");
        assert_eq!(fallback_desktop("xfce", &all).unwrap().id, "hyprland", "X11 cannot start without an X server");
        assert_eq!(fallback_desktop("gone", &[]), None);
        let plasma = Desktop { names: "KDE".into(), ..d("plasma", true) };
        let (set, unset) = desktop_env(&plasma);
        assert!(set.contains(&("XDG_CURRENT_DESKTOP", "KDE".into())));
        assert!(set.contains(&("XDG_SESSION_DESKTOP", "plasma".into())));
        assert!(set.contains(&("XDG_SESSION_TYPE", "wayland".into())));
        assert_eq!(unset, ["HEARTH_SESSION", "HEARTH_SESSION_NEXT"]);
    }

    #[test]
    fn screens_choice_reads_and_round_trips() {
        let j = r#"[{"id":0,"name":"eDP-1","enabled":true},{"id":1,"name":"HDMI-A-1","enabled":false}]"#;
        assert_eq!(parse_screen_names(j), ["eDP-1", "HDMI-A-1"]);
        assert!(parse_screen_names("not json").is_empty());
        for s in [Screens::Mirror, Screens::Extend, Screens::Single] {
            assert_eq!(Screens::parse(s.config()), s);
        }
        let c = hyprland_config(Path::new("/x"), Screens::Extend, "");
        // Reload applies it too, and each mode undoes the others.
        assert!(c.trim_end().ends_with("arrange()"), "{c}");
        assert!(c.contains("if hearth_applied[name] ~= key then"), "changed only when different");
        assert!(c.contains("hl.on(\"monitor.removed\""), "a screen unplugged re-arranges the rest");
        assert!(c.contains("#mons == 0 then return end"), "one screen left is still switched on");
        assert!(c.contains("monitor = main.name"), "Hearth on the main screen");
        assert!(c.contains(r#"output = main.name, mode = "highrr""#), "the main screen at its fastest refresh");
        assert!(c.contains("\"mirror:\" .. main.name"), "a new main screen re-targets the mirrors");
    }

    #[test]
    fn a_nested_run_never_starts_a_real_desktop() {
        use std::ffi::OsStr;
        // From the login screen: no display variables.
        assert!(!nested(None, None));
        assert!(!nested(Some(OsStr::new("")), None), "empty counts as unset");
        assert!(nested(Some(OsStr::new("wayland-1")), None));
        assert!(nested(None, Some(OsStr::new(":0"))));
        assert!(may_start_desktop(false, false), "login screen: always");
        assert!(!may_start_desktop(true, false), "inside a desktop: never a real one");
        assert!(may_start_desktop(true, true), "inside a desktop: the test hook's fakes only");
        assert!(power_allowed(None, false), "outside the session (desktop Hearth)");
        assert!(power_allowed(Some(OsStr::new("")), false), "real login session");
        assert!(!power_allowed(Some(OsStr::new("1")), false), "nested test: never the real machine");
        assert!(power_allowed(Some(OsStr::new("1")), true), "nested test with the fake dbus-send");
    }

    #[test]
    fn x11_desktops_are_not_switched_to() {
        let x = Desktop { id: "xfce".into(), name: "Xfce".into(), exec: "startxfce4".into(), wayland: false, names: String::new() };
        assert!(!x.switchable());
        // Refused before the hand-over file is even looked at.
        assert!(request_desktop(&x).unwrap_err().to_string().contains("X11"));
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
