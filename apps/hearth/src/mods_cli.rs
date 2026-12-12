//! `hearth mods <game> ...`: the mod manager from the terminal.

use crate::context::Context;
use hearth_mods::{GameLayout, ModStore};

fn open(ctx: &mut Context, query: &str) -> anyhow::Result<(String, ModStore, GameLayout)> {
    let (g, s, l) = open_game(ctx, query)?;
    Ok((g.title, s, l))
}

fn open_game(ctx: &mut Context, query: &str) -> anyhow::Result<(hearth_core::library::GameRow, ModStore, GameLayout)> {
    let games = ctx.db.games()?;
    let g = crate::library_cli::find(&games, query)?.clone();
    let (s, l) = crate::mods::for_game(&mut ctx.db, &ctx.paths, &ctx.config, &g)?;
    Ok((g, s, l))
}

pub fn sort(ctx: &mut Context, query: &str, offline: bool, undo: bool, apply: bool, update: bool) -> anyhow::Result<()> {
    let (g, s, l) = open_game(ctx, query)?;
    if undo {
        println!("{}", if s.undo_sort(&l)? { "Load order from before the last sort is back." } else { "Nothing to undo." });
        return Ok(());
    }
    let repo = crate::loot::repo_for(crate::nexus_cli::steam_appid(&g), &l);
    let meta = match (repo, offline) {
        (Some(repo), false) => {
            let (ml, pre, note) = tokio::runtime::Runtime::new()?.block_on(crate::loot::files(&ctx.paths, repo, update, &ctx.config.loot)).map_err(anyhow::Error::msg)?;
            println!("{}", crate::loot::status(repo, &ml, &ctx.config.loot));
            if let Some(n) = note {
                println!("{n}");
            }
            Some(crate::loot::parse(&ml, &pre).map_err(anyhow::Error::msg)?)
        }
        _ => None,
    };
    let r = s.sort_plugins_with(&l, meta.as_ref(), apply)?;
    println!("{}", crate::loot::summary(&r, apply));
    for (i, p) in r.order.iter().enumerate() {
        let off = if r.off.contains(p) { " (off)" } else { "" };
        let info = r.info.get(p).map(|i| format!(" {}{}", i.version.as_deref().map(|v| format!("v{v} ")).unwrap_or_default(), i.crc.map(|c| format!("{c:08X}")).unwrap_or_default())).unwrap_or_default();
        let cur = r.info.get(p).map(|i| &i.current_tags).filter(|t| !t.is_empty()).map(|t| format!("  Bash Tags in plugin: {}", t.join(", "))).unwrap_or_default();
        let tags = r.tags.get(p).map(|t| format!("  Bash Tags suggested: {}", t.join(", "))).unwrap_or_default();
        let tags = format!("{cur}{tags}");
        println!("  {i:>3} {:<50} {:<22}{info}{tags}", format!("{p}{off}"), r.groups.get(p).map(String::as_str).unwrap_or(""));
    }
    for n in &r.notes {
        println!("{}", crate::loot::note_line(n));
    }
    if r.cycle.is_none() && r.moved > 0 {
        if apply {
            println!("Applied. Undo: hearth mods {query} sort --undo");
        } else {
            println!("Not applied yet (like LOOT: check it first). Apply: hearth mods {query} sort --apply");
        }
    }
    Ok(())
}

pub fn list(ctx: &mut Context, query: &str) -> anyhow::Result<()> {
    let (title, s, l) = open(ctx, query)?;
    println!("{title}: mods go into {}", l.target.display());
    if let Some(p) = &l.plugins_txt {
        println!("  load order file: {}", p.display());
    }
    for (i, m) in s.mods().iter().enumerate() {
        println!("  {:>2} {} {:<28} {}", i + 1, if m.enabled { "on " } else { "off" }, m.id, m.name);
    }
    if let Some(man) = s.manifest() {
        println!("  deployed: {} files", man.files.len());
    }
    Ok(())
}

pub fn install(ctx: &mut Context, query: &str, archive: &std::path::Path) -> anyhow::Result<()> {
    let (_, s, l) = open(ctx, query)?;
    let m = s.install_archive(archive, None, &l.target)?;
    println!("Installed {} as `{}` (off; `hearth mods {query} enable {}`)", m.name, m.id, m.id);
    Ok(())
}

pub fn enable(ctx: &mut Context, query: &str, id: &str, on: bool) -> anyhow::Result<()> {
    let (_, s, l) = open(ctx, query)?;
    if !s.mods().iter().any(|m| m.id == id) {
        anyhow::bail!("no mod `{id}` (see `hearth mods {query} list`)");
    }
    s.set_enabled(id, on)?;
    let n = s.deploy(&l)?;
    println!("Deployed: {n} files in the game");
    Ok(())
}

pub fn vanilla(ctx: &mut Context, query: &str) -> anyhow::Result<()> {
    let (_, s, l) = open(ctx, query)?;
    for m in s.mods() {
        s.set_enabled(&m.id, false)?;
    }
    println!("Removed {} files; the game is vanilla again", s.undeploy(&l)?);
    Ok(())
}

pub fn masterlist_source(ctx: &mut Context, query: &str, source: Option<String>) -> anyhow::Result<()> {
    let (g, _, l) = open_game(ctx, query)?;
    let repo = crate::loot::repo_for(crate::nexus_cli::steam_appid(&g), &l).ok_or_else(|| anyhow::anyhow!("{} has no LOOT masterlist", g.title))?;
    match source.as_deref().map(str::trim) {
        None => {}
        Some("default") | Some("") => {
            ctx.config.loot.masterlists.remove(repo);
            ctx.save_config()?;
        }
        Some(x) if x.starts_with("https://") || x.starts_with("http://") || std::path::Path::new(x).is_file() => {
            ctx.config.loot.masterlists.insert(repo.into(), x.to_owned());
            ctx.save_config()?;
        }
        Some(x) => anyhow::bail!("{x}: not a web address (https://...) or an existing file"),
    }
    println!("{}: masterlist from {}", g.title, crate::loot::source_of(repo, &ctx.config.loot));
    Ok(())
}

pub fn remove(ctx: &mut Context, query: &str, id: &str) -> anyhow::Result<()> {
    let (_, s, l) = open(ctx, query)?;
    let Some(m) = s.mods().into_iter().find(|m| m.id == id) else { anyhow::bail!("no mod `{id}` (see `hearth mods {query} list`)") };
    s.undeploy(&l)?;
    s.remove(id)?;
    let n = if s.mods().iter().any(|m| m.enabled) { s.deploy(&l)? } else { 0 };
    println!("Removed {} ({n} files deployed from the other mods)", m.name);
    Ok(())
}

/// The game's Steam home (for its launch options).
fn steam_home(ctx: &Context) -> Option<std::path::PathBuf> {
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    hearth_steam::local::find_steam_home(&home, ctx.config.steam.home.as_deref())
}

/// `hearth mods <game> loader [status|on|off|check|unhook]`: the game's
/// script extender (SKSE64, F4SE, ...).
pub fn loader(ctx: &mut Context, query: &str, what: &str) -> anyhow::Result<()> {
    let (g, _s, l) = open_game(ctx, query)?;
    let appid = crate::nexus_cli::steam_appid(&g).or(l.appid).ok_or_else(|| anyhow::anyhow!("{} is not a game Hearth knows a script extender for", g.title))?;
    let data = ctx.paths.data_dir.clone();
    let sh = steam_home(ctx);
    let info = crate::loaders::info(sh.as_deref(), &data, appid, &l.game_dir).ok_or_else(|| anyhow::anyhow!("Hearth knows no script extender for {}", g.title))?;
    match what {
        "status" => {
            println!("{}", info.status.summary());
            if let Some(p) = &info.status.loader_path {
                println!("Loader: {}", p.display());
            }
            println!("Play uses it: {}", if info.on { "yes" } else { "no (turn on: hearth mods <game> loader on)" });
            match &info.hooked {
                crate::loaders::Hooked::Yes => println!("Steam launch options: Hearth's hook is in place"),
                crate::loaders::Hooked::No => println!("Steam launch options: no hook yet (added at the next Play or `loader on` while Steam is closed)"),
                crate::loaders::Hooked::Unknown(why) => println!("Steam launch options: {why}"),
            }
            if let Some((dom, id)) = info.loader.nexus {
                println!("Current build: on Nexus Mods (https://www.nexusmods.com/{dom}/mods/{id}); `loader check` reads the official page");
            }
        }
        "on" | "off" => {
            let on = what == "on";
            crate::loaders::set_on(&data, appid, info.loader, &l.game_dir, on)?;
            println!("{} {} for {}.", info.loader.name, if on { "on" } else { "off" }, g.title);
            if on && info.status.matches_game() == Some(false) {
                println!("Warning: {}", info.status.summary());
            }
            if on && info.hooked != crate::loaders::Hooked::Yes {
                match sh.as_deref().map(|h| crate::loaders::set_hook(h, &data, appid, true)) {
                    Some(Ok(())) => println!("Hearth's hook added to the game's Steam launch options (a backup of localconfig.vdf is in {}).", data.join("steam-hook").display()),
                    Some(Err(e)) => println!("Not yet in Steam's launch options: {e}. Hearth adds it at the next Play when Steam is closed."),
                    None => println!("No Steam install found."),
                }
            }
        }
        "unhook" => {
            let h = sh.ok_or_else(|| anyhow::anyhow!("no Steam install found"))?;
            crate::loaders::set_hook(&h, &data, appid, false)?;
            crate::loaders::set_on(&data, appid, info.loader, &l.game_dir, false)?;
            println!("Hearth's hook removed from the game's Steam launch options.");
        }
        "check" => {
            let (build, game) = tokio::runtime::Runtime::new()?.block_on(crate::loaders::latest(info.loader))?;
            println!("{} says: current build {build} for game version {game}.", info.loader.page);
            println!("Yours: {}", info.status.summary());
            let mine = info.status.version.as_deref().map(hearth_mods::loaders::build_version);
            match mine {
                Some(v) if v == build => println!("Up to date."),
                Some(v) => println!("Yours is {v}; the current build is {build}."),
                None => {}
            }
            let gv = info.status.game_version.as_deref().map(hearth_mods::loaders::short_version);
            if gv.as_deref().is_some_and(|v| !hearth_mods::loaders::same_runtime(&game, v)) {
                println!("Your game ({}) is not the version the current build is for ({game}).", gv.unwrap_or_default());
            }
            if let Some((dom, id)) = info.loader.nexus {
                println!("Download it inside Hearth from Nexus Mods: hearth nexus files {dom} {id}  (or the Mods page)");
            }
        }
        "pick" | "get" => {
            let rt = tokio::runtime::Runtime::new()?;
            let client = crate::nexus::client(&ctx.secrets)?;
            let (domain, mod_id, file_id, label) = rt.block_on(crate::loaders::pick_download(&client, info.loader, info.status.game_version.clone())).map_err(anyhow::Error::msg)?;
            let gv = info.status.game_version.as_deref().map(hearth_mods::loaders::short_version).unwrap_or_else(|| "unknown".into());
            println!("For your game ({gv}): {label} = Nexus {domain} mod {mod_id}, file {file_id}");
            if what == "get" {
                drop(rt);
                crate::nexus_cli::download(ctx, query, mod_id, file_id)?;
            }
        }
        other => anyhow::bail!("unknown loader command {other:?}: status, on, off, check, pick, get, unhook"),
    }
    Ok(())
}

/// `hearth mods <game> me3 [status|install|on|off|profile]`: me3 for
/// FromSoftware games.
pub fn me3(ctx: &mut Context, query: &str, what: &str) -> anyhow::Result<()> {
    let (g, s, l) = open_game(ctx, query)?;
    let appid = crate::nexus_cli::steam_appid(&g).ok_or_else(|| anyhow::anyhow!("me3 works with the Steam copies of its games"))?;
    let game = hearth_mods::me3::for_appid(appid).ok_or_else(|| anyhow::anyhow!("me3 does not support {} (it supports Dark Souls III, Sekiro, Elden Ring, Armored Core VI, Nightreign)", g.title))?;
    let data = ctx.paths.data_dir.clone();
    match what {
        "status" => {
            match crate::me3::installed(&data) {
                Some((tag, exe)) => println!("me3 {tag} installed: {}", exe.display()),
                None => println!("me3 is not installed (hearth mods <game> me3 install)"),
            }
            println!("Play uses it: {}", if crate::me3::is_on(&data, appid) { "yes" } else { "no" });
            println!("Profile: {}", crate::me3::profile_path(&data, appid).display());
        }
        "install" => {
            let tag = tokio::runtime::Runtime::new()?.block_on(crate::me3::install_latest(&data))?;
            println!("me3 {tag} installed (from github.com/garyttierney/me3, MIT/Apache-2.0).");
        }
        "on" | "off" => {
            let on = what == "on";
            crate::me3::set_on(&data, game, &l.game_dir, on)?;
            // Mods move between the game folder (off) and me3's profile (on).
            let mut l2 = l.clone();
            l2.loader_reads_mods = on;
            let n = s.deploy(&l2)?;
            if on {
                let p = crate::me3::write_profile(&data, appid, &s.dir)?;
                println!("me3 on for {}: Play starts it with your enabled mods ({}). Mods are no longer placed in the game folder.", g.title, p.display());
                if let Some(h) = steam_home(ctx) {
                    match crate::loaders::set_hook(&h, &data, appid, true) {
                        Ok(()) => println!("Hearth's hook is in the game's Steam launch options."),
                        Err(e) => println!("Steam launch options: {e}. Hearth adds it at the next Play when Steam is closed."),
                    }
                }
            } else {
                println!("me3 off for {}: Play starts the game; {n} mod files placed in the game folder again.", g.title);
            }
        }
        "profile" => {
            let p = crate::me3::write_profile(&data, appid, &s.dir)?;
            print!("{}", std::fs::read_to_string(&p)?);
        }
        other => anyhow::bail!("unknown me3 command {other:?}: status, install, on, off, profile"),
    }
    Ok(())
}
