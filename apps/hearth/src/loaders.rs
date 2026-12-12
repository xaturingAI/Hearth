//! Script extenders (SKSE64, F4SE, ...) at Play time.
//!
//! Steam starts these games (they use `steam_api`), so Steam has to run the
//! loader instead of the game's exe. Hearth does this with one small hook
//! in the game's Steam launch options:
//!
//! ```text
//! sh '<data>/steam-hook.sh' <appid> %command%
//! ```
//!
//! Steam runs launch options in a Linux shell (Linuxulator); `%command%` is
//! e.g. `.../proton-cachyos/run.sh waitforexitandrun '.../SkyrimSELauncher.exe'`
//! (Steam's console_log). The hook reads `<data>/steam-hook/<appid>`: when
//! Hearth turned the loader on, it swaps the game's exe for the loader;
//! without that file the command runs unchanged. So the launch options are
//! written once (only while Steam is closed: Steam rewrites
//! `localconfig.vdf` on exit), and on/off later never touches Steam.

use hearth_mods::loaders::{self, Loader, Status};
use hearth_steam::launch_options as lo;
use std::path::{Path, PathBuf};

const HOOK: &str = r#"#!/bin/sh
# Hearth's Steam launch hook (written by Hearth). Steam runs it from a
# game's launch options as: sh steam-hook.sh <appid> <game command...>
# When Hearth turned a mod loader on for <appid> (steam-hook/<appid>
# exists), the game's exe in the command is swapped for the loader, e.g.
# SkyrimSELauncher.exe -> skse64_loader.exe. Otherwise nothing changes.
here=$(dirname "$0")
conf="$here/steam-hook/$1"
appid=$1
shift
to=""
froms=""
args=""
if [ -f "$conf" ]; then
    while IFS='=' read -r k v; do
        case "$k" in
            to) to=$v ;;
            from) froms="$froms
$v" ;;
            arg) args="$args
$v" ;;
        esac
    done < "$conf"
fi
if [ -n "$to" ]; then
    swapped=""
    for a do
        shift
        old_ifs=$IFS
        IFS='
'
        hit=""
        for f in $froms; do
            case "$a" in
                */"$f") a=$to; swapped=$f; hit=1 ;;
            esac
        done
        set -- "$@" "$a"
        # The loader's own arguments go right after it (arg= lines).
        if [ -n "$hit" ]; then
            for x in $args; do
                set -- "$@" "$x"
            done
        fi
        IFS=$old_ifs
    done
    echo "$(date '+%F %T') $appid: ${swapped:-no exe matched} -> $to" >> "$here/steam-hook.log"
fi
exec "$@"
"#;

pub fn hook_script(data_dir: &Path) -> PathBuf {
    data_dir.join("steam-hook.sh")
}

fn hook_conf(data_dir: &Path, appid: u32) -> PathBuf {
    data_dir.join("steam-hook").join(appid.to_string())
}

/// What goes into the launch options before `%command%`.
pub fn hook_prefix(data_dir: &Path, appid: u32) -> String {
    format!("sh '{}' {appid}", hook_script(data_dir).display())
}

/// Writes (or refreshes) the hook script.
fn write_hook(data_dir: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(data_dir.join("steam-hook"))?;
    let p = hook_script(data_dir);
    if std::fs::read_to_string(&p).ok().as_deref() != Some(HOOK) {
        std::fs::write(&p, HOOK)?;
    }
    Ok(())
}

/// The loader is turned on for this game.
pub fn is_on(data_dir: &Path, appid: u32) -> bool {
    hook_conf(data_dir, appid).is_file()
}

/// Where the game's Steam launch options stand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hooked {
    Yes,
    No,
    /// Steam has no settings for the game yet, or no account was found.
    Unknown(String),
}

pub fn hooked(steam_home: &Path, data_dir: &Path, appid: u32) -> Hooked {
    let Some(acct) = lo::account_id(steam_home) else { return Hooked::Unknown("no Steam account found in loginusers.vdf".into()) };
    let path = lo::localconfig_path(steam_home, acct);
    let Ok(text) = std::fs::read_to_string(&path) else { return Hooked::Unknown(format!("cannot read {}", path.display())) };
    match lo::get(&text, appid) {
        Ok(Some(v)) if v.contains(&hook_prefix(data_dir, appid)) => Hooked::Yes,
        Ok(Some(_)) => Hooked::No,
        Ok(None) => Hooked::Unknown("Steam has no settings for this game yet: start it once through Steam".into()),
        Err(e) => Hooked::Unknown(e),
    }
}

/// Adds (or with `on == false` removes) the hook in the game's launch
/// options. Steam must be closed. A copy of `localconfig.vdf` is kept in
/// `<data>/steam-hook/localconfig-<account>.vdf.bak` first.
pub fn set_hook(steam_home: &Path, data_dir: &Path, appid: u32, on: bool) -> anyhow::Result<()> {
    if crate::launch::steam_running() {
        anyhow::bail!("Steam is running. Close Steam once so Hearth can change the game's launch options (Steam rewrites them when it exits)");
    }
    let acct = lo::account_id(steam_home).ok_or_else(|| anyhow::anyhow!("no Steam account found in loginusers.vdf"))?;
    let path = lo::localconfig_path(steam_home, acct);
    let text = std::fs::read_to_string(&path)?;
    let current = lo::get(&text, appid).map_err(anyhow::Error::msg)?.unwrap_or_default();
    let prefix = hook_prefix(data_dir, appid);
    let new = if on { lo::with_hook(&current, &prefix) } else { lo::without_hook(&current, &prefix) };
    if new == current {
        return Ok(());
    }
    let out = lo::set(&text, appid, &new).map_err(anyhow::Error::msg)?;
    write_hook(data_dir)?;
    std::fs::copy(&path, data_dir.join("steam-hook").join(format!("localconfig-{acct}.vdf.bak")))?;
    // Same folder, then rename: never a half-written file for Steam.
    let tmp = path.with_extension("vdf.hearth-tmp");
    std::fs::write(&tmp, out)?;
    std::fs::rename(&tmp, &path)?;
    tracing::info!(appid, on, "Steam launch options: {new:?}");
    Ok(())
}

/// Turns the loader on or off for the game (the hook file only).
pub fn set_on(data_dir: &Path, appid: u32, loader: &'static Loader, game_dir: &Path, on: bool) -> anyhow::Result<()> {
    let conf = hook_conf(data_dir, appid);
    if !on {
        let _ = std::fs::remove_file(&conf);
        return Ok(());
    }
    let st = loaders::status(loader, game_dir);
    let path = st.loader_path.ok_or_else(|| anyhow::anyhow!("{} is not installed in {}", loader.loader_exe, game_dir.display()))?;
    write_hook(data_dir)?;
    let mut text = format!("to={}\n", path.display());
    for f in loader.replaces {
        text.push_str(&format!("from={f}\n"));
    }
    std::fs::write(conf, text)?;
    Ok(())
}

/// After a mod was installed and turned on: when it is the game's script
/// extender, Play starts it from now on. `store_dir` is the game's mod
/// store (`<data>/mods/<game>`). Returns a line for the player.
pub fn after_install(store_dir: &Path, layout: &hearth_mods::GameLayout, m: &hearth_mods::Mod) -> Option<String> {
    if !m.game_dir {
        return None;
    }
    let loader = layout.appid.and_then(loaders::for_appid)?;
    let data = store_dir.parent()?.parent()?;
    let st = loaders::status(loader, &layout.game_dir);
    if !st.installed() {
        return None;
    }
    set_on(data, layout.appid?, loader, &layout.game_dir, true).ok()?;
    let warn = if st.matches_game() == Some(false) { format!(" Warning: {}", st.summary()) } else { String::new() };
    Some(format!("Play now starts {}.{warn}", loader.loader_exe))
}

/// Checks before Play with the loader on: installed, matching the game,
/// and the hook in Steam's launch options (added now if Steam is closed).
/// `Ok(Some(note))` = start, telling the player `note`.
pub fn before_play(steam_home: &Path, data_dir: &Path, appid: u32, game_dir: &Path) -> anyhow::Result<Option<String>> {
    let Some(loader) = loaders::for_appid(appid) else { return Ok(None) };
    if !is_on(data_dir, appid) {
        return Ok(None);
    }
    let st = loaders::status(loader, game_dir);
    if !st.installed() {
        anyhow::bail!("{} is on for this game but not installed. Install it on the game's Mods page, or turn it off there.", loader.name);
    }
    if st.matches_game() == Some(false) {
        anyhow::bail!("{} Turn it off on the Mods page to play without it.", st.summary());
    }
    match hooked(steam_home, data_dir, appid) {
        Hooked::Yes => Ok(Some(format!("starting through {}", loader.loader_exe))),
        _ => {
            set_hook(steam_home, data_dir, appid, true)?;
            Ok(Some(format!("added Hearth's launch hook to the game's Steam launch options; starting through {}", loader.loader_exe)))
        }
    }
}

/// Everything about the game's loader, for the UI and CLI.
#[derive(Debug, Clone)]
pub struct Info {
    pub loader: &'static Loader,
    pub status: Status,
    pub on: bool,
    pub hooked: Hooked,
}

pub fn info(steam_home: Option<&Path>, data_dir: &Path, appid: u32, game_dir: &Path) -> Option<Info> {
    let loader = loaders::for_appid(appid)?;
    Some(Info {
        loader,
        status: loaders::status(loader, game_dir),
        on: is_on(data_dir, appid),
        hooked: steam_home.map(|h| hooked(h, data_dir, appid)).unwrap_or(Hooked::Unknown("no Steam install found".into())),
    })
}

async fn page(loader: &Loader) -> anyhow::Result<String> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("Hearth/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(30))
        .build()?
        .get(loader.page)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?)
}

/// Reads the official page for the current build: (build, game version).
pub async fn latest(loader: &Loader) -> anyhow::Result<(String, String)> {
    let html = page(loader).await?;
    loaders::current_build(loader, &html).ok_or_else(|| anyhow::anyhow!("{} does not list a current build in the form Hearth knows", loader.page))
}

/// What to download for the player's game: (Nexus domain, mod id, file
/// id, label). The official page says which build fits the game's
/// version; the loader's Nexus page has that build's Steam file.
pub async fn pick_download(client: &hearth_nexus::api::Client, loader: &'static Loader, game_version: Option<String>) -> Result<(String, u64, u64, String), String> {
    let (domain, mod_id) = loader.nexus.ok_or_else(|| format!("{} is not on Nexus Mods; get it from {}", loader.name, loader.page))?;
    let html = page(loader).await.map_err(|e| format!("could not read {}: {e}", loader.page))?;
    let builds = loaders::builds(loader, &html);
    let (build, for_game) = loaders::build_for_game(&builds, game_version.as_deref()).ok_or_else(|| format!("{} lists no build Hearth can read", loader.page))?;
    let game = client.game_by_domain(domain).await.map_err(|e| e.to_string())?.ok_or_else(|| format!("Nexus Mods has no game {domain}"))?;
    let files: Vec<loaders::NexusFile> = client
        .mod_files(game.id, mod_id)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|f| loaders::NexusFile { file_id: f.file_id, name: f.name, version: f.version.unwrap_or_default(), category: f.category.unwrap_or_default() })
        .collect();
    let f = loaders::pick_nexus_file(&files, &build).ok_or_else(|| format!("build {build} (for game {for_game}) is not among the files on its Nexus page"))?;
    Ok((domain.to_owned(), mod_id, f.file_id, format!("{} {build}", loader.name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Installing an extender archive (as Nexus downloads are) puts it in
    /// the game folder and makes Play start it.
    #[test]
    fn installing_an_extender_turns_it_on() {
        let t = tempfile::tempdir().unwrap();
        let data = t.path().join("data");
        let game = t.path().join("game");
        std::fs::create_dir_all(game.join("Data")).unwrap();
        std::fs::write(game.join("Data/Skyrim.esm"), "base").unwrap();
        let src = t.path().join("src/skse64_2_03_01");
        std::fs::create_dir_all(src.join("Data/Scripts")).unwrap();
        std::fs::write(src.join("skse64_loader.exe"), "MZ").unwrap();
        std::fs::write(src.join("skse64_1_7_104.dll"), "MZ").unwrap();
        std::fs::write(src.join("Data/Scripts/actor.pex"), "x").unwrap();
        let zip = t.path().join("skse64_2_03_01.zip");
        assert!(std::process::Command::new("tar").arg("-a").arg("-cf").arg(&zip).arg("-C").arg(t.path().join("src")).arg("skse64_2_03_01").status().unwrap().success());
        let store = hearth_mods::ModStore::open(data.join("mods/7")).unwrap();
        let layout = hearth_mods::GameLayout::for_game(&game, Some(489830), Some(&t.path().join("pfx")));
        let m = store.install_archive(&zip, None, &layout.target).unwrap();
        // A plain mod changes nothing.
        let plain = hearth_mods::Mod { game_dir: false, ..m.clone() };
        assert_eq!(after_install(&store.dir, &layout, &plain), None);
        store.set_enabled(&m.id, true).unwrap();
        store.deploy(&layout).unwrap();
        assert_eq!(after_install(&store.dir, &layout, &m).as_deref(), Some("Play now starts skse64_loader.exe."));
        assert!(is_on(&data, 489830));
        assert!(std::fs::read_to_string(hook_conf(&data, 489830)).unwrap().starts_with(&format!("to={}", game.join("skse64_loader.exe").display())));
    }

    /// The hook swaps the exe for the loader only when turned on.
    #[test]
    fn hook_script_swaps_the_exe() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        write_hook(d).unwrap();
        let run = |args: &[&str]| -> String {
            let o = std::process::Command::new("sh").arg(hook_script(d)).arg("489830").arg("echo").args(args).output().unwrap();
            String::from_utf8_lossy(&o.stdout).trim().to_owned()
        };
        let cmd = ["/usr/local/proton-cachyos/run.sh", "waitforexitandrun", "/mnt/x/Skyrim Special Edition/SkyrimSELauncher.exe"];
        assert_eq!(run(&cmd), cmd.join(" "));
        std::fs::write(hook_conf(d, 489830), "to=/mnt/x/Skyrim Special Edition/skse64_loader.exe\nfrom=SkyrimSELauncher.exe\nfrom=SkyrimSE.exe\n").unwrap();
        assert_eq!(run(&cmd), "/usr/local/proton-cachyos/run.sh waitforexitandrun /mnt/x/Skyrim Special Edition/skse64_loader.exe");
        // Arguments keep their boundaries (spaces inside one argument).
        let o = std::process::Command::new("sh").arg(hook_script(d)).arg("489830").arg("sh").arg("-c").arg("printf '%s|' \"$@\"").arg("x").arg("a b").arg("/g/SkyrimSE.exe").output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), "a b|/mnt/x/Skyrim Special Edition/skse64_loader.exe|");
        assert!(std::fs::read_to_string(d.join("steam-hook.log")).unwrap().contains("489830: SkyrimSE.exe -> /mnt/x/Skyrim Special Edition/skse64_loader.exe"));
        // A loader with its own arguments (me3): they follow the loader,
        // spaces kept, and the game's own arguments stay after them.
        std::fs::write(hook_conf(d, 374320), "to=/h/me3/bin/me3.exe\nfrom=DarkSoulsIII.exe\narg=launch\narg=--exe-path\narg=Z:\\mnt\\DARK SOULS III\\Game\\DarkSoulsIII.exe\narg=-p\narg=Z:\\h\\ds3.me3\n").unwrap();
        let o = std::process::Command::new("sh").arg(hook_script(d)).arg("374320").arg("sh").arg("-c").arg("printf '%s|' \"$@\"").arg("x").arg("run.sh").arg("/g/Game/DarkSoulsIII.exe").arg("-game-arg").output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), "run.sh|/h/me3/bin/me3.exe|launch|--exe-path|Z:\\mnt\\DARK SOULS III\\Game\\DarkSoulsIII.exe|-p|Z:\\h\\ds3.me3|-game-arg|");
    }
}
