//! me3 for FromSoftware games (see `hearth_mods::me3` for the facts).
//!
//! - Installed once per user from its GitHub release (`me3-windows-amd64.zip`)
//!   into `<data>/tools/me3/<tag>/`; `<data>/tools/me3/current` names the
//!   version in use.
//! - Turned on per game: the Steam hook (see `crate::loaders`) swaps the
//!   game's exe for `me3.exe launch --exe-path <game exe> -p <profile>`.
//! - The profile `<data>/me3/<appid>/hearth.me3` is written from the
//!   game's enabled Hearth mods before every Play, and mods are then not
//!   linked into the game (`GameLayout::loader_reads_mods`).

use hearth_mods::me3::{self, Me3Game};
use std::path::{Path, PathBuf};

fn tools(data: &Path) -> PathBuf {
    data.join("tools/me3")
}

/// The installed me3: (version tag, path of me3.exe).
pub fn installed(data: &Path) -> Option<(String, PathBuf)> {
    let tag = std::fs::read_to_string(tools(data).join("current")).ok()?.trim().to_owned();
    let exe = tools(data).join(&tag).join("bin/me3.exe");
    exe.is_file().then_some((tag, exe))
}

pub fn profile_path(data: &Path, appid: u32) -> PathBuf {
    data.join("me3").join(appid.to_string()).join("hearth.me3")
}

/// me3 is on for the game (its hook file points at me3.exe).
pub fn is_on(data: &Path, appid: u32) -> bool {
    me3::for_appid(appid).is_some() && crate::loaders::is_on(data, appid)
}

fn client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder().user_agent(concat!("Hearth/", env!("CARGO_PKG_VERSION"))).connect_timeout(std::time::Duration::from_secs(30)).build()?)
}

/// The latest release: (tag, download URL of the Windows zip).
pub async fn latest() -> anyhow::Result<(String, String)> {
    let v: serde_json::Value = client()?.get(me3::RELEASES_API).header("Accept", "application/vnd.github+json").send().await?.error_for_status()?.json().await?;
    let tag = v["tag_name"].as_str().ok_or_else(|| anyhow::anyhow!("GitHub gave no release tag"))?.to_owned();
    let url = v["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|a| a["name"].as_str() == Some(me3::RELEASE_ASSET))
        .and_then(|a| a["browser_download_url"].as_str())
        .ok_or_else(|| anyhow::anyhow!("release {tag} has no {}", me3::RELEASE_ASSET))?
        .to_owned();
    Ok((tag, url))
}

/// Downloads and unpacks the latest me3; returns its tag.
pub async fn install_latest(data: &Path) -> anyhow::Result<String> {
    install_latest_with(data, &mut |_, _| {}).await
}

/// Same, telling `progress` (bytes so far, bytes in all) as it goes.
pub async fn install_latest_with(data: &Path, progress: &mut (dyn FnMut(u64, Option<u64>) + Send)) -> anyhow::Result<String> {
    use std::io::Write;
    let (tag, url) = latest().await?;
    let dir = tools(data);
    std::fs::create_dir_all(&dir)?;
    let zip = dir.join(format!("{tag}.zip.part"));
    let mut resp = client()?.get(&url).send().await?.error_for_status()?;
    let total = resp.content_length();
    let mut f = std::fs::File::create(&zip)?;
    let mut done = 0u64;
    while let Some(chunk) = resp.chunk().await? {
        f.write_all(&chunk)?;
        done += chunk.len() as u64;
        progress(done, total);
    }
    drop(f);
    let out = dir.join(format!("{tag}.new"));
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out)?;
    let st = std::process::Command::new("tar").arg("-xf").arg(&zip).arg("-C").arg(&out).status()?;
    let _ = std::fs::remove_file(&zip);
    if !st.success() || !out.join("bin/me3.exe").is_file() {
        let _ = std::fs::remove_dir_all(&out);
        anyhow::bail!("the {} of {tag} did not unpack to bin/me3.exe", me3::RELEASE_ASSET);
    }
    let fin = dir.join(&tag);
    let _ = std::fs::remove_dir_all(&fin);
    std::fs::rename(&out, &fin)?;
    std::fs::write(dir.join("current"), &tag)?;
    Ok(tag)
}

/// Writes the game's profile from its enabled Hearth mods.
pub fn write_profile(data: &Path, appid: u32, store_dir: &Path) -> anyhow::Result<PathBuf> {
    let game = me3::for_appid(appid).ok_or_else(|| anyhow::anyhow!("me3 does not support this game"))?;
    let store = hearth_mods::ModStore::open(store_dir.to_path_buf())?;
    let roots: Vec<(String, PathBuf)> = store.mods().into_iter().filter(|m| m.enabled && !m.game_dir).map(|m| (m.id.clone(), store_dir.join("staging").join(&m.id).join(&m.root))).collect();
    let mods: Vec<me3::ProfileMod> = roots.iter().map(|(id, root)| me3::ProfileMod { id, root }).collect();
    let text = me3::profile(game, &mods);
    let p = profile_path(data, appid);
    std::fs::create_dir_all(p.parent().unwrap_or(data))?;
    std::fs::write(&p, text)?;
    Ok(p)
}

/// Turns me3 on/off for the game (the hook file).
pub fn set_on(data: &Path, game: &Me3Game, game_dir: &Path, on: bool) -> anyhow::Result<()> {
    let conf = data.join("steam-hook").join(game.appid.to_string());
    if !on {
        let _ = std::fs::remove_file(conf);
        return Ok(());
    }
    let (_, exe) = installed(data).ok_or_else(|| anyhow::anyhow!("me3 is not installed yet"))?;
    std::fs::create_dir_all(data.join("steam-hook"))?;
    let game_exe = game_dir.join(game.exe);
    let exe_name = Path::new(game.exe).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut text = format!("to={}\nfrom={exe_name}\n", exe.display());
    for a in ["launch".to_owned(), "--exe-path".into(), me3::wine_path(&game_exe), "-p".into(), me3::wine_path(&profile_path(data, game.appid))] {
        text.push_str(&format!("arg={a}\n"));
    }
    std::fs::write(conf, text)?;
    Ok(())
}

/// Before Play with me3 on: me3 installed, the profile written, and the
/// hook in Steam's launch options.
pub fn before_play(steam_home: &Path, data: &Path, appid: u32, game_dir: &Path, store_dir: &Path) -> anyhow::Result<String> {
    let game = me3::for_appid(appid).ok_or_else(|| anyhow::anyhow!("me3 does not support this game"))?;
    if installed(data).is_none() {
        anyhow::bail!("me3 is on for this game but not installed: install it on the game's Mods page, or turn it off there");
    }
    // Refresh the hook file (me3 may have been updated since).
    set_on(data, game, game_dir, true)?;
    write_profile(data, appid, store_dir)?;
    if crate::loaders::hooked(steam_home, data, appid) != crate::loaders::Hooked::Yes {
        crate::loaders::set_hook(steam_home, data, appid, true)?;
    }
    Ok("starting through me3 (official servers stay off, me3's default)".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hook_file_and_profile() {
        let t = tempfile::tempdir().unwrap();
        let data = t.path().join("data");
        let game_dir = t.path().join("DARK SOULS III");
        let g = me3::for_appid(374320).unwrap();
        assert!(set_on(&data, g, &game_dir, true).is_err());
        std::fs::create_dir_all(tools(&data).join("v0.13.0/bin")).unwrap();
        std::fs::write(tools(&data).join("v0.13.0/bin/me3.exe"), "MZ").unwrap();
        std::fs::write(tools(&data).join("current"), "v0.13.0").unwrap();
        set_on(&data, g, &game_dir, true).unwrap();
        assert!(is_on(&data, 374320));
        let conf = std::fs::read_to_string(data.join("steam-hook/374320")).unwrap();
        assert!(conf.starts_with(&format!("to={}\nfrom=DarkSoulsIII.exe\narg=launch\narg=--exe-path\narg=Z:", tools(&data).join("v0.13.0/bin/me3.exe").display())), "{conf}");
        assert!(conf.contains("\\DARK SOULS III\\Game\\DarkSoulsIII.exe\narg=-p\narg=Z:"));
        // Profile from the enabled mods only.
        let store_dir = data.join("mods/96");
        let store = hearth_mods::ModStore::open(store_dir.clone()).unwrap();
        let src = t.path().join("Cool Mod/mod/parts");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("a.dcx"), "x").unwrap();
        let zip = t.path().join("Cool Mod.zip");
        assert!(std::process::Command::new("tar").arg("-a").arg("-cf").arg(&zip).arg("-C").arg(t.path()).arg("Cool Mod").status().unwrap().success());
        let m = store.install_archive(&zip, None, &game_dir).unwrap();
        let p = write_profile(&data, 374320, &store_dir).unwrap();
        assert!(!std::fs::read_to_string(&p).unwrap().contains("[[packages]]"));
        store.set_enabled(&m.id, true).unwrap();
        assert_eq!(m.root, "Cool Mod");
        write_profile(&data, 374320, &store_dir).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("[[packages]]") && text.contains("\\mod'"), "{text}");
        set_on(&data, g, &game_dir, false).unwrap();
        assert!(!is_on(&data, 374320));
    }
}
