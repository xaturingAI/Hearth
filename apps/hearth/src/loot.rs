//! LOOT masterlists for Hearth's load order sort: downloaded from
//! github.com/loot/<game> (CC0-1.0, see `hearth_mods::loot`), cached in
//! `~/.cache/hearth/loot/<repo>/`, refreshed at most once a day, and used
//! from the cache when offline. Parsed only while sorting.

use hearth_core::Paths;
use hearth_mods::loot::{self, masterlist::Metadata};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const MAX_AGE: Duration = Duration::from_secs(24 * 3600);

/// The masterlist repository for a game, if LOOT has one (OpenMW uses
/// Morrowind's).
pub fn repo_for(appid: Option<u32>, layout: &hearth_mods::GameLayout) -> Option<&'static str> {
    if layout.method == Some(hearth_mods::loadorder::Method::OpenMw) {
        return Some(loot::MASTERLIST_OPENMW);
    }
    let a = appid.or(layout.appid)?;
    loot::MASTERLISTS.iter().find(|m| m.0 == a).map(|m| m.1)
}

fn fresh(p: &Path) -> bool {
    std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|age| age < MAX_AGE)
}

async fn fetch(client: &reqwest::Client, url: &str, to: &Path) -> Result<(), String> {
    let r = client.get(url).send().await.and_then(|r| r.error_for_status()).map_err(|e| error_chain(&e.without_url()))?;
    let body = r.bytes().await.map_err(|e| e.to_string())?;
    let tmp = to.with_extension("part");
    std::fs::write(&tmp, &body).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, to).map_err(|e| e.to_string())
}

/// An error with its causes ("error sending request: tcp connect error:
/// Connection refused"), so the user sees why a download failed.
fn error_chain(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut cur = e.source();
    while let Some(c) = cur {
        let t = c.to_string();
        if !s.contains(&t) {
            s.push_str(": ");
            s.push_str(&t);
        }
        cur = c.source();
    }
    s
}

/// Where a file comes from: a web address (cached) or a local file.
fn is_web(src: &str) -> bool {
    src.starts_with("https://") || src.starts_with("http://")
}

/// One source: local files are used as they are; web addresses are cached
/// in `cache`, downloaded when older than a day, when the address changed
/// (`<cache>.source` remembers it) or when `force` is set.
async fn source(client: &reqwest::Client, src: &str, cache: &Path, force: bool) -> Result<(PathBuf, Option<String>), String> {
    if !is_web(src) {
        let p = PathBuf::from(src);
        return if p.is_file() { Ok((p, None)) } else { Err(format!("{src} does not exist")) };
    }
    let mark = cache.with_extension("source");
    let same = std::fs::read_to_string(&mark).is_ok_and(|s| s.trim() == src);
    if force || !same || !fresh(cache) {
        match fetch(client, src, cache).await {
            Ok(()) => {
                let _ = std::fs::write(&mark, src);
            }
            // The saved copy is fine to use when it came from this address
            // (copies saved before addresses were recorded count too).
            Err(e) if cache.exists() && (same || !mark.exists()) => {
                return Ok((cache.to_path_buf(), Some(format!("Could not update the masterlist ({e}). Sorted with the saved copy; press \"Update masterlist\" to try again."))));
            }
            Err(e) => return Err(format!("could not download {src}: {e}")),
        }
    }
    Ok((cache.to_path_buf(), None))
}

/// The masterlist and prelude for `repo`: LOOT's (default) or the ones set
/// in `[loot]` of the config. Returns their paths and a note when a saved
/// copy had to be used.
pub async fn files(paths: &Paths, repo: &str, force: bool, cfg: &hearth_core::config::LootConfig) -> Result<(PathBuf, PathBuf, Option<String>), String> {
    let dir = paths.cache_dir.join("loot").join(repo);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let client = reqwest::Client::builder()
        .user_agent(concat!("hearth/", env!("CARGO_PKG_VERSION"), " (BSD game launcher)"))
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|e| e.to_string())?;
    let ml_src = cfg.masterlists.get(repo).filter(|s| !s.trim().is_empty()).cloned().unwrap_or_else(|| loot::masterlist_url(repo));
    let pre_src = Some(cfg.prelude.clone()).filter(|s| !s.trim().is_empty()).unwrap_or_else(loot::prelude_url);
    let (ml, n1) = source(&client, ml_src.trim(), &dir.join("masterlist.yaml"), force).await?;
    let (pre, n2) = source(&client, pre_src.trim(), &dir.join("prelude.yaml"), force).await?;
    Ok((ml, pre, n1.or(n2)))
}

/// Where the masterlist of `repo` comes from, for the UI.
pub fn source_of(repo: &str, cfg: &hearth_core::config::LootConfig) -> String {
    match cfg.masterlists.get(repo).filter(|s| !s.trim().is_empty()) {
        Some(s) if is_web(s) => format!("your web address {s}"),
        Some(s) => format!("your file {s}"),
        None => format!("LOOT's ({})", loot::masterlist_url(repo)),
    }
}

/// "LOOT skyrimse masterlist, downloaded 3 h ago".
pub fn status(repo: &str, ml: &Path, cfg: &hearth_core::config::LootConfig) -> String {
    if cfg.masterlists.get(repo).is_some_and(|s| !s.trim().is_empty() && !is_web(s)) {
        return format!("{repo} masterlist from {}", source_of(repo, cfg));
    }
    let age = std::fs::metadata(ml).and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok()).map(|d| d.as_secs());
    let when = match age {
        Some(s) if s < 120 => "just now".to_owned(),
        Some(s) if s < 7200 => format!("{} min ago", s / 60),
        Some(s) if s < 172_800 => format!("{} h ago", s / 3600),
        Some(s) => format!("{} days ago", s / 86400),
        None => "not yet".to_owned(),
    };
    match cfg.masterlists.get(repo).filter(|s| !s.trim().is_empty()) {
        Some(src) => format!("{repo} masterlist from {src}, downloaded {when}"),
        None => format!("LOOT {repo} masterlist ({}), downloaded {when}", loot::BRANCH),
    }
}

/// Parses the cached files (blocking: a few hundred ms).
pub fn parse(ml: &Path, pre: &Path) -> Result<Metadata, String> {
    let text = std::fs::read_to_string(ml).map_err(|e| e.to_string())?;
    let prelude = std::fs::read_to_string(pre).ok();
    Metadata::parse(&text, prelude.as_deref())
}

/// One line per note, for the CLI and the UI.
pub fn note_line(n: &loot::Note) -> String {
    let lv = match n.level {
        loot::masterlist::Level::Error => "error",
        loot::masterlist::Level::Warn => "warning",
        loot::masterlist::Level::Say => "note",
    };
    match &n.plugin {
        Some(p) if !n.text.contains(p.as_str()) => format!("{lv}: {p}: {}", n.text),
        _ => format!("{lv}: {}", n.text),
    }
}

/// Short summary of a sort; `applied` = the order was written.
pub fn summary(r: &loot::Report, applied: bool) -> String {
    use loot::masterlist::Level;
    if let Some(c) = &r.cycle {
        return format!("Not sorted: {c}");
    }
    let mut s = match (r.moved, applied) {
        (0, _) => "Load order is already sorted".to_owned(),
        (n, true) => format!("Load order sorted: {n} plugins moved"),
        (n, false) => format!("Sorted order ready: {n} plugins would move (Apply writes it)"),
    };
    let (e, w) = (r.count(Level::Error), r.count(Level::Warn));
    if e + w > 0 {
        s.push_str(&format!(" · {e} errors, {w} warnings"));
    }
    s
}
