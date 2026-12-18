//! Installing, updating and verifying Steam games from Hearth, without the
//! Steam client (hearth-steam `content`). Used by the window and by
//! `hearth steam install|verify`.

use hearth_core::models::{AuthState, ProviderId};
use hearth_core::{Config, Database, Paths};
use hearth_secrets::SecretStore;
use hearth_steam::content::install::{self, Cancel, Progress};
use hearth_steam::{SteamAuth, appinfo, local};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;

#[derive(Debug, Clone)]
pub enum Event {
    Phase(String),
    Progress { done: u64, total: u64, downloaded: u64 },
    Done { downloaded: u64 },
    Failed(String),
}

/// A Steam library folder Hearth can install into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Library {
    pub path: PathBuf,
    pub free: u64,
}

impl std::fmt::Display for Library {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({:.0} GB free)", self.path.display(), self.free as f64 / 1e9)
    }
}

/// Free bytes for an unprivileged user on the file system of `path`.
pub fn free_space(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: statvfs writes into `st`; `c` is a valid NUL-terminated path.
    (unsafe { libc::statvfs(c.as_ptr(), &mut st) } == 0).then(|| st.f_bavail as u64 * st.f_frsize as u64)
}

/// Mounted, writable Steam libraries, most free space first.
pub fn libraries(config: &Config) -> Vec<Library> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let Some(steam_home) = local::find_steam_home(&home, config.steam.home.as_deref()) else { return Vec::new() };
    let mut out: Vec<Library> = local::library_folders(&steam_home)
        .unwrap_or_default()
        .into_iter()
        .filter(|f| f.path.join("steamapps").is_dir())
        .filter(|f| std::fs::metadata(f.path.join("steamapps")).is_ok_and(|m| !m.permissions().readonly()))
        .filter_map(|f| Some(Library { free: free_space(&f.path)?, path: f.path }))
        .collect();
    out.sort_by_key(|l| std::cmp::Reverse(l.free));
    out
}

/// Where an installed game's library is (`<lib>/steamapps/common/<dir>`).
pub fn library_of(install_dir: &Path) -> Option<PathBuf> {
    install_dir.parent()?.parent()?.parent().map(Path::to_path_buf)
}

pub struct Job {
    pub paths: Paths,
    pub config: Config,
    pub secrets: Arc<dyn SecretStore>,
    pub appid: u32,
    /// None: the game's current library, else the one with most space.
    pub library: Option<PathBuf>,
    /// The speed limit shared with other downloads (rate set from
    /// `config.downloads` when the job starts).
    pub limit: Arc<hearth_core::pace::RateLimit>,
}

/// Installs, updates or verifies (the same thing: only differing chunks
/// are downloaded). Sends events; never panics on failure.
pub async fn run(job: Job, events: UnboundedSender<Event>, cancel: Cancel) {
    if let Err(e) = run_inner(job, &events, cancel).await {
        let _ = events.send(Event::Failed(format!("{e:#}")));
    }
}

async fn run_inner(job: Job, events: &UnboundedSender<Event>, cancel: Cancel) -> anyhow::Result<()> {
    let phase = |s: &str| {
        let _ = events.send(Event::Phase(s.to_owned()));
    };
    let account = {
        let db = Database::open(&job.paths.database_file())?;
        db.accounts(ProviderId::Steam)?
            .into_iter()
            .find(|a| a.state == AuthState::SignedIn)
            .and_then(|a| a.display_name)
            .ok_or_else(|| anyhow::anyhow!("sign in to Steam on the Accounts page first"))?
    };
    phase("Connecting to Steam…");
    let conn = SteamAuth::new(job.secrets.clone()).session(&account).await?;
    let info = appinfo::fetch(&conn, &[job.appid]).await?.pop().ok_or_else(|| anyhow::anyhow!("Steam has no info for this app"))?;
    let owned: std::collections::HashSet<u32> =
        hearth_steam::library::owned_games(&conn).await?.into_iter().map(|g| g.appid).collect();
    // Hearth installs from the account's own depots; refuse up front rather
    // than failing half-way through a download.
    if !owned.contains(&job.appid) {
        anyhow::bail!(
            "this Steam account does not own app {}; refresh the library or install it through Steam (family sharing)",
            job.appid
        );
    }
    let library = match job.library {
        Some(l) => l,
        None => libraries(&job.config).into_iter().next().map(|l| l.path).ok_or_else(|| anyhow::anyhow!("no writable Steam library found"))?,
    };
    // Never write while the Steam client is working on the same game.
    let acf = library.join(format!("steamapps/appmanifest_{}.acf", job.appid));
    if let Ok(text) = std::fs::read_to_string(&acf)
        && let Ok(m) = local::parse_app_manifest(&acf, &text)
        && m.state_flags & !4 != 0
        && crate::launch::steam_running()
    {
        anyhow::bail!("Steam is installing or updating this game right now (state {}); let it finish or close Steam", m.state_flags);
    }
    phase("Reading the game's file list…");
    let cdn = install::Cdn::discover(&conn).await?;
    let plan = install::prepare(&conn, &cdn, &info, &library, "english", &|id| owned.contains(&id)).await?;
    // Room for whatever is not on disk yet (approximate: the whole size
    // minus what the install folder already holds).
    let have = dir_size(&plan.install_dir);
    let need = plan.size().saturating_sub(have);
    if let Some(free) = free_space(&library)
        && need > free
    {
        anyhow::bail!(
            "not enough space on {}: needs {:.1} GB, {:.1} GB free",
            library.display(),
            need as f64 / 1e9,
            free as f64 / 1e9
        );
    }
    phase(&format!("Installing {:.1} GB into {}", plan.size() as f64 / 1e9, library.display()));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let fwd = {
        let events = events.clone();
        tokio::spawn(async move {
            while let Some(p) = rx.recv().await {
                let ev = match p {
                    Progress::Working { done, total, downloaded } => Event::Progress { done, total, downloaded },
                    Progress::Done { downloaded } => Event::Done { downloaded },
                };
                let _ = events.send(ev);
            }
        })
    };
    let pace = hearth_core::pace::Pace::new(&job.config.downloads, job.limit.clone());
    let r = install::run(&plan, &cdn, tx, cancel, &pace).await;
    let _ = fwd.await;
    r?;
    // Tell the library about the new/updated install.
    let db_paths = job.paths.clone();
    let config = job.config.clone();
    tokio::task::spawn_blocking(move || crate::library_sync::rescan_installs(&db_paths, &config)).await??;
    Ok(())
}

fn dir_size(p: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(p) else { return 0 };
    rd.filter_map(Result::ok)
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(_) => e.metadata().map(|m| m.len()).unwrap_or(0),
            Err(_) => 0,
        })
        .sum()
}

/// Is a newer build available? (installed build from the appmanifest vs
/// Steam's public build from the last library sync).
pub fn update_available(db: &Database, appid: u32, install_dir: &Path) -> bool {
    let Some(lib) = library_of(install_dir) else { return false };
    let acf = lib.join(format!("steamapps/appmanifest_{appid}.acf"));
    let Ok(text) = std::fs::read_to_string(&acf) else { return false };
    let Ok(m) = local::parse_app_manifest(&acf, &text) else { return false };
    let installed: Option<u32> = m.build_id.and_then(|b| b.parse().ok());
    let public = db
        .steam_app(appid)
        .ok()
        .flatten()
        .and_then(|j| serde_json::from_str::<appinfo::AppInfo>(&j).ok())
        .and_then(|a| a.public_build);
    matches!((installed, public), (Some(i), Some(p)) if p != i)
}
