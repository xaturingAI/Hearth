//! Starting entries and following them until they exit (playtime).
//!
//! - Steam games go through the running Steam client
//!   (`steam://rungameid/<appid>` written to `~/.steam/steam.pipe`), or
//!   Steam is started with that URL. Hearth sees the game by Steam's
//!   "Game process added/removed: AppID <appid>" lines in Steam's own
//!   console log.
//! - Local entries are spawned by Hearth in their own process group.
//!
//! Each run is a `play_sessions` row. The future opens its own database
//! connection so it can run on Hearth's async runtime.

use hearth_core::library::{GameRow, LaunchConfig};
use hearth_core::models::{AuthState, ProviderId, RunnerRecord};
use hearth_core::{Config, Database, Paths};
use hearth_runners::launch::{self as build, LaunchSpec, Target};
use hearth_secrets::SecretStore;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;

/// How long a Steam game may take to appear after the URL is sent
/// (Steam may need to start, update, or run install scripts first).
const STEAM_START_WAIT: Duration = Duration::from_secs(180);
const POLL: Duration = Duration::from_secs(1);

#[derive(Debug, Clone)]
pub enum Plan {
    /// `steam://` URL; `appid` is watched unless `install` is set.
    Steam { appid: u32, url: String, install: bool },
    /// Hearth starts the game itself. `steam_appid` is set for a Steam game
    /// started without the client (so ownership can be checked first).
    Process { spec: LaunchSpec, runner_id: Option<i64>, steam_appid: Option<u32> },
}

#[derive(Debug, Clone)]
pub enum Event {
    /// Waiting for something (Steam to start the game).
    Waiting(String),
    /// The game runs. `pgid` is set for games Hearth started itself.
    Started { pgid: Option<i32> },
    /// Ended; exit code for processes Hearth started.
    Exited { code: Option<i32>, minutes: u32 },
    Failed(String),
}

/// Runners from the database, detecting them first if none are recorded.
pub fn runners(db: &mut Database, config: &Config) -> anyhow::Result<Vec<(i64, RunnerRecord)>> {
    let mut rs = db.runners()?;
    if rs.is_empty() {
        let d = hearth_runners::detect(hearth_platform::os::current().os, &config.runners.custom);
        db.upsert_runners(&d.runners)?;
        // Builds Hearth installed itself (`hearth runners install`).
        let own = Paths::for_user().map(|p| hearth_runners::catalog::installed(&p.data_dir.join("runners"))).unwrap_or_default();
        if !own.is_empty() {
            db.upsert_runners(&own)?;
        }
        rs = db.runners()?;
    }
    Ok(rs)
}

pub fn prefix_dir(paths: &Paths, game_id: i64) -> PathBuf {
    paths.data_dir.join("prefixes").join(game_id.to_string())
}

pub fn log_file(game_id: i64) -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("hearth/logs").join(format!("{game_id}.log"))
}

/// The compat dir of a local entry. Prefix: the one set for this game,
/// else the prefix the program is installed in (Lutris, Bottles, a Steam
/// compatdata), else Hearth's own. Existing prefixes are used where they are.
pub fn local_compat(db: &Database, paths: &Paths, game_id: i64, cfg: &LaunchConfig, target: &str) -> build::CompatDir {
    let hearth_dir = prefix_dir(paths, game_id);
    let chosen_prefix = cfg
        .prefix_id
        .and_then(|id| db.prefix_path(id).ok().flatten())
        // Hearth's own default is not a choice; it must not hide a
        // prefix the program is installed in.
        .filter(|p| *p != hearth_dir)
        .or_else(|| hearth_runners::launch::prefix_of(Path::new(target)))
        .unwrap_or_else(|| hearth_dir.clone());
    hearth_runners::launch::compat_dir(&chosen_prefix, &hearth_dir)
}

/// Decides how to start `game`.
pub fn plan(db: &mut Database, paths: &Paths, config: &Config, game: &GameRow) -> anyhow::Result<Plan> {
    match game.provider {
        ProviderId::Steam => {
            let appid: u32 = game.provider_game_id.parse()?;
            match &game.install {
                Some(i) if i.offline => anyhow::bail!(
                    "{} is installed on a drive that is not mounted ({})",
                    game.title,
                    i.path.display()
                ),
                Some(i) => {
                    // A script extender turned on: Steam must start its
                    // loader (hook in the launch options, version check).
                    if hearth_mods::loaders::for_appid(appid).is_some() && crate::loaders::is_on(&paths.data_dir, appid) {
                        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
                        let steam_home = hearth_steam::local::find_steam_home(&home, config.steam.home.as_deref()).ok_or_else(|| anyhow::anyhow!("no Steam install found"))?;
                        if let Some(note) = crate::loaders::before_play(&steam_home, &paths.data_dir, appid, &i.path)? {
                            tracing::info!(appid, "{note}");
                        }
                        return Ok(Plan::Steam { appid, url: format!("steam://rungameid/{appid}"), install: false });
                    }
                    // me3 on (FromSoftware games): Steam starts me3, which
                    // starts the game with the mods in Hearth's profile.
                    if crate::me3::is_on(&paths.data_dir, appid) {
                        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
                        let steam_home = hearth_steam::local::find_steam_home(&home, config.steam.home.as_deref()).ok_or_else(|| anyhow::anyhow!("no Steam install found"))?;
                        let store_dir = paths.data_dir.join("mods").join(game.id.to_string());
                        // Mods are read by me3: take Hearth's links out of the game first.
                        if let Ok(store) = hearth_mods::ModStore::open(store_dir.clone()) {
                            let mut l = hearth_mods::GameLayout::for_game(&i.path, Some(appid), None);
                            l.loader_reads_mods = true;
                            store.deploy(&l)?;
                        }
                        let note = crate::me3::before_play(&steam_home, &paths.data_dir, appid, &i.path, &store_dir)?;
                        tracing::info!(appid, "{note}");
                        return Ok(Plan::Steam { appid, url: format!("steam://rungameid/{appid}"), install: false });
                    }
                    let cfg = db.launch_config(game.id)?;
                    let mode = cfg.steam_mode.as_deref().unwrap_or("auto");
                    if mode == "steam" {
                        return Ok(Plan::Steam { appid, url: format!("steam://rungameid/{appid}"), install: false });
                    }
                    // Without the Steam client: on Hearth's own Steam client,
                    // as Steam gives every game its client (games without
                    // steam_api.dll may still carry Steam's DRM wrapper, which
                    // asks it for the ownership ticket: Morrowind). Plainly
                    // only when Hearth's client cannot run and the game does
                    // not use Steam's API.
                    let direct = hearth_client_status(db, appid, &i.path, mode == "direct")
                        .and_then(|()| hearth_client_plan(db, paths, config, game).map_err(|e| format!("{e:#}")))
                        .or_else(|hearth_why| {
                            steam_direct_plan(db, config, game.id, appid, &i.path, &cfg).map_err(|why| {
                                if db.uses_steam_api(game.id).ok().flatten() == Some(true) { hearth_why } else { why }
                            })
                        });
                    match direct {
                        Ok(plan) => Ok(plan),
                        Err(why) if mode == "direct" => Err(anyhow::anyhow!("cannot start {} without Steam: {why}", game.title)),
                        Err(why) => {
                            tracing::info!(appid, "through Steam: {why}");
                            Ok(Plan::Steam { appid, url: format!("steam://rungameid/{appid}"), install: false })
                        }
                    }
                }
                None => Ok(Plan::Steam { appid, url: format!("steam://install/{appid}"), install: true }),
            }
        }
        ProviderId::Local => {
            let mut target = game.target.clone().ok_or_else(|| anyhow::anyhow!("this entry has nothing to start"))?;
            // A Bethesda game outside Steam with its script extender on:
            // Proton starts the loader (next to the game's exe) instead.
            let exe = PathBuf::from(&target);
            let program = exe.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            if let Some(appid) = hearth_mods::loadorder::appid_for_exe(&program)
                && let Some(loader) = hearth_mods::loaders::for_appid(appid)
                && crate::loaders::is_on(&paths.data_dir, appid)
                && let Some(dir) = exe.parent()
            {
                let st = hearth_mods::loaders::status(loader, dir);
                if st.matches_game() == Some(false) {
                    anyhow::bail!("{} Turn it off on the Mods page to play without it.", st.summary());
                }
                let path = st.loader_path.ok_or_else(|| anyhow::anyhow!("{} is on for this game but {} is not in {}", loader.name, loader.loader_exe, dir.display()))?;
                tracing::info!("starting through {}", loader.loader_exe);
                target = path.to_string_lossy().into_owned();
            }
            let cfg: LaunchConfig = db.launch_config(game.id)?;
            let rs = runners(db, config)?;
            let chosen = build::pick_runner(&rs, cfg.runner_id, config.runners.default.as_deref());
            let compat = local_compat(db, paths, game.id, &cfg, &target);
            let prefix = compat.path().to_path_buf();
            let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
            let steam_home = hearth_steam::local::find_steam_home(&home, config.steam.home.as_deref());
            let t = Target {
                target: &target,
                args: &cfg.args,
                env: &cfg.env,
                working_dir: cfg.working_dir.as_deref(),
                game_id: game.id,
            };
            let spec = build::build(&t, chosen.map(|(_, r)| r), &prefix, steam_home.as_deref(), hearth_platform::os::current().os)?;
            let runner_id = spec.prefix.as_ref().and(chosen.map(|(id, _)| *id));
            if let Some(p) = &spec.prefix {
                compat.prepare()?;
                std::fs::create_dir_all(p)?;
                if let Some((_, r)) = chosen.filter(|(_, r)| r.path.join("proton").is_file()) {
                    repair_prefix(&r.path, &p.join("pfx"));
                }
                db.ensure_prefix(game.id, p, runner_id)?;
            }
            Ok(Plan::Process { spec, runner_id, steam_appid: None })
        }
        ProviderId::Epic => {
            let inst = db
                .epic_install(&game.provider_game_id)?
                .ok_or_else(|| anyhow::anyhow!("{} is not installed; press Install (or link the folder it is in)", game.title))?;
            if !inst.path.is_dir() {
                anyhow::bail!("{} is installed on a drive that is not mounted ({})", game.title, inst.path.display());
            }
            let exe = hearth_epic::install::file_path(&inst.path, &inst.launch_exe)?;
            if !exe.is_file() {
                anyhow::bail!("{} is missing from the install; press Verify on the game page", inst.launch_exe);
            }
            let row = db
                .epic_rows()?
                .into_iter()
                .find(|r| r.app_name == game.provider_game_id)
                .ok_or_else(|| anyhow::anyhow!("{} is not in the Epic cache; sync the library", game.title))?;
            let secrets = crate::context::Context::secrets_for(paths)?;
            let target = exe.to_string_lossy().into_owned();
            let cfg: LaunchConfig = db.launch_config(game.id)?;
            // The game's own arguments, Epic's, then the player's.
            let mut args = crate::epic_install::split_command(&inst.launch_args);
            args.extend(crate::epic_install::launch_args(paths, &secrets, &row)?);
            args.extend(cfg.args.iter().cloned());
            let rs = runners(db, config)?;
            let chosen = build::pick_runner(&rs, cfg.runner_id, config.runners.default.as_deref());
            let compat = local_compat(db, paths, game.id, &cfg, &target);
            let prefix = compat.path().to_path_buf();
            let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
            let steam_home = hearth_steam::local::find_steam_home(&home, config.steam.home.as_deref());
            // Epic starts games in the executable's folder (Legendary).
            let workdir = cfg.working_dir.clone().or_else(|| exe.parent().map(Path::to_path_buf));
            let t = Target { target: &target, args: &args, env: &cfg.env, working_dir: workdir.as_deref(), game_id: game.id };
            let spec = build::build(&t, chosen.map(|(_, r)| r), &prefix, steam_home.as_deref(), hearth_platform::os::current().os)?;
            let runner_id = spec.prefix.as_ref().and(chosen.map(|(id, _)| *id));
            if let Some(p) = &spec.prefix {
                compat.prepare()?;
                std::fs::create_dir_all(p)?;
                if let Some((_, r)) = chosen.filter(|(_, r)| r.path.join("proton").is_file()) {
                    repair_prefix(&r.path, &p.join("pfx"));
                }
                db.ensure_prefix(game.id, p, runner_id)?;
            }
            Ok(Plan::Process { spec, runner_id, steam_appid: None })
        }
        other => anyhow::bail!("launching {other} games comes in a later phase"),
    }
}

/// Adds the folders a Proton prefix is missing (PLAN.md 34). Never fails
/// the launch: a problem here is logged and the game starts anyway.
pub fn repair_prefix(runner_dir: &Path, pfx: &Path) {
    match hearth_runners::launch::repair_proton_prefix(runner_dir, pfx) {
        Ok(0) => {}
        Ok(n) => tracing::info!("added {n} missing folders to {}", pfx.display()),
        Err(e) => tracing::warn!("could not repair {}: {e}", pfx.display()),
    }
}

/// Why a Steam game can or cannot start without the Steam client.
pub fn direct_status(db: &Database, game_id: i64, appid: u32) -> Result<(), String> {
    match db.uses_steam_api(game_id).ok().flatten() {
        Some(true) => return Err("it uses Steam's API (steam_api.dll), so Steam must be running".into()),
        None => return Err("not checked yet (refresh the library)".into()),
        Some(false) => {}
    }
    direct_basics(db, appid)
}

/// How a Steam game starts without the Steam client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoSteam {
    /// It does not use Steam's API: Proton alone.
    Plain,
    /// It uses Steam's API: Hearth's own Steam client answers it.
    HearthClient,
}

/// Whether (and how) a Steam game can start without the Steam client.
pub fn no_steam_status(db: &Database, game_id: i64, appid: u32, install_dir: &Path) -> Result<NoSteam, String> {
    let chosen = db.launch_config(game_id).ok().and_then(|c| c.steam_mode).as_deref() == Some("direct");
    match hearth_client_status(db, appid, install_dir, chosen) {
        Ok(()) => Ok(NoSteam::HearthClient),
        Err(hearth_why) => match direct_status(db, game_id, appid) {
            Ok(()) => Ok(NoSteam::Plain),
            Err(_) if db.uses_steam_api(game_id).ok().flatten() == Some(true) => Err(hearth_why),
            Err(why) => Err(why),
        },
    }
}

/// Anti-cheat shipped with the game (Easy Anti-Cheat, BattlEye): such games
/// stay on Valve's Steam client (their servers check the real client, and
/// a mismatch can cost the account).
pub fn has_anti_cheat(install_dir: &Path) -> bool {
    let hit = |p: &Path| {
        let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        n.contains("easyanticheat") || n.contains("battleye") || n == "start_protected_game.exe"
    };
    let Ok(top) = std::fs::read_dir(install_dir) else { return false };
    for e in top.flatten() {
        let p = e.path();
        if hit(&p) {
            return true;
        }
        if p.is_dir()
            && let Ok(sub) = std::fs::read_dir(&p)
            && sub.flatten().any(|e| hit(&e.path()))
        {
            return true;
        }
    }
    false
}

/// What a launch on Hearth's own Steam client needs. A game with
/// anti-cheat runs on it only when the user chose "Through Hearth" for that
/// game (`chosen`): the account risk is the user's decision, never
/// automatic.
pub fn hearth_client_status(db: &Database, appid: u32, install_dir: &Path, chosen: bool) -> Result<(), String> {
    if !chosen && has_anti_cheat(install_dir) {
        return Err("it ships anti-cheat: it starts through Steam unless you choose \"Through Hearth\" for this game".into());
    }
    direct_basics(db, appid)?;
    if !steamclient_library().is_file() {
        return Err(format!("Hearth's Steam client library is missing ({})", steamclient_library().display()));
    }
    if std::env::var_os("XDG_RUNTIME_DIR").is_none() {
        return Err("XDG_RUNTIME_DIR is not set".into());
    }
    Ok(())
}

/// The language set in the user's Steam client (`registry.vdf`), else
/// english. Games get it as their language, as Steam gives it.
pub fn steam_language() -> String {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    std::fs::read_to_string(home.join(".steam/registry.vdf")).ok().and_then(|t| language_in_registry(&t)).unwrap_or_else(|| "english".into())
}

/// The `language` value under HKCU/Software/Valve/Steam.
pub fn language_in_registry(text: &str) -> Option<String> {
    let start = text.find("\"Steam\"\n")?;
    let block = &text[start..];
    let block = &block[..block.find('}').unwrap_or(block.len())];
    let line = block.lines().find(|l| l.trim_start().starts_with("\"language\""))?;
    let v = line.trim_start().trim_start_matches("\"language\"").trim().trim_matches('"');
    (!v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).then(|| v.to_owned())
}

/// What every launch without the Steam client needs (launch info, Proton,
/// libc6-shim), whether or not the game uses Steam's API.
fn direct_basics(db: &Database, appid: u32) -> Result<(), String> {
    let info = steam_app_info(db, appid).ok_or("no launch info from Steam yet (refresh the library)")?;
    if info.windows_launches().is_empty() && info.store_handoff().is_none() {
        return Err("Steam lists no Windows launch entry".into());
    }
    if !Path::new(hearth_runners::PROTON_CACHYOS_DIR).join("proton").is_file() {
        return Err("proton-cachyos is not installed".into());
    }
    if !Path::new(SHIM).is_file() {
        return Err(format!("{SHIM} is missing (pkg install libc6-shim)"));
    }
    Ok(())
}

/// libc6-shim's wrapper, as our Steam compat tool uses it.
const SHIM: &str = "/usr/local/bin/c6-shim-env";

fn steam_app_info(db: &Database, appid: u32) -> Option<hearth_steam::appinfo::AppInfo> {
    serde_json::from_str(&db.steam_app(appid).ok()??).ok()
}

/// Builds the direct (no Steam client) command for an installed Steam game.
/// The Proton a Steam game runs with when Hearth starts it: the game's own
/// runner choice if it is a Proton build (e.g. one from `hearth runners
/// install`), else the system proton-cachyos.
pub fn steam_proton(db: &Database, cfg: &LaunchConfig) -> PathBuf {
    cfg.runner_id
        .and_then(|id| db.runners().ok()?.into_iter().find(|(rid, _)| *rid == id))
        .map(|(_, r)| r.path)
        .filter(|p| p.join("proton").is_file())
        .unwrap_or_else(|| PathBuf::from(hearth_runners::PROTON_CACHYOS_DIR))
}

fn steam_direct_plan(
    db: &Database,
    config: &Config,
    game_id: i64,
    appid: u32,
    install_dir: &Path,
    cfg: &LaunchConfig,
) -> Result<Plan, String> {
    direct_status(db, game_id, appid)?;
    direct_spec(db, config, appid, install_dir, cfg)
}

fn direct_spec(db: &Database, config: &Config, appid: u32, install_dir: &Path, cfg: &LaunchConfig) -> Result<Plan, String> {
    let info = steam_app_info(db, appid).ok_or("no launch info")?;
    let steamapps = install_dir.parent().and_then(Path::parent).ok_or("unexpected install path")?.to_path_buf();
    let entry = match info.windows_launches().first() {
        Some(e) => (*e).clone(),
        // Steam hands the game to another store's app (EA: `steam2ea:`):
        // open the link the way Windows does in the game's own prefix, with
        // the program that store registered for it there.
        None => {
            let url = full_link(info.store_handoff().ok_or("Steam lists no Windows launch entry")?);
            let pfx = steamapps.join("compatdata").join(appid.to_string()).join("pfx");
            let handler = link_handler(&pfx, &url)?;
            hearth_steam::appinfo::LaunchEntry {
                executable: handler.to_string_lossy().into_owned(),
                arguments: url,
                working_dir: handler.parent().map(|d| d.to_string_lossy().into_owned()),
                oslist: "windows".into(),
                osarch: String::new(),
                kind: String::new(),
                betakey: None,
                description: None,
            }
        }
    };
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let steam_home = hearth_steam::local::find_steam_home(&home, config.steam.home.as_deref()).ok_or("no Steam home")?;
    let libraries: Vec<PathBuf> = hearth_steam::local::library_folders(&steam_home)
        .map(|f| f.into_iter().map(|l| l.path.join("steamapps")).collect())
        .unwrap_or_default();
    let mut args: Vec<String> = if entry.arguments.contains(":/") { vec![entry.arguments.clone()] } else { entry.arguments.split_whitespace().map(str::to_owned).collect() };
    args.extend(cfg.args.iter().cloned());
    let wd = entry.working_dir.as_deref().map(Path::new);
    let d = hearth_runners::launch::SteamDirect {
        appid,
        install_dir,
        executable: &entry.executable,
        args,
        working_dir: wd,
        steamapps: &steamapps,
        steam_home: &steam_home,
        libraries: &libraries,
        user_env: &cfg.env,
    };
    let proton = steam_proton(db, cfg);
    let spec = hearth_runners::launch::steam_direct(&d, &proton, Path::new(SHIM))
        .map_err(|e| e.to_string())?;
    Ok(Plan::Process { spec, runner_id: None, steam_appid: Some(appid) })
}

/// Steam's app info writes store links as `scheme:/path`; Steam opens them
/// as `scheme://path` (EA app logs: `EASteamLauncher.exe
/// steam2ea://launchgame/1233570?…`), and EA's parser needs the second
/// slash.
pub fn full_link(url: &str) -> String {
    match url.split_once(":/") {
        Some((scheme, rest)) if !rest.starts_with('/') => format!("{scheme}://{rest}"),
        _ => url.to_owned(),
    }
}

/// The program a Wine prefix opens `url` with (its scheme's
/// `shell\open\command` in the prefix registry), as a path on this
/// machine. Err names the store app that is missing.
pub fn link_handler(pfx: &Path, url: &str) -> Result<PathBuf, String> {
    let scheme = url.split(':').next().unwrap_or_default();
    let store = if scheme == "steam2ea" { "the EA app" } else { scheme };
    let missing = || format!("Steam hands this game to {store}, which is not installed in its Wine prefix yet ({})", pfx.display());
    let reg = std::fs::read_to_string(pfx.join("system.reg")).map_err(|_| missing())?;
    let exe = registry_handler(&reg, scheme).ok_or_else(missing)?;
    let path = windows_to_prefix(pfx, &exe).ok_or_else(missing)?;
    path.is_file().then_some(path).ok_or_else(missing)
}

/// The program (first quoted or first word) of `[Software\\Classes\\<scheme>\\shell\\open\\command]`'s
/// default value in a Wine `system.reg`.
pub fn registry_handler(reg: &str, scheme: &str) -> Option<String> {
    if scheme.is_empty() || !scheme.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '+' || c == '.') {
        return None;
    }
    let head = format!("[Software\\\\Classes\\\\{scheme}\\\\shell\\\\open\\\\command]");
    let lines = reg.lines().skip_while(|l| !l.to_ascii_lowercase().starts_with(&head.to_ascii_lowercase())).skip(1);
    let value = lines.take_while(|l| !l.starts_with('[')).find_map(|l| l.strip_prefix("@=\""))?;
    // Registry string escapes: \\ -> \, \" -> ".
    let v = value.strip_suffix('"')?.replace("\\\"", "\"").replace("\\\\", "\\");
    let exe = if let Some(rest) = v.strip_prefix('"') { rest.split('"').next()? } else { v.split(' ').next()? };
    (!exe.is_empty()).then(|| exe.to_owned())
}

/// `C:\\Program Files\\…` → `<pfx>/drive_c/Program Files/…` (C: only).
pub fn windows_to_prefix(pfx: &Path, win: &str) -> Option<PathBuf> {
    let rest = win.strip_prefix("C:\\").or_else(|| win.strip_prefix("c:\\"))?;
    if rest.split('\\').any(|c| c == ".." || c.is_empty()) {
        return None;
    }
    Some(rest.split('\\').fold(pfx.join("drive_c"), |p, c| p.join(c)))
}

/// Where Hearth's steamclient library is: `$HEARTH_STEAMCLIENT_SO`, else
/// next to the `hearth` program (`libhearth_steamclient.so`).
pub fn steamclient_library() -> PathBuf {
    if let Some(p) = std::env::var_os("HEARTH_STEAMCLIENT_SO") {
        return PathBuf::from(p);
    }
    let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) else { return PathBuf::new() };
    // Next to the program (a build folder), else <prefix>/lib/hearth.
    [dir.join("libhearth_steamclient.so"), dir.join("../lib/hearth/libhearth_steamclient.so")]
        .into_iter()
        .find(|p| p.is_file())
        .unwrap_or_else(|| dir.join("libhearth_steamclient.so"))
}

/// The game home for Hearth's Steam client: outside the real home (it
/// mirrors the real home with links, so inside it would loop), in
/// `$XDG_RUNTIME_DIR` (per user, cleared at logout; rebuilt every launch).
pub fn steamclient_home() -> anyhow::Result<PathBuf> {
    let run = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).ok_or_else(|| anyhow::anyhow!("XDG_RUNTIME_DIR is not set; Hearth's Steam client needs it for the game's home"))?;
    private_dir(&run)?;
    Ok(run.join("hearth-steamclient-home"))
}

/// `dir` is a real folder (not a link) owned by this user that nobody
/// else can read or write: the session file and game home live in it.
pub fn private_dir(dir: &Path) -> anyhow::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let md = std::fs::symlink_metadata(dir).map_err(|e| anyhow::anyhow!("{}: {e}", dir.display()))?;
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    if !md.is_dir() || md.uid() != me || md.mode() & 0o077 != 0 {
        anyhow::bail!("{} must be a private folder of this user (mode 700) for Hearth's Steam client", dir.display());
    }
    Ok(())
}

/// Milestone 1 of `docs/steam-client-plan.md` (test launches only): a
/// Steam game started without the Steam client, through Proton's Steam
/// path (no `UMU_ID`), with a `HOME` whose `.steam/sdk64/steamclient.so`
/// is Hearth's library. Valve's ownership check still runs first (`run`).
/// Calls are logged to `<state>/hearth/steamclient/<appid>.log`.
pub fn hearth_client_plan(db: &mut Database, _paths: &Paths, config: &Config, game: &GameRow) -> anyhow::Result<Plan> {
    if game.provider != ProviderId::Steam {
        anyhow::bail!("{} is not a Steam game", game.title);
    }
    let appid: u32 = game.provider_game_id.parse()?;
    let install = game.install.as_ref().filter(|i| !i.offline).ok_or_else(|| anyhow::anyhow!("{} is not installed on a mounted drive", game.title))?;
    direct_basics(db, appid).map_err(anyhow::Error::msg)?;
    let cfg = db.launch_config(game.id)?;
    let mut plan = direct_spec(db, config, appid, &install.path, &cfg).map_err(anyhow::Error::msg)?;
    let Plan::Process { spec, .. } = &mut plan else { unreachable!("direct_spec makes a process plan") };
    // It must be Proton's Steam path (Proton's script, not a UMU wrapper).
    let proton_script = Path::new(hearth_runners::PROTON_CACHYOS_DIR).join("proton");
    if !spec.args.first().is_some_and(|a| Path::new(a) == proton_script) {
        anyhow::bail!("Hearth's Steam client needs proton-cachyos's Steam path; this launch runs {:?}", spec.args.first());
    }
    let real = PathBuf::from(std::env::var_os("HOME").ok_or_else(|| anyhow::anyhow!("HOME is not set"))?);
    let home = steamclient_home()?;
    let built = hearth_steamclient::home::build(&real, &steamclient_library(), &home)?;
    for p in &built.skipped {
        tracing::warn!("game home: {} was replaced by a program; left as it is", p.display());
    }

    let log = log_file(game.id).with_file_name(format!("steamclient-{appid}.log"));
    let _ = std::fs::remove_file(&log);
    spec.env.retain(|(k, _)| !matches!(k.as_str(), "UMU_ID" | "HOME" | "HEARTH_STEAMCLIENT_LOG" | "HEARTH_STEAMCLIENT_SESSION" | "HEARTH_STEAMCLIENT_LINK"));
    spec.env.push(("HOME".into(), home.to_string_lossy().into_owned()));
    // Written by `run` after Valve's ownership check, removed at exit.
    let session = steamclient_home()?.with_file_name(format!("hearth-steamclient-{appid}.session"));
    let _ = std::fs::remove_file(&session);
    spec.env.push(("HEARTH_STEAMCLIENT_SESSION".into(), session.to_string_lossy().into_owned()));
    spec.env.push(("HEARTH_STEAMCLIENT_LOG".into(), log.to_string_lossy().into_owned()));
    // The live link (stats, achievements, "logged on"): served by `run`
    // while the game runs, only when Valve is reachable.
    let link = steamclient_home()?.with_file_name(format!("hearth-steamclient-{appid}.sock"));
    spec.env.push(("HEARTH_STEAMCLIENT_LINK".into(), link.to_string_lossy().into_owned()));
    Ok(plan)
}

/// Runs the plan to the end, reporting on `events`.
///
/// A Steam game that Hearth starts without the client is checked for
/// ownership first (see `ensure_owned`). Games started through Steam are not
/// gated here: Steam performs the real licence check, which is what makes
/// family sharing work.
pub async fn run(
    paths: Paths,
    secrets: Arc<dyn SecretStore>,
    game: GameRow,
    plan: Plan,
    events: UnboundedSender<Event>,
) {
    let r = run_inner(&paths, &secrets, &game, plan, &events).await;
    if let Err(e) = r {
        let _ = events.send(Event::Failed(format!("{e:#}")));
    }
}

async fn run_inner(
    paths: &Paths,
    secrets: &Arc<dyn SecretStore>,
    game: &GameRow,
    plan: Plan,
    events: &UnboundedSender<Event>,
) -> anyhow::Result<()> {
    // Hearth's own steamclient: the session file it reads, written only
    // after the ownership check passed, removed when the game ends.
    // Hearth's own steamclient reads the session file; it is written only
    // after the ownership check passed and removed however the launch ends
    // (the guard's Drop), except a hard kill of Hearth itself.
    let mut _session = None;
    let mut live: Option<(steam_vent::Connection, u32, Option<crate::steamlink::Link>)> = None;
    if let Plan::Process { steam_appid: Some(appid), spec, .. } = &plan {
        let env = |key: &str| spec.env.iter().find(|(k, _)| k == key).map(|(_, p)| PathBuf::from(p));
        let target = env("HEARTH_STEAMCLIENT_SESSION");
        let link_path = env("HEARTH_STEAMCLIENT_LINK");
        let install = game.install.as_ref().map(|i| i.path.clone());
        let appid = *appid;
        let mut conn = None;
        let persona_name = std::sync::Mutex::new(None);
        // Valve's signed ownership ticket, for games whose Steam DRM asks
        // for it (ISteamAppTicket).
        let app_ticket = std::sync::Mutex::new(None);
        // The game's DLC Valve confirms this account owns (checked live).
        let dlc = std::sync::Mutex::new(Vec::new());
        let wants_session = target.is_some();
        let check = async {
            let (online, c, ticket) = ensure_owned(paths, secrets, game, appid).await?;
            *app_ticket.lock().unwrap_or_else(|e| e.into_inner()) = ticket;
            if wants_session && let Some(c) = &c {
                *dlc.lock().unwrap_or_else(|e| e.into_inner()) = owned_dlc(c, &dlc_of(paths, appid), appid).await;
            }
            if wants_session && let Some(c) = &c {
                let n = hearth_steam::library::persona_name(c).await.map_err(|e| tracing::warn!("Steam persona name: {e}")).ok().flatten();
                *persona_name.lock().unwrap_or_else(|e| e.into_inner()) = n;
            }
            conn = c;
            Ok(online)
        };
        _session = owned_then_session(check, target.as_deref(), |online| {
            let install = install.ok_or_else(|| anyhow::anyhow!("{} is not installed", game.title))?;
            let mut s = hearth_session(Ok(online), appid, steam_id(paths)?, &install).ok_or_else(|| anyhow::anyhow!("could not describe this launch for Hearth's Steam client (install path?)"))?;
            // One line per key: a name with a line break is left out.
            let owned_dlc = std::mem::take(&mut *dlc.lock().unwrap_or_else(|e| e.into_inner()));
            s.dlc_installed = dlc_installed(paths, appid, &install, &owned_dlc);
            s.owned.extend(owned_dlc.iter().map(|(d, _)| *d));
            s.app_ticket = app_ticket.lock().unwrap_or_else(|e| e.into_inner()).take().filter(|t| t.len() <= hearth_steamclient::session::MAX_TICKET);
            s.persona_name = persona_name.lock().unwrap_or_else(|e| e.into_inner()).take().filter(|n| !n.contains(['\n', '\r'])).and_then(|n| std::ffi::CString::new(n).ok());
            Ok(s)
        })
        .await?;
        // Hearth's own client and Valve reachable: keep the connection for
        // the game's run.
        if let (Some(_), Some(path), Some(conn)) = (&_session, link_path, conn) {
            let ticket = _session.as_ref().and_then(|f| f.ticket.clone());
            let game_info = crate::steamlink::Game { appid, steam_id: steam_id(paths)?, language: steam_language(), app_ticket: ticket };
            let link = match crate::steamlink::start(&path, Arc::new(crate::steamlink::Live::new(conn.clone(), appid)), game_info) {
                Ok(l) => Some(l),
                Err(e) => {
                    tracing::warn!("steamclient link at {}: {e}", path.display());
                    None
                }
            };
            let _ = announce_playing(&conn, steam_id(paths)?, Some(appid)).await;
            live = Some((conn, appid, link));
        }
    }
    let r = run_plan(paths, game, plan, events).await;
    if let Some((conn, appid, link)) = live {
        drop(link);
        if let Ok(id) = steam_id(paths) {
            let _ = announce_playing(&conn, id, None).await;
        }
        tracing::debug!(appid, "game ended; Steam told");
    }
    r
}

/// The ownership check first; only if it passes, and only when the launch
/// uses Hearth's steamclient (`target`), the session file.
async fn owned_then_session(
    check: impl std::future::Future<Output = anyhow::Result<bool>>,
    target: Option<&Path>,
    make: impl FnOnce(bool) -> anyhow::Result<hearth_steamclient::session::Session>,
) -> anyhow::Result<Option<SessionFile>> {
    let online = check.await?;
    let Some(target) = target else { return Ok(None) };
    let s = make(online)?;
    Ok(Some(SessionFile::write(target, &s)?))
}

/// A written session file; dropping it removes the file.
pub struct SessionFile {
    path: PathBuf,
    /// Valve's ownership ticket written into it (for the link's auth tickets).
    pub ticket: Option<Vec<u8>>,
}

impl SessionFile {
    /// Writes the file (mode 0600, replacing an old one); a failed write
    /// leaves no file behind.
    pub fn write(path: &Path, s: &hearth_steamclient::session::Session) -> std::io::Result<SessionFile> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let _ = std::fs::remove_file(path);
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
        let guard = SessionFile { path: path.to_path_buf(), ticket: s.app_ticket.clone() };
        f.write_all(s.to_text().as_bytes())?;
        f.sync_all()?;
        Ok(guard)
    }
}

impl Drop for SessionFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

async fn run_plan(paths: &Paths, game: &GameRow, plan: Plan, events: &UnboundedSender<Event>) -> anyhow::Result<()> {
    if let Some(dir) = shader_dir(game, &plan) {
        precompile_shaders(game.id, &dir, events).await;
    }
    match plan {
        Plan::Steam { appid, url, install } => run_steam(paths, game.id, appid, &url, install, events).await,
        Plan::Process { spec, runner_id, .. } => run_process(paths, game.id, spec, runner_id, events).await,
    }
}

/// The game's shader dir (see `hearth_runners::shaders`), for Proton games.
/// Steam games: `<steamapps>/shadercache/<appid>`, whether Steam or Hearth
/// starts them; other Proton games: what the launch passes to Proton.
fn shader_dir(game: &GameRow, plan: &Plan) -> Option<PathBuf> {
    match plan {
        Plan::Steam { install: true, .. } => None,
        Plan::Steam { appid, .. } => {
            let steamapps = game.install.as_ref()?.path.parent()?.parent()?;
            Some(hearth_runners::shaders::steam_shader_dir(steamapps, *appid))
        }
        Plan::Process { spec, .. } => {
            let get = |k: &str| spec.env.iter().find(|(ek, _)| ek == k).map(|(_, v)| PathBuf::from(v));
            get("STEAM_COMPAT_SHADER_PATH")
                .or_else(|| get("STEAM_COMPAT_DATA_PATH").map(|c| hearth_runners::shaders::compat_shader_dir(&c)))
        }
    }
}

/// After a GPU driver update, recompiles the game's recorded pipelines
/// before it starts, so it does not compile them during loading. Does
/// nothing without recordings, without fossilize-replay (graphics/fossilize)
/// or when the cache is already warm for these drivers. A failed replay
/// never blocks the launch.
async fn precompile_shaders(game_id: i64, dir: &Path, events: &UnboundedSender<Event>) {
    use hearth_runners::shaders;
    let bin = Path::new(shaders::FOSSILIZE_REPLAY);
    let Some(fp) = shaders::driver_fingerprint() else { return };
    if !bin.exists() || !shaders::needs_precompile(dir, &fp) {
        return;
    }
    // Leave two cores for the desktop.
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(2).max(1));
    let Some(cmd) = shaders::precompile_command(dir, bin, threads) else { return };
    let _ = events.send(Event::Waiting("Compiling shaders for the updated GPU driver…".into()));
    let log = log_file(game_id).with_extension("shaders.log");
    let mut cmd = tokio::process::Command::from(cmd);
    cmd.stdin(std::process::Stdio::null());
    match std::fs::File::create(&log).and_then(|f| Ok((f.try_clone()?, f))) {
        Ok((out, err)) => {
            cmd.stdout(out).stderr(err);
        }
        Err(_) => {
            cmd.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        }
    }
    let started = std::time::Instant::now();
    match cmd.status().await {
        Ok(st) if st.success() => {
            tracing::info!(game_id, secs = started.elapsed().as_secs(), "shaders precompiled");
            if let Err(e) = shaders::mark_precompiled(dir, &fp) {
                tracing::warn!("cannot record shader precompile: {e}");
            }
        }
        Ok(st) => tracing::warn!(game_id, code = ?st.code(), log = %log.display(), "shader precompile failed"),
        Err(e) => tracing::warn!(game_id, "cannot run fossilize-replay: {e}"),
    }
}

/// Refuses to start a Steam game the signed-in account does not own.
///
/// `cached` is the last library sync's flag. Steam's live ticket wins; when
/// Steam cannot be reached (offline), the cached licence is used, exactly
/// like Steam's own offline mode.
pub fn ownership_allows(cached: bool, live: Result<bool, String>) -> Result<(), String> {
    match live {
        Ok(true) => Ok(()),
        Ok(false) => Err("Steam says this account does not own it (refunded or revoked?)".into()),
        Err(_) if cached => Ok(()),
        Err(e) => Err(format!("ownership cannot be checked and the last library sync did not list it ({e})")),
    }
}

/// Valve's ownership check before a launch without the Steam client.
/// Ok(true): Valve confirmed it just now; Ok(false): Valve could not be
/// reached and the last library sync listed it (Steam's offline mode).
/// Tells Valve the account is playing `appid` (`None`: nothing, when the
/// game ended), as Steam's client does: the game, then the persona state the user chose in Steam (only if Steam
/// saved one and it is not offline: an offline choice stays offline, and
/// Valve then shows no game). Returns Valve's answer to the persona state
/// (persona state, app shown), when one was sent and answered.
pub async fn announce_playing(conn: &steam_vent::Connection, steam_id: u64, appid: Option<u32>) -> Option<(u32, u32)> {
    let account = (steam_id & 0xffff_ffff) as u32;
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let saved = hearth_steam::local::find_steam_home(&home, None)
        .and_then(|h| std::fs::read_to_string(hearth_steam::launch_options::localconfig_path(&h, account)).ok())
        .and_then(|t| hearth_steam::library::saved_persona_state(&t, account));
    if let Err(e) = hearth_steam::library::set_playing(conn, appid).await {
        tracing::warn!(?appid, "telling Steam what is playing: {e}");
        return None;
    }
    let state = saved.filter(|s| *s != 0)?;
    match hearth_steam::library::set_persona(conn, state).await {
        Ok(shown) => {
            tracing::info!(?appid, state, ?shown, "Steam told what is playing (shown = persona state, app)");
            shown
        }
        Err(e) => {
            tracing::warn!("setting the Steam persona state: {e}");
            None
        }
    }
}

/// The connection used for the check comes back when Valve answered.
async fn ensure_owned(
    paths: &Paths,
    secrets: &Arc<dyn SecretStore>,
    game: &GameRow,
    appid: u32,
) -> anyhow::Result<(bool, Option<steam_vent::Connection>, Option<Vec<u8>>)> {
    let (live, conn) = live_ownership(paths, secrets, appid).await;
    if let Err(e) = &live {
        tracing::debug!(appid, "live ownership check unavailable: {e}");
    }
    let ticket = live.as_ref().ok().cloned().flatten();
    let online = ticket.is_some();
    ownership_allows(game.owned, live.map(|t| t.is_some())).map_err(|e| anyhow::anyhow!("{}: {e}", game.title))?;
    Ok((online, conn.filter(|_| online), ticket))
}

/// The game's DLC from Steam's app info: (DLC app id, has content on disk
/// to install). A DLC with no sized depot is a licence only.
fn dlc_of(paths: &Paths, appid: u32) -> Vec<(u32, bool)> {
    let Ok(db) = Database::open(&paths.database_file()) else { return Vec::new() };
    let Some(info) = steam_app_info(&db, appid) else { return Vec::new() };
    let mut out: Vec<(u32, bool)> = Vec::new();
    for d in &info.depots {
        let Some(dlc) = d.dlc_app.filter(|d| *d != 0 && *d != appid) else { continue };
        let content = d.size.unwrap_or(0) > 0;
        match out.iter_mut().find(|(a, _)| *a == dlc) {
            Some(e) => e.1 |= content,
            None => out.push((dlc, content)),
        }
    }
    out
}

/// Of `dlc`, what Valve says this account owns right now (one ownership
/// ticket request per DLC, as for the game). A DLC Valve cannot answer for
/// is left out: never assumed.
async fn owned_dlc(conn: &steam_vent::Connection, dlc: &[(u32, bool)], appid: u32) -> Vec<(u32, bool)> {
    let mut out = Vec::new();
    for &(d, content) in dlc {
        match hearth_steam::library::ownership_ticket(conn, d).await {
            Ok(Some(_)) => out.push((d, content)),
            Ok(None) => {}
            Err(e) => tracing::warn!(appid, dlc = d, "DLC ownership check: {e}"),
        }
    }
    tracing::info!(appid, owned = ?out.iter().map(|(d, _)| d).collect::<Vec<_>>(), of = dlc.len(), "DLC owned (Valve)");
    out
}

/// Owned DLC that is installed: its depots are in the game's Steam
/// manifest, or it has no content to install.
fn dlc_installed(_paths: &Paths, appid: u32, install: &Path, owned: &[(u32, bool)]) -> std::collections::BTreeSet<u32> {
    let manifest = install.parent().and_then(Path::parent).map(|steamapps| steamapps.join(format!("appmanifest_{appid}.acf")));
    let on_disk: Vec<u32> = manifest
        .and_then(|m| std::fs::read_to_string(&m).ok().and_then(|t| hearth_steam::local::parse_app_manifest(&m, &t).ok()))
        .map(|m| m.installed_dlc)
        .unwrap_or_default();
    owned.iter().filter(|(d, content)| !content || on_disk.contains(d)).map(|(d, _)| *d).collect()
}

/// What Hearth's steamclient may tell the game, once ownership was
/// allowed: only this app is owned; `online` says whether Valve confirmed
/// it just now. `None` when ownership was refused (no session, no launch).
pub fn hearth_session(allowed: Result<bool, String>, appid: u32, steam_id: u64, install_dir: &Path) -> Option<hearth_steamclient::session::Session> {
    let online = allowed.ok()?;
    // One line per key: a path with a line break (or NUL) cannot be written
    // safely, and an empty one means no install.
    let dir = install_dir.to_str()?;
    if dir.is_empty() || dir.contains(['\n', '\r', '\0']) {
        return None;
    }
    let c = |s: &str| std::ffi::CString::new(s).ok();
    let (lang, country) = {
        let (_, country) = crate::epic::locale();
        (steam_language(), country)
    };
    Some(hearth_steamclient::session::Session {
        appid,
        steam_id,
        owned: [appid].into(),
        language: c(&lang)?,
        languages: c(&lang)?,
        country: c(&country)?,
        install_dir: Some(c(dir)?),
        build_id: 0,
        online,
        persona_name: None,
        app_ticket: None,
        dlc_installed: Default::default(),
    })
}


/// The signed-in Steam account's SteamID64.
fn steam_id(paths: &Paths) -> anyhow::Result<u64> {
    let db = Database::open(&paths.database_file())?;
    let a = db
        .accounts(ProviderId::Steam)?
        .into_iter()
        .find(|a| a.state == AuthState::SignedIn)
        .ok_or_else(|| anyhow::anyhow!("not signed in to Steam"))?;
    Ok(a.account_id.parse()?)
}

/// Asks Steam for the app's ownership ticket. `Err` means Steam could not
/// answer; it is not proof of anything. The connection is returned too.
async fn live_ownership(paths: &Paths, secrets: &Arc<dyn SecretStore>, appid: u32) -> (Result<Option<Vec<u8>>, String>, Option<steam_vent::Connection>) {
    let account = (|| {
        let db = Database::open(&paths.database_file()).map_err(|e| format!("database: {e}"))?;
        Ok::<_, String>(db.accounts(ProviderId::Steam).map_err(|e| format!("database: {e}"))?.into_iter().find(|a| a.state == AuthState::SignedIn).and_then(|a| a.display_name))
    })();
    let account = match account {
        Ok(Some(a)) => a,
        Ok(None) => return (Err("not signed in to Steam".into()), None),
        Err(e) => return (Err(e), None),
    };
    let conn = match hearth_steam::SteamAuth::new(secrets.clone()).session(&account).await {
        Ok(c) => c,
        Err(e) => return (Err(e.to_string()), None),
    };
    let owned = hearth_steam::library::ownership_ticket(&conn, appid).await.map_err(|e| e.to_string());
    (owned, Some(conn))
}

// ------------------------------------------------------------------ Steam

/// Is the Steam client running (someone reads its pipe)?
pub fn steam_running() -> bool {
    use std::os::unix::fs::OpenOptionsExt;
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(home.join(".steam/steam.pipe"))
        .is_ok()
}

/// Starts Steam in the tray if it is not running (Hearth start-up option).
pub fn start_steam_silently() -> anyhow::Result<bool> {
    if steam_running() {
        return Ok(false);
    }
    spawn_steam(&[])?;
    Ok(true)
}

/// Runs `steam-launch -silent [args]` (LSU environment, see one-account.md).
fn spawn_steam(args: &[&str]) -> anyhow::Result<()> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let launcher = [home.join(".local/bin/steam-launch"), PathBuf::from("/usr/local/bin/steam")]
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| anyhow::anyhow!("Steam is not installed (no steam-launch or /usr/local/bin/steam)"))?;
    let mut cmd = std::process::Command::new(&launcher);
    // -silent: Steam starts in the tray, without its window.
    cmd.arg("-silent").args(args);
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    cmd.spawn()?;
    Ok(())
}

/// Sends a `steam://` URL to the running client, or starts Steam with it.
pub fn send_steam_url(url: &str) -> anyhow::Result<&'static str> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let pipe = PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".steam/steam.pipe");
    // O_NONBLOCK: opening a FIFO for writing fails with ENXIO when nobody
    // reads it, i.e. Steam is not running, instead of blocking forever.
    match std::fs::OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(&pipe) {
        Ok(mut f) => {
            f.write_all(format!("{url}\n").as_bytes())?;
            Ok("sent to the running Steam")
        }
        Err(e) if e.raw_os_error() == Some(libc::ENXIO) || e.kind() == std::io::ErrorKind::NotFound => {
            spawn_steam(&[url])?;
            Ok("starting Steam")
        }
        Err(e) => Err(anyhow::anyhow!("writing to {}: {e}", pipe.display())),
    }
}

/// Steam's own record of game processes: `logs/console_log.txt` gets
/// "Game process added : AppID <id> ..." when a game starts and
/// "Game process removed: AppID <id> ..." when its last process ends
/// (seen on this machine, 2026-12-08). Reading it is more reliable than
/// matching Linux process names from FreeBSD.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteamGameEvent {
    Added,
    Removed,
}

/// Steam's launch steps for `appid` in a chunk of its log, as short status
/// text ("GameAction [AppID <id>, ActionID n] : LaunchApp changed task to
/// <Task>", seen on this machine).
pub fn steam_launch_steps(text: &str, appid: u32) -> Vec<String> {
    let id = format!("GameAction [AppID {appid},");
    text.lines()
        .filter_map(|l| {
            let rest = l.split_once("] ")?.1;
            if !rest.starts_with(&id) {
                return None;
            }
            let task = rest.split_once("changed task to ")?.1.split_whitespace().next()?;
            Some(match task {
                "RunningInstallScript" => "Steam: running install scripts…".into(),
                "SynchronizingStats" => "Steam: syncing stats…".into(),
                "SynchronizingCloud" | "SynchronizingCloudSaves" => "Steam: syncing cloud saves…".into(),
                "UpdatingApp" | "ProcessingUpdate" | "UpdatingAppInfo" => "Steam: updating the game…".into(),
                "CreatingProcess" => "Starting the game…".into(),
                "WaitingGameWindow" => "Waiting for the game window…".into(),
                "Completed" => "Started".into(),
                "Failed" => "Steam could not start the game (see Steam)".into(),
                other => format!("Steam: {other}"),
            })
        })
        .collect()
}

/// The last start/stop event for `appid` in a chunk of Steam's log.
pub fn last_steam_event(text: &str, appid: u32) -> Option<SteamGameEvent> {
    let id = format!("AppID {appid} ");
    let mut last = None;
    for line in text.lines() {
        let Some(rest) = line.split_once("] ").map(|(_, r)| r) else { continue };
        if let Some(r) = rest.strip_prefix("Game process added : ") {
            if r.starts_with(&id) {
                last = Some(SteamGameEvent::Added);
            }
        } else if let Some(r) = rest.strip_prefix("Game process removed: ")
            && r.starts_with(&id)
        {
            last = Some(SteamGameEvent::Removed);
        }
    }
    last
}

/// Follows Steam's console log from a byte offset.
struct SteamLog {
    path: PathBuf,
    offset: u64,
}

impl SteamLog {
    fn open() -> Self {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let path = home.join(".steam/steam/logs/console_log.txt");
        let offset = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        Self { path, offset }
    }

    /// Text added since the last call. Steam starts a new file when it
    /// restarts; a shorter file is read from the beginning.
    fn new_text(&mut self) -> String {
        use std::io::{Read, Seek, SeekFrom};
        let Ok(mut f) = std::fs::File::open(&self.path) else { return String::new() };
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        if len < self.offset {
            self.offset = 0;
        }
        let mut buf = Vec::new();
        if f.seek(SeekFrom::Start(self.offset)).is_ok() && f.read_to_end(&mut buf).is_ok() {
            // Only whole lines; a half-written line is read next time.
            let end = buf.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
            buf.truncate(end);
            self.offset += end as u64;
        }
        String::from_utf8_lossy(&buf).into_owned()
    }
}

/// Is the game running now, by the whole current log?
fn steam_game_running_now(appid: u32) -> bool {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    std::fs::read_to_string(home.join(".steam/steam/logs/console_log.txt"))
        .map(|t| last_steam_event(&t, appid) == Some(SteamGameEvent::Added))
        .unwrap_or(false)
}

async fn run_steam(paths: &Paths, game_id: i64, appid: u32, url: &str, install: bool, events: &UnboundedSender<Event>) -> anyhow::Result<()> {
    let mut log = SteamLog::open();
    let already = !install && steam_game_running_now(appid);
    let how = send_steam_url(url)?;
    if install {
        let _ = events.send(Event::Waiting(format!("Steam's install dialog: {how}")));
        let _ = events.send(Event::Exited { code: None, minutes: 0 });
        return Ok(());
    }
    if !already {
        let _ = events.send(Event::Waiting(format!("Waiting for Steam ({how})…")));
        let deadline = tokio::time::Instant::now() + STEAM_START_WAIT;
        loop {
            let text = log.new_text();
            if let Some(step) = steam_launch_steps(&text, appid).pop() {
                let _ = events.send(Event::Waiting(step));
            }
            match last_steam_event(&text, appid) {
                Some(SteamGameEvent::Added) => break,
                // Started and ended between two polls (crash at start).
                Some(SteamGameEvent::Removed) => anyhow::bail!("the game closed right after Steam started it"),
                None => {}
            }
            if tokio::time::Instant::now() > deadline {
                anyhow::bail!("Steam did not start the game within 3 minutes (check Steam's window)");
            }
            tokio::time::sleep(POLL).await;
        }
    }
    let db = Database::open(&paths.database_file())?;
    let session = db.session_start(game_id, None)?;
    let _ = events.send(Event::Started { pgid: None });
    loop {
        tokio::time::sleep(POLL).await;
        if last_steam_event(&log.new_text(), appid) == Some(SteamGameEvent::Removed) {
            break;
        }
    }
    db.session_end(session, None)?;
    let _ = events.send(Event::Exited { code: None, minutes: db.hearth_minutes(game_id)? });
    Ok(())
}

// ---------------------------------------------------------------- process

async fn run_process(paths: &Paths, game_id: i64, spec: LaunchSpec, runner_id: Option<i64>, events: &UnboundedSender<Event>) -> anyhow::Result<()> {
    let log = log_file(game_id);
    if let Some(d) = log.parent() {
        std::fs::create_dir_all(d)?;
    }
    // Proton creates the prefix inside, but the compat dir itself must exist
    // (a Steam game never started through Steam has none yet).
    if let Some(p) = &spec.prefix {
        std::fs::create_dir_all(p)?;
    }
    let out = std::fs::File::create(&log)?;
    let mut cmd = tokio::process::Command::new(&spec.program);
    cmd.args(&spec.args).envs(spec.env.iter().map(|(k, v)| (k, v))).stdin(std::process::Stdio::null());
    cmd.stdout(out.try_clone()?).stderr(out);
    if let Some(cwd) = &spec.cwd {
        cmd.current_dir(cwd);
    }
    // Own process group: Stop ends the game and everything it started,
    // and closing Hearth does not end the game.
    cmd.process_group(0);
    let mut child = cmd.spawn().map_err(|e| anyhow::anyhow!("starting {}: {e}", spec.program.display()))?;
    let pgid = child.id().map(|p| p as i32);
    let db = Database::open(&paths.database_file())?;
    let session = db.session_start(game_id, runner_id)?;
    let _ = events.send(Event::Started { pgid });
    let status = child.wait().await?;
    // xdg-open and some launchers exit at once; their session is ~0 min.
    db.session_end(session, status.code())?;
    let _ = events.send(Event::Exited { code: status.code(), minutes: db.hearth_minutes(game_id)? });
    Ok(())
}

/// Ends a game Hearth started: SIGTERM to its whole process group. For
/// Proton games, the wineserver of the prefix is asked to end too.
pub fn stop(pgid: i32, prefix: Option<&Path>) {
    // SAFETY: kill(2) with a negative pid signals a process group; no memory is touched.
    unsafe {
        libc::kill(-pgid, libc::SIGTERM);
    }
    if let Some(pfx) = prefix {
        let wineserver = Path::new(hearth_runners::PROTON_CACHYOS_DIR).join("files/bin/wineserver");
        if wineserver.is_file() {
            let _ = std::process::Command::new(wineserver).arg("-k").env("WINEPREFIX", pfx.join("pfx")).status();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A store link opens with the program the prefix registered for its
    /// scheme (Mirror's Edge Catalyst: steam2ea → EASteamLauncher.exe); C:
    /// paths map into the prefix; anything odd is refused.
    #[test]
    fn store_link_handler_from_registry() {
        let reg = "[Software\\\\Classes\\\\steam2ea] 1\n@=\"URL:Steam2EA Protocol\"\n\n[Software\\\\Classes\\\\steam2ea\\\\shell\\\\open\\\\command] 1796517480\n#time=1dd\n@=\"\\\"C:\\\\Program Files\\\\Electronic Arts\\\\EA Desktop\\\\13.841\\\\EA Desktop\\\\EASteamLauncher.exe\\\" \\\"%1\\\" \\\"%2\\\"\"\n\n[Software\\\\Classes\\\\svgfile] 1\n@=\"SVG\"\n";
        assert_eq!(registry_handler(reg, "steam2ea").as_deref(), Some("C:\\Program Files\\Electronic Arts\\EA Desktop\\13.841\\EA Desktop\\EASteamLauncher.exe"));
        assert_eq!(registry_handler(reg, "uplay"), None);
        assert_eq!(registry_handler(reg, "svgfile"), None, "no shell\\open\\command");
        assert_eq!(registry_handler(reg, "steam2ea\\shell"), None, "odd scheme");
        let pfx = Path::new("/p/pfx");
        assert_eq!(windows_to_prefix(pfx, "C:\\Program Files\\EA\\x.exe"), Some(PathBuf::from("/p/pfx/drive_c/Program Files/EA/x.exe")));
        assert_eq!(windows_to_prefix(pfx, "D:\\x.exe"), None);
        assert_eq!(windows_to_prefix(pfx, "C:\\..\\x.exe"), None);
        // On disk: found only when the program exists.
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("pfx");
        std::fs::create_dir_all(p.join("drive_c/Program Files/Electronic Arts/EA Desktop/13.841/EA Desktop")).unwrap();
        std::fs::write(p.join("system.reg"), reg).unwrap();
        assert_eq!(full_link("steam2ea:/launchgame/1233570?platform=steam&theme=mec"), "steam2ea://launchgame/1233570?platform=steam&theme=mec");
        assert_eq!(full_link("steam2ea://launchgame/1"), "steam2ea://launchgame/1");
        assert_eq!(full_link("uplay:/launch/5"), "uplay://launch/5");
        let url = "steam2ea:/launchgame/1233570?platform=steam";
        assert!(link_handler(&p, url).unwrap_err().contains("the EA app, which is not installed"));
        std::fs::write(p.join("drive_c/Program Files/Electronic Arts/EA Desktop/13.841/EA Desktop/EASteamLauncher.exe"), "").unwrap();
        assert!(link_handler(&p, url).unwrap().ends_with("EA Desktop/EASteamLauncher.exe"));
    }

    /// The Steam client's own language setting is read only from
    /// HKCU/Software/Valve/Steam; anything odd means english.
    #[test]
    fn steam_language_from_registry() {
        let reg = "\"Registry\"\n{\n\t\"HKCU\"\n\t{\n\t\t\"Software\"\n\t\t{\n\t\t\t\"Valve\"\n\t\t\t{\n\t\t\t\t\"Steam\"\n\t\t\t\t{\n\t\t\t\t\t\"Rate\"\t\t\"30000\"\n\t\t\t\t\t\"language\"\t\t\"french\"\n\t\t\t\t}\n\t\t\t\t\"Steamsteamglobal\"\n\t\t\t\t{\n\t\t\t\t\t\"language\"\t\t\"german\"\n\t\t\t\t}\n";
        assert_eq!(language_in_registry(reg).as_deref(), Some("french"));
        assert_eq!(language_in_registry(&reg.replace("\"french\"", "\"fr ench\"")), None);
        assert_eq!(language_in_registry(&reg.replace("\"language\"\t\t\"french\"", "")), None, "never another block's value");
        assert_eq!(language_in_registry(""), None);
    }

    /// Games shipping Easy Anti-Cheat or BattlEye (at the top or one folder
    /// down) are found; others are not.
    #[test]
    fn anti_cheat_is_found() {
        let d = tempfile::tempdir().unwrap();
        assert!(!has_anti_cheat(d.path()));
        std::fs::create_dir_all(d.path().join("Game/Binaries")).unwrap();
        std::fs::write(d.path().join("game.exe"), "").unwrap();
        assert!(!has_anti_cheat(d.path()));
        for (p, dir) in [("EasyAntiCheat", true), ("Game/BattlEye", true), ("start_protected_game.exe", false), ("Game/EasyAntiCheat_EOS.sys", false)] {
            let t = tempfile::tempdir().unwrap();
            let full = t.path().join(p);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            if dir { std::fs::create_dir_all(&full).unwrap() } else { std::fs::write(&full, "").unwrap() }
            assert!(has_anti_cheat(t.path()), "{p}");
        }
        assert!(!has_anti_cheat(&d.path().join("missing")));
    }

    /// hearth-session: a session exists only when ownership was allowed;
    /// it owns exactly the launched app; `online` is passed through.
    #[test]
    fn session_only_after_ownership() {
        let dir = std::path::Path::new("/games/Lonely");
        assert!(hearth_session(Err("Steam says this account does not own it".into()), 2386250, 76561198000000001, dir).is_none());
        let on = hearth_session(Ok(true), 2386250, 76561198000000001, dir).unwrap();
        assert_eq!(on.owned.iter().copied().collect::<Vec<_>>(), [2386250]);
        assert!(on.owns(2386250) && !on.owns(440));
        assert!(on.online);
        assert_eq!((on.appid, on.steam_id), (2386250, 76561198000000001));
        assert_eq!(on.install_dir.as_ref().unwrap().to_str().unwrap(), "/games/Lonely");
        let off = hearth_session(Ok(false), 2386250, 76561198000000001, dir).unwrap();
        assert!(!off.online && off.owns(2386250));
        // The file Hearth writes reads back the same and holds no secrets.
        let text = on.to_text();
        assert_eq!(hearth_steamclient::session::Session::parse(&text), Some(on));
        assert!(!text.contains("token") && !text.contains("password"));
    }

    /// The session file is private (0600), replaces an old one, and is
    /// removed when its guard goes (also on early returns and panics).
    #[test]
    fn session_file_is_private_and_removed() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("x.session");
        std::fs::write(&p, "old").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        let s = hearth_session(Ok(true), 10, 20, std::path::Path::new("/g")).unwrap();
        {
            let _g = SessionFile::write(&p, &s).unwrap();
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::read_to_string(&p).unwrap(), s.to_text());
        }
        assert!(!p.exists(), "guard dropped: file must be gone");
        let r = std::panic::catch_unwind(|| {
            let _g = SessionFile::write(&p, &s).unwrap();
            panic!("game launch failed");
        });
        assert!(r.is_err());
        assert!(!p.exists(), "file left after a panic");
        // Unusable paths: no session.
        for bad in ["", "/g/a\nowned=440", "/g/a\rb"] {
            assert!(hearth_session(Ok(true), 10, 20, std::path::Path::new(bad)).is_none(), "{bad:?}");
        }
    }

    /// The check runs first; a refusal writes nothing; no target, no file.
    #[test]
    fn ownership_check_before_any_session_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("y.session");
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let make = |online| Ok(hearth_session(Ok(online), 10, 20, std::path::Path::new("/g")).unwrap());
        let refused = rt.block_on(owned_then_session(async { anyhow::bail!("not owned") }, Some(&p), make));
        assert!(refused.is_err());
        assert!(!p.exists(), "a refusal wrote a session");
        let none = rt.block_on(owned_then_session(async { Ok(true) }, None, make)).unwrap();
        assert!(none.is_none());
        let made = rt.block_on(owned_then_session(async { Ok(false) }, Some(&p), make)).unwrap().unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("online=0\n") && text.contains("owned=10\n"), "{text}");
        drop(made);
        assert!(!p.exists());
    }

    /// The folder for session files must be private to this user.
    #[test]
    fn runtime_dir_must_be_private() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(private_dir(d.path()).is_ok());
        for mode in [0o750, 0o705, 0o777, 0o1777] {
            std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(mode)).unwrap();
            assert!(private_dir(d.path()).is_err(), "{mode:o}");
        }
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let link = d.path().join("l");
        std::os::unix::fs::symlink(d.path(), &link).unwrap();
        assert!(private_dir(&link).is_err());
        assert!(private_dir(&d.path().join("missing")).is_err());
    }

    fn steam_game(path: &str) -> GameRow {
        GameRow {
            id: 7,
            provider: ProviderId::Steam,
            provider_game_id: "2947440".into(),
            title: "SILENT HILL f".into(),
            sort_key: "silent hill f".into(),
            category: hearth_core::models::Category::Game,
            favorite: false,
            owned: true,
            playtime_minutes: 0,
            last_played: None,
            install: Some(hearth_core::library::InstallInfo { path: path.into(), size_bytes: None, offline: false }),
            target: None,
            art: Default::default(),
            tag: None,
        }
    }

    #[test]
    fn shader_dirs_match_what_proton_uses() {
        let g = steam_game("/mnt/tank/SteamLibrary/steamapps/common/SILENT HILL f");
        let through_steam = Plan::Steam { appid: 2947440, url: String::new(), install: false };
        assert_eq!(shader_dir(&g, &through_steam), Some(PathBuf::from("/mnt/tank/SteamLibrary/steamapps/shadercache/2947440")));
        assert_eq!(shader_dir(&g, &Plan::Steam { appid: 2947440, url: String::new(), install: true }), None);
        let spec = |env: Vec<(String, String)>| Plan::Process {
            spec: LaunchSpec { program: "/p".into(), args: vec![], env, cwd: None, prefix: None },
            runner_id: None,
            steam_appid: None,
        };
        let direct = spec(vec![("STEAM_COMPAT_SHADER_PATH".into(), "/lib/steamapps/shadercache/1".into())]);
        assert_eq!(shader_dir(&g, &direct), Some(PathBuf::from("/lib/steamapps/shadercache/1")));
        let local = spec(vec![("STEAM_COMPAT_DATA_PATH".into(), "/h/prefixes/7".into())]);
        assert_eq!(shader_dir(&g, &local), Some(PathBuf::from("/h/prefixes/7/shadercache")));
        // Native programs (no Proton): nothing to precompile.
        assert_eq!(shader_dir(&g, &spec(vec![])), None);
    }

    // Lines copied from this machine's console_log.txt (2026-12-08), cut short.
    const LOG: &str = "[2026-12-08 01:30:12] Game process added : AppID 1928420 \"DXVK_HUD=fps /home/u/.steam/steam/ubuntu12_32/reaper SteamLaunch AppId=1928420 -- x\"
[2026-12-08 01:30:17] Game process updated : AppID 1928420 \"x\"
[2026-12-08 01:30:20] Game process added : AppID 19284200 \"other app\"
";

    #[test]
    fn direct_launch_needs_a_live_licence() {
        // Steam says owned: fine.
        assert!(ownership_allows(false, Ok(true)).is_ok());
        // Steam says revoked: refuse even if the cache was stale-positive.
        assert!(ownership_allows(true, Ok(false)).is_err());
        // Steam offline: trust the last sync only when it said owned.
        assert!(ownership_allows(true, Err("offline".into())).is_ok());
        assert!(ownership_allows(false, Err("offline".into())).is_err());
        // Steam offline and the cache never listed it: refuse.
        assert!(ownership_allows(false, Err("not signed in".into())).is_err());
    }

    #[test]
    fn reads_steam_game_events() {
        assert_eq!(last_steam_event(LOG, 1928420), Some(SteamGameEvent::Added));
        assert_eq!(last_steam_event(LOG, 192842), None, "the appid must match exactly");
        let ended = format!("{LOG}[2026-12-08 01:34:01] Game process removed: AppID 1928420 \"x\"\n");
        assert_eq!(last_steam_event(&ended, 1928420), Some(SteamGameEvent::Removed));
        assert_eq!(last_steam_event("", 1), None);
    }

    #[test]
    fn steam_steps_become_status() {
        let log = "[2026-12-08 01:54:26] GameAction [AppID 2386250, ActionID 7] : LaunchApp changed task to RunningInstallScript with \"\"
[2026-12-08 01:54:27] GameAction [AppID 2386250, ActionID 7] : LaunchApp waiting for user response to CreatingProcess \"\"
[2026-12-08 01:54:27] GameAction [AppID 2386250, ActionID 7] : LaunchApp changed task to WaitingGameWindow with \"\"
[2026-12-08 01:54:27] GameAction [AppID 99, ActionID 1] : LaunchApp changed task to Completed with \"\"
";
        assert_eq!(steam_launch_steps(log, 2386250), vec!["Steam: running install scripts…", "Waiting for the game window…"]);
    }

    #[test]
    fn follows_a_growing_and_restarted_log() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("console_log.txt");
        std::fs::write(&path, "old line\n").unwrap();
        let mut log = SteamLog { offset: std::fs::metadata(&path).unwrap().len(), path: path.clone() };
        assert_eq!(log.new_text(), "");
        std::fs::write(&path, "old line\nnew line\npartial").unwrap();
        assert_eq!(log.new_text(), "new line\n", "half-written lines wait");
        std::fs::write(&path, "fresh\n").unwrap();
        assert_eq!(log.new_text(), "fresh\n", "a restarted (shorter) log is read from the start");
    }
}
