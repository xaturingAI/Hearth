//! One library sync: owned Steam games + store art names, the local Steam
//! install scan, then artwork downloads. Used by `hearth library sync` and
//! by the window (which runs it on Hearth's async runtime).
//!
//! The sync opens its own database connection (SQLite WAL allows a reader
//! in the window while this writes).

use hearth_art::{ArtCache, Outcome};
use hearth_core::library::{ArtJob, StoreGame};
use hearth_core::models::{ArtSlot, AuthState, Category, ProviderId};
use hearth_core::{Config, Database, Paths};
use hearth_secrets::SecretStore;
use hearth_steam::{SteamAuth, library, local};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

/// Days before a missing art URL is tried again.
const MISS_DAYS: i64 = 7;

/// Art fetched during a sync; the rest comes when a game page opens.
pub const SYNC_SLOTS: &[ArtSlot] = &[ArtSlot::Capsule, ArtSlot::Icon];

#[derive(Debug, Clone)]
pub enum Progress {
    Step(String),
    Art { done: usize, total: usize },
}

#[derive(Debug, Clone, Default)]
pub struct Report {
    pub owned: Option<usize>,
    /// Epic games and apps listed (None: not signed in to Epic).
    pub epic: Option<usize>,
    /// The Epic sign-in ended during this sync (sign in again).
    pub epic_signed_out: bool,
    pub installed: usize,
    pub offline: usize,
    pub art: ArtReport,
    /// Things that went wrong but did not stop the sync.
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ArtReport {
    pub fetched: usize,
    pub missing: usize,
    pub failed: usize,
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.owned {
            Some(n) => write!(f, "{n} owned on Steam")?,
            None => write!(f, "Steam library skipped (not signed in)")?,
        }
        if let Some(n) = self.epic {
            write!(f, ", {n} on Epic")?;
        }
        write!(f, ", {} installed", self.installed)?;
        if self.offline > 0 {
            write!(f, " (+{} on drives not mounted)", self.offline)?;
        }
        write!(f, "; art: {} downloaded", self.art.fetched)?;
        if self.art.missing > 0 {
            write!(f, ", {} not on the CDN", self.art.missing)?;
        }
        if self.art.failed > 0 {
            write!(f, ", {} failed (retried next sync)", self.art.failed)?;
        }
        Ok(())
    }
}

pub struct SyncInput {
    pub paths: Paths,
    pub config: Config,
    pub secrets: Arc<dyn SecretStore>,
}

pub async fn run(input: SyncInput, progress: UnboundedSender<Progress>) -> anyhow::Result<Report> {
    let SyncInput { paths, config, secrets } = input;
    let mut db = Database::open(&paths.database_file())?;
    let mut report = Report::default();
    let step = |s: &str| {
        let _ = progress.send(Progress::Step(s.to_owned()));
    };

    // 1. Owned games and their store art names.
    let account = db
        .accounts(ProviderId::Steam)?
        .into_iter()
        .find(|a| a.state == AuthState::SignedIn)
        .and_then(|a| a.display_name);
    let mut steam_conn = None;
    if let Some(account) = account {
        step("Getting your Steam library…");
        match fetch_steam(&secrets, &account).await {
            Ok((conn, entries)) => {
                steam_conn = Some(conn);
                let games: Vec<StoreGame> = entries
                    .iter()
                    .map(|e| StoreGame {
                        provider_game_id: e.game.appid.to_string(),
                        title: e.game.name.clone(),
                        sort_title: e.game.sort_as.clone(),
                        category: if local::is_steam_tool(e.game.appid, &e.game.name) { Category::Tool } else { Category::Game },
                        playtime_minutes: Some(e.game.playtime_minutes),
                        last_played: e.game.last_played,
                        tag: None,
                    })
                    .collect();
                db.sync_owned(ProviderId::Steam, &games)?;
                let mut art = Vec::new();
                for e in &entries {
                    let id = e.game.appid.to_string();
                    for (slot, url) in [
                        (ArtSlot::Capsule, &e.art.capsule),
                        (ArtSlot::Hero, &e.art.hero),
                        (ArtSlot::Logo, &e.art.logo),
                        (ArtSlot::Header, &e.art.header),
                        (ArtSlot::Icon, &e.art.icon),
                    ] {
                        if let Some(u) = url {
                            art.push((id.clone(), slot, u.clone()));
                        }
                    }
                }
                report.owned = Some(entries.len());
                // Store art for games found only on disk is added below.
                db.set_store_art(ProviderId::Steam, &art)?;
            }
            Err(e) => report.warnings.push(format!("Steam library: {e}")),
        }
    }

    // 1b. Owned Epic games (their art is fetched with the rest below).
    if crate::epic::account(&db).is_some_and(|a| a.state == AuthState::SignedIn) {
        step("Getting your Epic Games library…");
        match crate::epic::sync_library(&mut db, &secrets).await {
            Ok(r) => {
                report.epic = Some(r.listed);
                if r.catalog_failed > 0 {
                    report.warnings.push(format!("Epic: {} games without details yet (tried again next sync)", r.catalog_failed));
                }
            }
            Err(e) if e.is_signed_out() => {
                if let Some(a) = crate::epic::account(&db) {
                    db.upsert_account(&hearth_core::db::AccountRow { state: AuthState::Expired, ..a })?;
                }
                report.epic_signed_out = true;
                report.warnings.push("Epic: your sign-in has ended; sign in again on Accounts".into());
            }
            Err(e) => report.warnings.push(format!("Epic library: {e}")),
        }
    }

    // 2. Installed games on every drive.
    step("Looking for installed games…");
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    match local::find_steam_home(&home, config.steam.home.as_deref()) {
        Some(steam_home) => {
            let (found, errors) = local::installed(&steam_home);
            report.installed = found.iter().filter(|f| !f.offline).count();
            report.offline = found.iter().filter(|f| f.offline).count();
            report.warnings.extend(errors.iter().map(|e| e.to_string()));
            db.sync_installs(ProviderId::Steam, &found)?;
            // Installed apps the owned list lacks (demos, playtests, tools):
            // names and art from the store, else the classic art paths.
            let owned: std::collections::HashSet<String> =
                db.games()?.into_iter().filter(|g| g.owned).map(|g| g.provider_game_id).collect();
            let extra: Vec<u32> = found
                .iter()
                .filter(|f| !owned.contains(&f.provider_game_id))
                .filter_map(|f| f.provider_game_id.parse().ok())
                .collect();
            let store = match &steam_conn {
                Some(conn) if !extra.is_empty() => library::store_art(conn, &extra).await.unwrap_or_else(|e| {
                    report.warnings.push(format!("store names: {e}"));
                    Vec::new()
                }),
                _ => Vec::new(),
            };
            let names: Vec<(String, String)> =
                store.iter().filter_map(|(id, a)| a.name.clone().map(|n| (id.to_string(), n))).collect();
            db.set_unowned_titles(ProviderId::Steam, &names)?;
            // The store's own URLs replace earlier guesses; apps the store
            // does not know keep the classic paths (added only if missing).
            let slots = |appid: u32, a: library::StoreArt| {
                [(ArtSlot::Capsule, a.capsule), (ArtSlot::Hero, a.hero), (ArtSlot::Logo, a.logo)]
                    .into_iter()
                    .filter_map(move |(s, u)| u.map(|u| (appid.to_string(), s, u)))
            };
            let known: std::collections::HashSet<u32> = store.iter().map(|(id, _)| *id).collect();
            let from_store: Vec<_> = store.into_iter().flat_map(|(id, a)| slots(id, a)).collect();
            db.set_store_art(ProviderId::Steam, &from_store)?;
            let fallback: Vec<_> =
                extra.iter().filter(|id| !known.contains(id)).flat_map(|&id| slots(id, library::classic_art(id))).collect();
            db.add_missing_store_art(ProviderId::Steam, &fallback)?;
        }
        None => report.warnings.push("no local Steam install found".into()),
    }

    // 2b. Installed Steam games: Steam's API or not (direct Play), and their
    //     launch info from Steam (PICS), refreshed every sync.
    let installed: Vec<(i64, u32, std::path::PathBuf)> = db
        .games()?
        .into_iter()
        .filter(|g| g.provider == ProviderId::Steam)
        .filter_map(|g| {
            let i = g.install.filter(|i| !i.offline)?;
            Some((g.id, g.provider_game_id.parse().ok()?, i.path))
        })
        .collect();
    if !installed.is_empty() {
        step("Checking installed games…");
        let dirs: Vec<_> = installed.iter().map(|(id, _, p)| (*id, p.clone())).collect();
        let scanned = tokio::task::spawn_blocking(move || {
            dirs.into_iter().map(|(id, p)| (id, local::uses_steam_api(&p))).collect::<Vec<_>>()
        })
        .await?;
        for (id, uses) in scanned {
            db.set_uses_steam_api(id, uses)?;
        }
        if let Some(conn) = &steam_conn {
            let ids: Vec<u32> = installed.iter().map(|(_, a, _)| *a).collect();
            match hearth_steam::appinfo::fetch(conn, &ids).await {
                Ok(infos) => {
                    for a in infos {
                        db.set_steam_app(a.appid, a.change_number, &serde_json::to_string(&a)?)?;
                    }
                }
                Err(e) => report.warnings.push(format!("Steam app info: {e}")),
            }
        }
    }

    // 3. Artwork for the grid.
    let jobs: Vec<ArtJob> = db.art_to_fetch()?.into_iter().filter(|j| SYNC_SLOTS.contains(&j.slot)).collect();
    if !jobs.is_empty() {
        step("Downloading artwork…");
        report.art = fetch_art(&paths, db, jobs, Some(&progress)).await?;
    }
    Ok(report)
}

async fn fetch_steam(
    secrets: &Arc<dyn SecretStore>,
    account: &str,
) -> anyhow::Result<(steam_vent::Connection, Vec<library::LibraryEntry>)> {
    let conn = SteamAuth::new(secrets.clone()).session(account).await?;
    let entries = library::fetch(&conn).await?;
    Ok((conn, entries))
}

/// Downloads `jobs` and records each result. Takes the database by value
/// so the future stays `Send` (a SQLite connection is not `Sync`).
pub async fn fetch_art(
    paths: &Paths,
    db: Database,
    jobs: Vec<ArtJob>,
    progress: Option<&UnboundedSender<Progress>>,
) -> anyhow::Result<ArtReport> {
    let cache = ArtCache::new(&paths.cache_dir.join("art"))?;
    let total = jobs.len();
    let (tx, mut rx) = unbounded_channel();
    let progress = progress.cloned();
    let record = async move {
        let mut r = ArtReport::default();
        let mut done = 0;
        while let Some((job, outcome)) = rx.recv().await {
            let job: ArtJob = job;
            match outcome {
                Outcome::Cached { path, size } => {
                    r.fetched += 1;
                    db.art_cached(&job, &path, size)?;
                }
                Outcome::Missing { .. } => {
                    r.missing += 1;
                    db.art_missed(&job.url, MISS_DAYS)?;
                }
                Outcome::Failed(e) => {
                    r.failed += 1;
                    tracing::debug!(url = %job.url, "art: {e}");
                }
            }
            done += 1;
            if let Some(p) = &progress {
                let _ = p.send(Progress::Art { done, total });
            }
        }
        anyhow::Ok(r)
    };
    let fetch = async move { cache.fetch_many(jobs, tx).await };
    let ((), report) = tokio::join!(fetch, record);
    report
}

/// Hero and logo for one game, fetched when its page opens.
pub async fn fetch_page_art(paths: Paths, game_id: i64) -> anyhow::Result<bool> {
    let db = Database::open(&paths.database_file())?;
    let jobs: Vec<ArtJob> = db
        .art_to_fetch()?
        .into_iter()
        .filter(|j| j.game_id == game_id && matches!(j.slot, ArtSlot::Hero | ArtSlot::Logo))
        .collect();
    if jobs.is_empty() {
        return Ok(false);
    }
    let r = fetch_art(&paths, db, jobs, None).await?;
    Ok(r.fetched > 0)
}

/// Re-reads the Steam libraries on disk (after Hearth installed something).
pub fn rescan_installs(paths: &Paths, config: &Config) -> anyhow::Result<()> {
    refresh_installs(paths, config).map(|_| ())
}

/// Re-reads the Steam libraries on disk: cheap (only `libraryfolders.vdf`
/// and the app manifests), so the window runs it at start and when a drive
/// is mounted or unmounted, not only on a full sync. Without it, games moved
/// between drives showed "Drive offline" until the next store sync.
/// Returns true when the set of installs (path or online state) changed.
pub fn refresh_installs(paths: &Paths, config: &Config) -> anyhow::Result<bool> {
    let mut db = Database::open(&paths.database_file())?;
    // Epic installs: online/offline follows their drive.
    let epic_changed = {
        let mut now: Vec<(String, bool)> = db.epic_found_installs()?.into_iter().map(|f| (f.provider_game_id, f.offline)).collect();
        let mut stored: Vec<(String, bool)> = db
            .games()?
            .into_iter()
            .filter(|g| g.provider == ProviderId::Epic)
            .filter_map(|g| g.install.map(|i| (g.provider_game_id, i.offline)))
            .collect();
        now.sort();
        stored.sort();
        now != stored
    };
    if epic_changed {
        crate::epic_install::sync_installs(&mut db)?;
    }
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    let Some(steam_home) = local::find_steam_home(&home, config.steam.home.as_deref()) else {
        return Ok(epic_changed);
    };
    // Per Steam game: its install path and whether that drive is offline.
    type Snapshot = Vec<(i64, Option<(PathBuf, bool)>)>;
    let snapshot = |db: &Database| -> anyhow::Result<Snapshot> {
        Ok(db
            .games()?
            .into_iter()
            .filter(|g| g.provider == ProviderId::Steam)
            .map(|g| (g.id, g.install.map(|i| (i.path, i.offline))))
            .collect())
    };
    let before = snapshot(&db)?;
    let (found, _) = local::installed(&steam_home);
    db.sync_installs(ProviderId::Steam, &found)?;
    let after = snapshot(&db)?;
    // Install rows are rewritten, so the Steam-API scan result is redone
    // where it is missing (reads the game's files once).
    for (id, install) in &after {
        if let Some((path, false)) = install
            && db.uses_steam_api(*id)?.is_none()
        {
            db.set_uses_steam_api(*id, local::uses_steam_api(path))?;
        }
    }
    Ok(before != after || epic_changed)
}

/// What decides whether a rescan is worth doing: which Steam library
/// folders are reachable right now. Changes when a drive is mounted.
pub fn library_mount_state(config: &Config) -> Vec<(PathBuf, bool)> {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    local::find_steam_home(&home, config.steam.home.as_deref())
        .and_then(|h| local::library_folders(&h).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|f| {
            let up = f.path.join("steamapps").is_dir();
            (f.path, up)
        })
        .collect()
}
