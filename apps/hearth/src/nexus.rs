//! Nexus Mods in Hearth (non-UI part): the API key, the user's browser,
//! the nxm:// link handler, handing links to a running Hearth, mapping
//! Nexus games to library games, and the download → install job.

use hearth_core::Paths;
use hearth_core::library::GameRow;
use hearth_nexus::{Client, NexusError, NxmLink};
use hearth_secrets::SecretStore;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Secret store key for the user's Nexus API key (never logged).
const KEY: &str = "nexus:api-key";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const HANDLER_DESKTOP: &str = "hearth-nxm.desktop";

pub fn api_key(secrets: &Arc<dyn SecretStore>) -> Option<String> {
    secrets.get(KEY).ok().flatten().map(|r| r.expose().clone()).filter(|k| !k.trim().is_empty())
}

pub fn save_key(secrets: &Arc<dyn SecretStore>, key: &str) -> anyhow::Result<()> {
    Ok(secrets.set(KEY, key.trim())?)
}

pub fn forget_key(secrets: &Arc<dyn SecretStore>) -> anyhow::Result<()> {
    Ok(secrets.delete(KEY)?)
}

pub fn client(secrets: &Arc<dyn SecretStore>) -> Result<Client, NexusError> {
    Client::new(VERSION, api_key(secrets))
}

/// The user's default browser: (desktop file id, display name), from
/// `xdg-settings get default-web-browser` and the desktop file's `Name=`.
pub fn default_browser() -> Option<(String, String)> {
    let out = std::process::Command::new("xdg-settings").args(["get", "default-web-browser"]).output().ok()?;
    let id = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if id.is_empty() {
        return None;
    }
    let name = application_dirs()
        .into_iter()
        .map(|d| d.join(&id))
        .find_map(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| desktop_name(&t))
        .unwrap_or_else(|| id.trim_end_matches(".desktop").to_owned());
    Some((id, name))
}

/// `Name=` of the `[Desktop Entry]` group.
fn desktop_name(text: &str) -> Option<String> {
    let mut in_entry = false;
    for l in text.lines() {
        let l = l.trim();
        if l.starts_with('[') {
            in_entry = l == "[Desktop Entry]";
        } else if in_entry && let Some(n) = l.strip_prefix("Name=") {
            return Some(n.trim().to_owned());
        }
    }
    None
}

/// Where desktop files live (XDG base dirs, per the desktop entry spec).
fn application_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let data_home = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"));
    let dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    std::iter::once(data_home).chain(dirs.split(':').filter(|d| !d.is_empty()).map(PathBuf::from)).map(|d| d.join("applications")).collect()
}

/// Opens a web page in the user's browser.
pub fn open_url(url: &str) -> std::io::Result<()> {
    std::process::Command::new("xdg-open").arg(url).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().map(|_| ())
}

/// Is Hearth the handler for nxm:// links (the website's "Mod Manager
/// Download" buttons)?
pub fn handler_registered() -> bool {
    std::process::Command::new("xdg-mime")
        .args(["query", "default", "x-scheme-handler/nxm"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == HANDLER_DESKTOP)
}

/// Makes Hearth the nxm:// handler: a hidden desktop file running
/// `hearth --nxm %u`, set as default with `xdg-mime` (user-level only).
pub fn register_handler() -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let dir = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share")).join("applications");
    std::fs::create_dir_all(&dir)?;
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=Hearth (Nexus Mods downloads)\nExec=\"{}\" --nxm %u\nNoDisplay=true\nTerminal=false\nMimeType=x-scheme-handler/nxm;\n",
        exe.display()
    );
    std::fs::write(dir.join(HANDLER_DESKTOP), text)?;
    let st = std::process::Command::new("xdg-mime").args(["default", HANDLER_DESKTOP, "x-scheme-handler/nxm"]).status()?;
    if !st.success() {
        anyhow::bail!("xdg-mime could not set Hearth as the nxm handler");
    }
    let _ = std::process::Command::new("update-desktop-database").arg(&dir).status();
    Ok(())
}

/// Socket a running Hearth window listens on for nxm links.
pub fn socket_path(paths: &Paths) -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(d) => PathBuf::from(d).join("hearth.sock"),
        None => paths.cache_dir.join("hearth.sock"),
    }
}

/// Hands `link` to a running Hearth. False when none listens.
pub fn send_to_running(paths: &Paths, link: &str) -> bool {
    use std::io::Write;
    match std::os::unix::net::UnixStream::connect(socket_path(paths)) {
        Ok(mut s) => s.write_all(format!("{}\n", link.trim()).as_bytes()).is_ok(),
        Err(_) => false,
    }
}

/// Nexus domain cache per library game id (`<data>/nexus-games.json`).
fn cache_file(paths: &Paths) -> PathBuf {
    paths.data_dir.join("nexus-games.json")
}

fn read_cache(paths: &Paths) -> std::collections::BTreeMap<i64, (u64, String)> {
    std::fs::read(cache_file(paths)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Steam appid → Nexus domain for big modding games whose Steam title
/// differs from Nexus' name ("The Elder Scrolls V: Skyrim Special Edition"
/// vs "Skyrim Special Edition"). Domains as used on nexusmods.com.
const STEAM_DOMAINS: &[(u32, &str)] = &[
    (489830, "skyrimspecialedition"),
    (72850, "skyrim"),
    (377160, "fallout4"),
    (22380, "newvegas"),
    (22300, "fallout3"),
    (22330, "oblivion"),
    (1716740, "starfield"),
    (1091500, "cyberpunk2077"),
    (1086940, "baldursgate3"),
    (292030, "witcher3"),
    (374320, "darksouls3"),
    (1245620, "eldenring"),
    (413150, "stardewvalley"),
];

/// The Nexus game (numeric id, domain) for a library game: known Steam
/// games by appid, others by title; cached so it is asked once.
pub async fn game_for(paths: &Paths, client: &Client, game_id: i64, title: &str, steam_appid: Option<u32>) -> Result<(u64, String), String> {
    if let Some(v) = read_cache(paths).get(&game_id) {
        return Ok(v.clone());
    }
    let known = steam_appid.and_then(|a| STEAM_DOMAINS.iter().find(|(id, _)| *id == a)).map(|(_, d)| *d);
    let g = match known {
        Some(d) => client.game_by_domain(d).await.map_err(|e| e.to_string())?,
        None => client.find_game(title).await.map_err(|e| e.to_string())?,
    }
    .ok_or_else(|| format!("{title} is not on Nexus Mods"))?;
    let mut c = read_cache(paths);
    c.insert(game_id, (g.id, g.domain_name.clone()));
    let _ = std::fs::write(cache_file(paths), serde_json::to_vec(&c).unwrap_or_default());
    Ok((g.id, g.domain_name))
}

/// The library game an nxm link is for: the cache, else Nexus' name for the
/// domain matched against installed titles.
pub async fn library_game_for_domain(paths: &Paths, client: &Client, domain: &str, games: &[GameRow]) -> Result<i64, String> {
    if let Some((id, _)) = read_cache(paths).into_iter().find(|(_, (_, d))| d == domain) {
        return Ok(id);
    }
    if let Some((appid, _)) = STEAM_DOMAINS.iter().find(|(_, d)| *d == domain)
        && let Some(g) = games.iter().find(|g| g.installed_here() && g.provider_game_id == appid.to_string())
    {
        return Ok(g.id);
    }
    let g = client.game_by_domain(domain).await.map_err(|e| e.to_string())?.ok_or_else(|| format!("unknown Nexus game {domain}"))?;
    let norm = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let lib = games
        .iter()
        .filter(|x| x.installed_here())
        .find(|x| norm(&x.title) == norm(&g.name))
        .ok_or_else(|| format!("{} is not installed in your Hearth library", g.name))?;
    let mut c = read_cache(paths);
    c.insert(lib.id, (g.id, g.domain_name));
    let _ = std::fs::write(cache_file(paths), serde_json::to_vec(&c).unwrap_or_default());
    Ok(lib.id)
}

/// Downloads a Nexus file into `<mods>/<game>/downloads/`. `key`/`expires`
/// come from an nxm link (free accounts); premium accounts pass None.
#[allow(clippy::too_many_arguments)] // one call site per caller; a struct would only rename them
pub async fn download_file(
    client: &Client,
    domain: &str,
    mod_id: u64,
    file_id: u64,
    key: Option<&str>,
    expires: Option<u64>,
    downloads: &Path,
    progress: &mut (dyn FnMut(u64, Option<u64>) + Send),
) -> Result<PathBuf, String> {
    let (links, _) = client.download_links(domain, mod_id, file_id, key, expires).await.map_err(|e| e.to_string())?;
    let url = links.into_iter().next().ok_or("Nexus Mods gave no download link")?;
    // File name from the link's path (`.../<archive name>?...`).
    let path = url.split(['?', '#']).next().unwrap_or("");
    let name = path
        .rsplit('/')
        .next()
        .map(percent_decode)
        .filter(|n| !n.is_empty() && !n.contains('/'))
        .unwrap_or_else(|| format!("{mod_id}-{file_id}.zip"));
    std::fs::create_dir_all(downloads).map_err(|e| e.to_string())?;
    let to = downloads.join(name);
    client.download(&url, &to, progress).await.map_err(|e| e.to_string())?;
    Ok(to)
}

/// Downloads a collection's archive into `dir` and reads its
/// `collection.json` (installer choices, phases, plugin order).
pub async fn collection_manifest(client: &Client, c: &hearth_nexus::api::Collection, dir: &Path) -> Result<hearth_mods::collection::Manifest, String> {
    let link = c.download_link.as_deref().ok_or("Nexus Mods gave no link to the collection's instructions")?;
    let url = client.collection_archive_links(link).await.map_err(|e| e.to_string())?.into_iter().next().ok_or("Nexus Mods gave no download link for the collection")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let archive = dir.join(format!("{}-r{}.7z", hearth_mods::slug(&c.slug), c.revision));
    client.download(&url, &archive, &mut |_, _| {}).await.map_err(|e| e.to_string())?;
    let out = dir.join(format!("{}-r{}", hearth_mods::slug(&c.slug), c.revision));
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    // Only collection.json is needed; bsdtar extracts just that member.
    let st = std::process::Command::new("tar").arg("-xf").arg(&archive).arg("-C").arg(&out).arg("collection.json").output().map_err(|e| e.to_string())?;
    if !st.status.success() {
        return Err(format!("unpacking the collection: {}", String::from_utf8_lossy(&st.stderr).trim()));
    }
    let bytes = std::fs::read(out.join("collection.json")).map_err(|e| format!("collection.json: {e}"))?;
    hearth_mods::collection::Manifest::parse(&bytes)
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or(""), 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parses a link given on the command line (`hearth --nxm <url>`).
pub fn parse(link: &str) -> Result<NxmLink, String> {
    NxmLink::parse(link)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_names_and_decoding() {
        assert_eq!(desktop_name("[Desktop Entry]\nType=Application\nName=Firefox\n[Desktop Action new]\nName=New Window\n").as_deref(), Some("Firefox"));
        assert_eq!(desktop_name("[Other]\nName=x\n"), None);
        assert_eq!(percent_decode("SkyUI%205.2SE.7z"), "SkyUI 5.2SE.7z");
        assert_eq!(percent_decode("a%2"), "a%2");
    }
}
