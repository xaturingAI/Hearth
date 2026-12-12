//! `hearth --doctor`: one readable report of everything Hearth depends on.
//! Read-only except for creating Hearth's own directories and database.

use hearth_core::{Config, Database, Paths};
use hearth_platform::{input, kernel, mounts, os, users, vulkan};
use hearth_steam::local as steam_local;
use hearth_runners::Support;
use hearth_core::models::PeArch;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Ok,
    Info,
    Warn,
    Missing,
}

impl Level {
    fn tag(self) -> &'static str {
        match self {
            Level::Ok => "ok",
            Level::Info => "..",
            Level::Warn => "WARN",
            Level::Missing => "MISS",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Line {
    pub level: Level,
    pub text: String,
    /// Commands or advice printed under the line.
    pub hints: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Section {
    pub title: &'static str,
    pub lines: Vec<Line>,
}

impl Section {
    fn new(title: &'static str) -> Self {
        Self { title, lines: Vec::new() }
    }
    fn add(&mut self, level: Level, text: impl Into<String>) -> &mut Line {
        self.lines.push(Line { level, text: text.into(), hints: Vec::new() });
        self.lines.last_mut().unwrap()
    }
}

impl Line {
    fn hint(&mut self, h: impl Into<String>) -> &mut Self {
        self.hints.push(h.into());
        self
    }
}

#[derive(Debug, Default)]
pub struct Report {
    pub sections: Vec<Section>,
}

impl Report {
    pub fn count(&self, level: Level) -> usize {
        self.sections.iter().flat_map(|s| &s.lines).filter(|l| l.level == level).count()
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        for s in &self.sections {
            let _ = writeln!(out, "{}:", s.title);
            for l in &s.lines {
                let _ = writeln!(out, "  {:<5} {}", l.level.tag(), l.text);
                for h in &l.hints {
                    let _ = writeln!(out, "        {h}");
                }
            }
        }
        let _ = writeln!(
            out,
            "\nsummary: {} ok, {} warnings, {} missing",
            self.count(Level::Ok),
            self.count(Level::Warn),
            self.count(Level::Missing)
        );
        out
    }
}

fn yes_no(level_if_yes: Level, level_if_no: Level, present: bool) -> Level {
    if present { level_if_yes } else { level_if_no }
}

pub fn run() -> anyhow::Result<Report> {
    let mut report = Report::default();
    let info = os::current();
    let uid = users::current_uid();
    let user = users::user_name(uid).unwrap_or_else(|| uid.to_string());
    let home = users::home_dir_of(uid).unwrap_or_else(|| PathBuf::from("/"));

    // ---- 1. OS
    let mut s = Section::new("system");
    s.add(Level::Info, format!("{} {} {}, user {user} (uid {uid})", info.name, info.release, info.machine));
    for sc in os::wine_sysctls(info.os) {
        let line = s.add(
            if sc.ok() { Level::Ok } else { Level::Warn },
            format!("{} = {:?} (Wine needs {})", sc.name, sc.value, sc.wanted),
        );
        if !sc.ok() {
            line.hint(format!("fix (as root): {}", sc.fix_command()));
        }
    }
    report.sections.push(s);

    // ---- 2. Hearth's own files
    let mut s = Section::new("hearth files");
    let paths = Paths::for_user().ok_or_else(|| anyhow::anyhow!("cannot find the home directory"))?;
    paths.create_all()?;
    s.add(Level::Info, format!("config {}", paths.config_dir.display()));
    s.add(Level::Info, format!("data   {}", paths.data_dir.display()));
    s.add(Level::Info, format!("cache  {}", paths.cache_dir.display()));
    let config = match Config::load(&paths.config_file()) {
        Ok(c) => {
            s.add(Level::Ok, format!("config file {}", if paths.config_file().exists() { "loaded" } else { "not created yet (defaults)" }));
            c
        }
        Err(e) => {
            s.add(Level::Warn, format!("config: {e} (using defaults)"));
            Config::default()
        }
    };
    let mut db = match Database::open(&paths.database_file()) {
        Ok(db) => {
            s.add(Level::Ok, format!("database schema v{} at {}", db.schema_version()?, paths.database_file().display()));
            Some(db)
        }
        Err(e) => {
            s.add(Level::Missing, format!("database: {e}"));
            None
        }
    };
    match hearth_secrets::open_default(&paths.data_dir.join("secrets")) {
        Ok((store, status)) => {
            let detail = match status {
                hearth_secrets::KeyringStatus::Used => "desktop keyring (Secret Service)".to_string(),
                hearth_secrets::KeyringStatus::Unavailable(why) => format!("encrypted file (keyring unavailable: {why})"),
                hearth_secrets::KeyringStatus::NotBuilt => "encrypted file (built without keyring)".to_string(),
            };
            s.add(Level::Ok, format!("secrets: {} -> {detail}", store.backend()));
        }
        Err(e) => {
            s.add(Level::Missing, format!("secrets: {e}"));
        }
    }
    report.sections.push(s);

    // ---- 3. Runners
    let mut s = Section::new("runners");
    let detection = hearth_runners::detect(info.os, &config.runners.custom);
    if detection.runners.is_empty() {
        s.add(Level::Missing, "no runner found for Windows games").hint("install: pkg install wine-proton (or our proton-cachyos package)");
    }
    for r in &detection.runners {
        let badge = match hearth_runners::supports(r.kind, info.os, PeArch::X86_64) {
            Support::Yes => "supported".to_string(),
            Support::Partial(why) => format!("partial: {why}"),
            Support::No(why) => format!("not here: {why}"),
        };
        s.add(
            Level::Ok,
            format!("{} {} [{}] at {} ({badge})", r.name, r.version.as_deref().unwrap_or("?"), r.kind, r.path.display()),
        );
    }
    for n in &detection.notes {
        s.add(Level::Warn, format!("{}: {}", n.path.display(), n.message));
    }
    if let Some(db) = db.as_mut()
        && let Err(e) = db.upsert_runners(&detection.runners)
    {
        s.add(Level::Warn, format!("could not record runners: {e}"));
    }
    report.sections.push(s);

    // ---- 4. Our FreeBSD gaming stack
    if info.os == os::Os::FreeBsd {
        report.sections.push(freebsd_stack());
    }

    // ---- 5. Steam (one account)
    report.sections.push(steam_section(&config, uid, &user, &home));

    // ---- 5b. Library (Phase 3)
    if let Some(db) = &db {
        report.sections.push(library_section(db, &paths));
    }

    // ---- 6. GPU
    let mut s = Section::new("gpu (vulkan)");
    match vulkan::devices() {
        Ok(devs) if devs.is_empty() => {
            s.add(Level::Missing, "Vulkan loader works but reports no devices");
        }
        Ok(devs) => {
            for d in devs {
                let level = if d.kind == "cpu (software)" { Level::Info } else { Level::Ok };
                s.add(level, format!("{} ({}, Vulkan {})", d.name, d.kind, d.api_version));
            }
        }
        Err(e) => {
            s.add(Level::Missing, e.to_string()).hint("install: pkg install vulkan-loader (and the GPU driver's Vulkan ICD)");
        }
    }
    report.sections.push(s);

    // ---- 7. Controllers
    let mut s = Section::new("controllers");
    let ev = input::evdev_nodes(Path::new("/dev/input"));
    let level = if ev.total == 0 { Level::Info } else if ev.readable == ev.total { Level::Ok } else { Level::Warn };
    let line = s.add(level, format!("evdev: {} /dev/input/event* nodes, {} readable by {user}", ev.total, ev.readable));
    if ev.readable < ev.total {
        line.hint("give your user read access with a devfs rule (see docs/controllers.md, Phase 5)");
    }
    match input::sdl3_library() {
        Some(p) => {
            s.add(Level::Ok, format!("SDL3 {}", p.display()));
        }
        None => {
            s.add(Level::Info, "SDL3 not installed (primary controller backend, Phase 5)").hint("install: pkg install sdl3");
        }
    }
    if info.os == os::Os::FreeBsd {
        let loaded: Vec<&str> =
            input::FREEBSD_PAD_DRIVERS.iter().copied().filter(|m| kernel::module_present(m) == Some(true)).collect();
        if loaded.is_empty() {
            s.add(Level::Info, "no gamepad driver loaded (usbhid/hgame/xb360gp/ps4dshock load when a pad is plugged in, via devd)");
        } else {
            s.add(Level::Ok, format!("gamepad drivers: {}", loaded.join(", ")));
        }
    }
    report.sections.push(s);

    Ok(report)
}

fn library_section(db: &Database, paths: &Paths) -> Section {
    use hearth_core::models::ProviderId;
    let mut s = Section::new("library");
    match db.games() {
        Ok(games) => {
            let owned = games.iter().filter(|g| g.owned && g.provider == ProviderId::Steam).count();
            let installed = games.iter().filter(|g| g.install.as_ref().is_some_and(|i| !i.offline)).count();
            let offline = games.iter().filter(|g| g.install.as_ref().is_some_and(|i| i.offline)).count();
            let local = games.iter().filter(|g| g.provider == ProviderId::Local).count();
            let no_art = games.iter().filter(|g| g.art.capsule.is_none()).count();
            let epic = games.iter().filter(|g| g.owned && g.provider == ProviderId::Epic).count();
            s.add(Level::Info, format!("{} entries: {owned} owned on Steam, {epic} on Epic, {installed} installed, {local} added by you", games.len()));
            match crate::epic::account(db) {
                Some(a) if a.state == hearth_core::models::AuthState::SignedIn => {
                    s.add(Level::Ok, format!("Epic Games: signed in as {}", a.display_name.unwrap_or_default()));
                }
                Some(a) if a.state == hearth_core::models::AuthState::Expired => {
                    s.add(Level::Warn, format!("Epic Games: the sign-in for {} has ended; run hearth epic login", a.display_name.unwrap_or_default()));
                }
                _ => {
                    s.add(Level::Info, "Epic Games: not signed in (Accounts page or hearth epic login)".to_owned());
                }
            }
            if offline > 0 {
                s.add(Level::Info, format!("{offline} installed on drives that are not mounted"));
            }
            s.add(Level::Info, format!("{no_art} without a cover (shown as a title card)"));
        }
        Err(e) => {
            s.add(Level::Warn, format!("reading the library: {e}"));
        }
    }
    match db.last_sync(hearth_core::models::ProviderId::Steam) {
        Ok(Some(t)) => {
            let hours = (hearth_core::db::unix_now() - t) / 3600;
            s.add(Level::Ok, format!("Steam library synced {hours} h ago"));
        }
        _ => {
            s.add(Level::Info, "Steam library never synced").hint("run `hearth library sync` or open Hearth");
        }
    }
    let cache = paths.cache_dir.join("art");
    if let Ok(c) = hearth_art::ArtCache::new(&cache) {
        s.add(Level::Info, format!("art cache {:.1} MB at {}", c.size_on_disk() as f64 / 1e6, cache.display()));
    }
    s
}

fn freebsd_stack() -> Section {
    let mut s = Section::new("freebsd gaming stack");
    for (module, dev, why) in [
        ("ntsync", Some("/dev/ntsync"), "fast Windows sync objects for Wine"),
        ("winesud", Some("/dev/winesud"), "syscall user dispatch (anti-cheat games)"),
        ("mac_priority", None, "lets the realtime group raise thread priority"),
    ] {
        let present = kernel::module_present(module) == Some(true);
        let dev_ok = dev.is_none_or(|d| Path::new(d).exists());
        let line = s.add(
            yes_no(Level::Ok, Level::Missing, present && dev_ok),
            format!("{module}: {} ({why})", if present { "loaded" } else { "not loaded" }),
        );
        if !present {
            line.hint(format!("load (as root): kldload {module}; at boot: sysrc kld_list+=\" {module}\""));
        }
    }
    let all = mounts::list();
    let lp = mounts::find(&all, Path::new("/compat/linux/proc"));
    let line = s.add(
        yes_no(Level::Ok, Level::Missing, lp.as_ref().is_some_and(|m| m.fstype == "linprocfs")),
        "linprocfs at /compat/linux/proc (wineserver's fast memory path; Steam needs it too)",
    );
    if lp.is_none() {
        line.hint("as root: sysrc linux_enable=YES && service linux start");
    }
    match users::in_group("realtime") {
        Some(true) => {
            s.add(Level::Ok, "this user is in group realtime");
        }
        Some(false) => {
            s.add(Level::Warn, "this user is not in group realtime (needed for audio-thread priority later)")
                .hint("as root: pw groupmod realtime -m $USER, then log in again");
        }
        None => {
            s.add(Level::Info, "no realtime group on this system");
        }
    }
    let gm = Path::new("/var/run/bsd-gamemode.state").exists();
    let epp = os::sysctl_int("dev.hwpstate_intel.0.epp");
    s.add(
        Level::Info,
        format!(
            "bsd-gamemode {} (cpu0 epp {}, timer deviation {})",
            if gm { "on" } else { "off" },
            epp.map_or("n/a".into(), |v| v.to_string()),
            os::sysctl_int("kern.timecounter.alloweddeviation").map_or("n/a".into(), |v| v.to_string())
        ),
    );
    s
}

/// Steam data that belongs to another uid: the old two-account setup.
fn other_steam_homes(uid: u32) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir("/home") else { return Vec::new() };
    entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter_map(|h| {
            let steam = steam_local::find_steam_home(&h, None)?;
            let owner = users::owner(&steam)?;
            (owner != uid).then(|| (users::user_name(owner).unwrap_or_else(|| owner.to_string()), steam))
        })
        .collect()
}

fn steam_section(config: &Config, uid: u32, user: &str, home: &Path) -> Section {
    let mut s = Section::new("steam (one account)");
    let lsu = Path::new("/usr/local/steam-utils/bin/steam").is_file();
    s.add(yes_no(Level::Ok, Level::Missing, lsu), "linux-steam-utils (Steam client for FreeBSD)")
        .hints
        .extend((!lsu).then(|| "install: pkg install linux-steam-utils".to_string()));

    let mine = steam_local::find_steam_home(home, config.steam.home.as_deref());
    let others = other_steam_homes(uid);

    let steam_home = match (&mine, others.first()) {
        (Some(h), _) => {
            s.add(Level::Ok, format!("Steam home of {user}: {}", h.display()));
            Some(h.clone())
        }
        (None, Some((owner, h))) => {
            let line = s.add(
                Level::Warn,
                format!("{user} has no Steam home; Steam data found at {} (owned by {owner})", h.display()),
            );
            line.hint("Hearth runs Steam as you (one account). Migration, as root, after quitting Steam:");
            let old_home = h.ancestors().find(|a| a.join(".steam").is_dir()).unwrap_or(h);
            line.hint(format!("  pkill -U {owner}"));
            line.hint(format!("  cp -a {}/.steam {}/", old_home.display(), home.display()));
            line.hint(format!("  chown -R {user}:{user} {}/.steam", home.display()));
            line.hint("then chown the library folders listed below, start `steam` as yourself and sign in once.");
            line.hint("Keep the old copy until Steam > Settings > Storage shows every library as yours.");
            Some(h.clone())
        }
        (None, None) => {
            s.add(Level::Info, format!("no Steam data yet; run `steam` once as {user} (after lsu-bootstrap)"));
            None
        }
    };
    for (owner, h) in others.iter().skip(usize::from(mine.is_none())) {
        s.add(Level::Info, format!("other Steam data: {} (owned by {owner})", h.display()));
    }

    let Some(steam_home) = steam_home else { return s };
    match steam_local::library_folders(&steam_home) {
        Ok(folders) => {
            for f in folders {
                let installed = steam_local::app_manifests(&f.path).iter().filter(|r| r.as_ref().is_ok_and(|m| m.fully_installed())).count();
                let owner = users::owner(&f.path);
                let exists = owner.is_some();
                let level = match (exists, owner == Some(uid)) {
                    (false, _) => Level::Warn,
                    (true, true) => Level::Ok,
                    (true, false) => Level::Warn,
                };
                let owner_name = owner.and_then(users::user_name).unwrap_or_else(|| "?".into());
                let line = s.add(
                    level,
                    format!(
                        "library {}: {} apps listed, {installed} installed, owner {owner_name}",
                        f.path.display(),
                        f.apps.len()
                    ),
                );
                if !exists {
                    line.hint("folder not reachable (drive not mounted?)");
                } else if f.path != steam_home && others.iter().any(|(_, h)| *h == f.path) {
                    // The copied config still names the old account's Steam home.
                    line.level = Level::Info;
                    line.text = format!("library {}: old account's Steam home, stale entry", f.path.display());
                    line.hint(format!(
                        "its games were copied with ~/.steam; once Steam runs as {user}, Settings > Storage should list {} instead",
                        steam_home.display()
                    ));
                } else if f.path == steam_home {
                    // Library 0 is the Steam home itself: the migration copy above covers it.
                    if owner != Some(uid) {
                        line.hint("moves with the Steam home (migration above)");
                    }
                } else if owner != Some(uid) {
                    line.hint(format!("as root: chown -R {user}:{user} {}  (Wine refuses prefixes owned by another user)", f.path.display()));
                }
            }
        }
        Err(e) => {
            s.add(Level::Warn, format!("cannot read library list: {e}"));
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_counts_levels() {
        let mut r = Report::default();
        let mut s = Section::new("t");
        s.add(Level::Ok, "a");
        s.add(Level::Warn, "b").hint("do x");
        s.add(Level::Missing, "c");
        r.sections.push(s);
        let text = r.render();
        assert!(text.contains("  WARN  b\n        do x\n"));
        assert!(text.ends_with("summary: 1 ok, 1 warnings, 1 missing\n"));
    }
}
