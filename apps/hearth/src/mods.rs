//! Mods for one game in the library: where its mods are kept and which
//! folder they go into (see `hearth-mods`).

use hearth_core::library::GameRow;
use hearth_core::models::ProviderId;
use hearth_core::{Config, Database, Paths};
use hearth_mods::{GameLayout, ModStore};
use std::path::PathBuf;

/// The game's mod store and layout. Steam games: their install folder
/// (Bethesda games: `Data/` + `Plugins.txt` in the Proton prefix). Local
/// entries: the program's folder.
pub fn for_game(db: &mut Database, paths: &Paths, config: &Config, game: &GameRow) -> anyhow::Result<(ModStore, GameLayout)> {
    let store = ModStore::open(paths.data_dir.join("mods").join(game.id.to_string()))?;
    let layout = match game.provider {
        ProviderId::Steam => {
            let i = game.install.as_ref().filter(|i| !i.offline).ok_or_else(|| anyhow::anyhow!("{} is not installed on a mounted drive", game.title))?;
            let pfx = crate::tricks::for_game(db, paths, config, game).ok().map(|w| w.pfx);
            let mut l = GameLayout::for_game(&i.path, game.provider_game_id.parse().ok(), pfx.as_deref());
            // me3 reads this game's mods from Hearth's folders.
            l.loader_reads_mods = game.provider_game_id.parse().is_ok_and(|a| crate::me3::is_on(&paths.data_dir, a));
            l
        }
        ProviderId::Local => {
            let target = game.target.clone().ok_or_else(|| anyhow::anyhow!("this entry has nothing to start"))?;
            let cfg = db.launch_config(game.id)?;
            // OpenMW (games/openmw): its openmw.cfg decides data folders
            // and load order.
            let program = PathBuf::from(&target).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            if program.starts_with("openmw") {
                let cfg_file = hearth_mods::openmw::config_path();
                if !cfg_file.is_file() {
                    anyhow::bail!("{} does not exist yet: start OpenMW's launcher once and pick Morrowind's Data Files", cfg_file.display());
                }
                GameLayout::openmw(&cfg_file)
            } else if let Some(mut appid) = hearth_mods::loadorder::appid_for_exe(&program) {
                // A Bethesda game installed outside Steam (GOG, Epic, by
                // hand): its folder is next to the exe, Plugins.txt is in
                // the entry's Wine prefix.
                let dir = PathBuf::from(&target).parent().map(PathBuf::from).ok_or_else(|| anyhow::anyhow!("no game folder"))?;
                // Enderal uses Skyrim's executables (libloadorder: it has
                // "Enderal Launcher.exe"); it has its own masterlist.
                if dir.join("Enderal Launcher.exe").exists() {
                    appid = match appid {
                        489830 => 976620,
                        72850 => 933480,
                        a => a,
                    };
                }
                let pfx = crate::tricks::for_game(db, paths, config, game).ok().map(|w| w.pfx);
                GameLayout::for_game(&dir, Some(appid), pfx.as_deref())
            } else {
                let dir = cfg.working_dir.clone().or_else(|| PathBuf::from(&target).parent().map(PathBuf::from)).ok_or_else(|| anyhow::anyhow!("no game folder"))?;
                GameLayout::for_game(&dir, None, None)
            }
        }
        other => anyhow::bail!("{other} games come in a later phase"),
    };
    if !layout.game_dir.is_dir() {
        anyhow::bail!("{} does not exist", layout.game_dir.display());
    }
    Ok((store, layout))
}

/// Folders searched for mod archives: `~/Downloads` and the game's
/// `<mods>/downloads/` (where Nexus downloads will land).
pub fn download_dirs(paths: &Paths, game_id: i64) -> Vec<PathBuf> {
    let mut v = vec![paths.data_dir.join("mods").join(game_id.to_string()).join("downloads")];
    if let Some(h) = std::env::var_os("HOME") {
        v.push(PathBuf::from(h).join("Downloads"));
    }
    v
}
