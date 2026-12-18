//! Epic installs from Hearth: install, update, verify, link a folder that is
//! already on disk, uninstall, and the arguments a game gets at launch.
//!
//! The work itself is `hearth_epic::install`; this module picks folders,
//! keeps the build's manifest (`<data>/epic/manifests/<app>.manifest`, used
//! for updates and uninstall), records the install, and reports progress
//! with the same events as Steam installs (Downloads page, game page).

use crate::steam_install::{Event, free_space};
use hearth_core::epic::EpicInstall;
use hearth_core::models::ProviderId;
use hearth_core::{Database, Paths};
use hearth_epic::install::{self, Check, InstallError};
use hearth_epic::manifest::{self, Manifest};
use hearth_secrets::SecretStore;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use tokio::sync::mpsc::UnboundedSender;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// Into `<root>/<game folder>` (resumes a stopped install there).
    Install { root: PathBuf },
    /// To the latest build, in place.
    Update,
    /// Read every file; download what is wrong or missing.
    Verify,
    /// A copy already on disk (installed by Heroic, Legendary, the Epic
    /// launcher, or copied): checked file by file, then repaired and
    /// recorded. The player's own entry for that folder hands over its
    /// playtime, settings and Wine prefix and is hidden.
    Link { dir: PathBuf },
}

pub struct Job {
    pub paths: Paths,
    pub secrets: Arc<dyn SecretStore>,
    pub app_name: String,
    pub mode: Mode,
    /// Pieces at once, speed limit, pushing data to disk (`[downloads]`).
    pub pace: hearth_core::pace::Pace,
}

/// A folder name from a title: letters, digits, spaces, `-`, `_`, `.`.
pub fn folder_name(title: &str) -> String {
    let s: String = title.chars().map(|c| if c.is_alphanumeric() || " -_.".contains(c) { c } else { ' ' }).collect();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let s = s.trim_matches(|c: char| c == '.' || c.is_whitespace()).to_owned();
    if s.is_empty() { "Game".into() } else { s }
}

pub fn manifest_file(paths: &Paths, app: &str) -> PathBuf {
    paths.data_dir.join("epic").join("manifests").join(format!("{}.manifest", folder_name(app)))
}

fn saved_manifest(paths: &Paths, app: &str) -> Option<Manifest> {
    std::fs::read(manifest_file(paths, app)).ok().and_then(|b| manifest::parse(&b).ok())
}

/// Default folder new Epic installs go into.
pub fn default_root(config: &hearth_core::Config) -> PathBuf {
    config.epic.install_root.clone().unwrap_or_else(|| std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join("Games").join("Epic"))
}

/// Free space where `dir` is or will be (the nearest folder that exists).
fn free_at(dir: &Path) -> Option<u64> {
    dir.ancestors().find(|a| a.is_dir()).and_then(free_space)
}

pub async fn run(job: Job, tx: UnboundedSender<Event>, cancel: Arc<AtomicBool>) {
    let r = work(&job, &tx, cancel).await;
    let _ = tx.send(match r {
        Ok(downloaded) => Event::Done { downloaded },
        Err(e) => Event::Failed(e),
    });
}

async fn work(job: &Job, tx: &UnboundedSender<Event>, cancel: Arc<AtomicBool>) -> Result<u64, String> {
    let phase = |s: &str| {
        let _ = tx.send(Event::Phase(s.to_owned()));
    };
    let mut db = Database::open(&job.paths.database_file()).map_err(|e| e.to_string())?;
    let row = db
        .epic_rows()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|r| r.app_name == job.app_name)
        .ok_or_else(|| format!("{} is not in your Epic library", job.app_name))?;
    if row.windows_build.is_none() {
        return Err(format!("Epic has no Windows build of {} to install", row.title));
    }
    let existing = db.epic_install(&row.app_name).map_err(|e| e.to_string())?;
    let dir = match (&job.mode, &existing) {
        (Mode::Link { dir }, _) => dir.clone(),
        (Mode::Install { .. }, Some(i)) | (Mode::Update | Mode::Verify, Some(i)) => i.path.clone(),
        (Mode::Install { root }, None) => root.join(folder_name(&row.title)),
        (Mode::Update | Mode::Verify, None) => return Err(format!("{} is not installed", row.title)),
    };

    phase("Getting the build from Epic…");
    let client = crate::epic::client().map_err(|e| e.to_string())?;
    let s = crate::epic::session(&job.secrets, &client).await.map_err(|e| e.to_string())?;
    let build = client.build(&s, &row.namespace, &row.catalog_item_id, &row.app_name).await.map_err(|e| e.to_string())?;
    let m = Arc::new(build.manifest);
    let old = saved_manifest(&job.paths, &row.app_name);

    // Which files to write.
    let progress_tx = tx.clone();
    let mut last = std::time::Instant::now();
    let mut on_check = move |p: install::Progress| {
        if last.elapsed().as_millis() >= 250 || p.files_done == p.files_total {
            last = std::time::Instant::now();
            let _ = progress_tx.send(Event::Progress { done: p.done, total: p.total, downloaded: 0 });
        }
    };
    let need: Vec<usize> = match (&job.mode, &old) {
        // Update with the old manifest: files whose content changed, plus
        // anything missing or cut short.
        (Mode::Update, Some(old)) => {
            phase("Comparing builds…");
            let before: std::collections::HashMap<String, [u8; 20]> = old.files.iter().map(|f| (f.name.to_lowercase(), f.sha1)).collect();
            let quick = {
                let (m, dir, cancel) = (m.clone(), dir.clone(), cancel.clone());
                tokio::task::spawn_blocking(move || install::check(&m, &dir, Check::Size, &cancel, &mut |_| {})).await.map_err(|e| e.to_string())?
            }
            .map_err(|e| e.to_string())?;
            let mut v: Vec<usize> = m.files.iter().enumerate().filter(|(_, f)| before.get(&f.name.to_lowercase()) != Some(&f.sha1)).map(|(i, _)| i).collect();
            v.extend(quick);
            v.sort_unstable();
            v.dedup();
            v
        }
        (Mode::Install { .. }, _) => {
            phase("Looking at what is already there…");
            let (m, dir, cancel) = (m.clone(), dir.clone(), cancel.clone());
            tokio::task::spawn_blocking(move || install::check(&m, &dir, Check::Size, &cancel, &mut on_check)).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?
        }
        _ => {
            phase("Checking every file (SHA-1)…");
            let (m, dir, cancel) = (m.clone(), dir.clone(), cancel.clone());
            tokio::task::spawn_blocking(move || install::check(&m, &dir, Check::Full, &cancel, &mut on_check)).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?
        }
    };

    // Room on the drive for the files to write (old copies are replaced
    // one at a time, so one file's size is the most counted twice).
    let write: u64 = need.iter().map(|&i| m.files[i].size()).sum();
    let have: u64 = need.iter().filter_map(|&i| install::file_path(&dir, &m.files[i].name).ok()).filter_map(|p| std::fs::metadata(p).ok()).map(|md| md.len()).sum();
    let biggest = need.iter().map(|&i| m.files[i].size()).max().unwrap_or(0);
    let wanted = write.saturating_sub(have) + biggest;
    if let Some(free) = free_at(&dir)
        && free < wanted
    {
        return Err(format!("not enough space on that drive: {:.1} GB free, {:.1} GB needed", free as f64 / 1e9, wanted as f64 / 1e9));
    }

    let mut downloaded = 0;
    if !need.is_empty() {
        let size = install::download_size(&m, &need);
        phase(&format!("Downloading {} files ({:.2} GB)…", need.len(), size as f64 / 1e9));
        let cdn = install::Cdn { http: reqwest::Client::builder().user_agent(format!("Hearth/{}", crate::nexus::VERSION)).build().map_err(|e| e.to_string())?, base_urls: Arc::new(build.base_urls.clone()), limit: job.pace.limit.clone() };
        let progress_tx = tx.clone();
        let mut last = std::time::Instant::now();
        let mut on_dl = move |p: install::Progress| {
            if last.elapsed().as_millis() >= 250 || p.files_done == p.files_total {
                last = std::time::Instant::now();
                let _ = progress_tx.send(Event::Progress { done: p.done, total: p.total, downloaded: p.done });
            }
        };
        match install::install(m.clone(), cdn, &dir, &need, cancel.clone(), &job.pace, &mut on_dl).await {
            Ok(()) => {}
            Err(InstallError::Cancelled) => return Err("paused: press Install to continue where it stopped".into()),
            Err(e) => return Err(e.to_string()),
        }
        downloaded = size;
    }
    if let (Mode::Update, Some(old)) = (&job.mode, &old) {
        for name in install::removed_files(old, &m) {
            if let Ok(p) = install::file_path(&dir, name) {
                let _ = std::fs::remove_file(p);
            }
        }
    }

    // Record it.
    let mf = manifest_file(&job.paths, &row.app_name);
    if let Some(d) = mf.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(&mf, &build.raw).map_err(|e| format!("{}: {e}", mf.display()))?;
    let rec = EpicInstall {
        app_name: row.app_name.clone(),
        title: row.title.clone(),
        path: dir.clone(),
        build: m.build_version.clone(),
        launch_exe: m.launch_exe.clone(),
        launch_args: m.launch_command.clone(),
        size_bytes: Some(m.install_size()),
    };
    db.set_epic_install(&row.app_name, Some(&rec)).map_err(|e| e.to_string())?;
    sync_installs(&mut db).map_err(|e| e.to_string())?;
    if let Mode::Link { dir } = &job.mode {
        adopt_own_entries(&db, &row.app_name, dir).map_err(|e| e.to_string())?;
    }
    Ok(downloaded)
}

/// Epic installs into the library's install rows (also after a drive is
/// mounted or unmounted).
pub fn sync_installs(db: &mut Database) -> Result<(), hearth_core::db::DbError> {
    let found = db.epic_found_installs()?;
    db.sync_installs(ProviderId::Epic, &found)
}

/// The player's own entries that start something inside `dir` (e.g.
/// "Ghostrunner" added by hand for the same folder): their playtime,
/// favourite and launch settings (runner, Wine prefix with the saves) move
/// to the Epic entry, and they are hidden (not deleted). Returns how many.
pub fn adopt_own_entries(db: &Database, app_name: &str, dir: &Path) -> Result<usize, hearth_core::db::DbError> {
    let games = db.games()?;
    let Some(epic) = games.iter().find(|g| g.provider == ProviderId::Epic && g.provider_game_id == app_name).map(|g| g.id) else { return Ok(0) };
    let mut n = 0;
    for g in games.iter().filter(|g| g.provider == ProviderId::Local) {
        let Some(t) = &g.target else { continue };
        if Path::new(t).starts_with(dir) {
            db.move_history(g.id, epic)?;
            db.set_hidden(g.id, true)?;
            n += 1;
        }
    }
    Ok(n)
}

/// Removes an Epic game's files (only those its manifest lists, then
/// folders left empty) and forgets the install. The Wine prefix (saves)
/// is kept. Returns the bytes freed.
pub fn uninstall(paths: &Paths, db: &mut Database, app_name: &str) -> anyhow::Result<u64> {
    let inst = db.epic_install(app_name)?.ok_or_else(|| anyhow::anyhow!("not installed"))?;
    let m = saved_manifest(paths, app_name).ok_or_else(|| anyhow::anyhow!("Hearth has no file list for this install, so it will not delete anything; remove {} by hand", inst.path.display()))?;
    let mut freed = 0;
    let mut dirs = std::collections::BTreeSet::new();
    for f in &m.files {
        let p = install::file_path(&inst.path, &f.name)?;
        if let Ok(md) = std::fs::symlink_metadata(&p)
            && md.is_file()
            && std::fs::remove_file(&p).is_ok()
        {
            freed += md.len();
        }
        let mut d = p.parent();
        while let Some(x) = d.filter(|x| x.starts_with(&inst.path)) {
            dirs.insert(x.to_path_buf());
            d = x.parent();
        }
    }
    for p in install::leftovers(&inst.path) {
        let _ = std::fs::remove_file(p);
    }
    // Deepest first; non-empty folders (saves, the player's files) stay.
    for d in dirs.iter().rev() {
        let _ = std::fs::remove_dir(d);
    }
    db.set_epic_install(app_name, None)?;
    sync_installs(db)?;
    let _ = std::fs::remove_file(manifest_file(paths, app_name));
    Ok(freed)
}

/// What Epic's launcher passes a game (Legendary `get_launch_parameters`):
/// a one-time exchange code, the ownership token file when the game wants
/// one, and the account. Offline (no answer from Epic) the code is empty,
/// as in Legendary.
pub fn launch_args(paths: &Paths, secrets: &Arc<dyn SecretStore>, row: &hearth_core::epic::EpicRow) -> anyhow::Result<Vec<String>> {
    let (secrets, row, cache) = (secrets.clone(), row.clone(), paths.cache_dir.join("epic"));
    // Launch planning is not async; the network part runs on its own thread
    // (a runtime cannot be started inside the window's runtime thread).
    std::thread::spawn(move || -> anyhow::Result<Vec<String>> {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        rt.block_on(async move {
            let client = crate::epic::client()?;
            let online = async {
                let s = crate::epic::session(&secrets, &client).await?;
                let code = client.exchange_code(&s).await?;
                let ovt = if row.requires_ot { Some(client.ownership_token(&s, &row.namespace, &row.catalog_item_id).await?) } else { None };
                Ok::<_, hearth_epic::EpicError>((s, code, ovt))
            };
            let (loc, _) = crate::epic::locale();
            match tokio::time::timeout(std::time::Duration::from_secs(20), online).await {
                Ok(Ok((s, code, ovt))) => {
                    let ovt_path = match ovt {
                        Some(bytes) => {
                            std::fs::create_dir_all(&cache)?;
                            let p = cache.join(format!("{}{}.ovt", row.namespace, row.catalog_item_id));
                            std::fs::write(&p, bytes)?;
                            Some(p)
                        }
                        None => None,
                    };
                    Ok(epic_args(&row, code.expose(), ovt_path.as_deref(), &s.display_name, &s.account_id, &loc))
                }
                Ok(Err(e)) if e.is_signed_out() => anyhow::bail!("your Epic sign-in has ended; sign in again on Accounts"),
                failed => {
                    let why = match failed {
                        Ok(Err(e)) => e.to_string(),
                        _ => "Epic did not answer".into(),
                    };
                    if !row.can_run_offline {
                        anyhow::bail!("{} needs Epic online to start and Epic could not be reached ({why})", row.title);
                    }
                    tracing::warn!("Epic offline start of {}: {why}", row.title);
                    let saved = secrets.get(crate::epic::SECRET).ok().flatten().and_then(|r| serde_json::from_str::<serde_json::Value>(r.expose()).ok());
                    let name = saved.as_ref().and_then(|v| v.get("display_name")?.as_str().map(str::to_owned)).unwrap_or_default();
                    let id = saved.as_ref().and_then(|v| v.get("account_id")?.as_str().map(str::to_owned)).unwrap_or_default();
                    Ok(epic_args(&row, "", None, &name, &id, &loc))
                }
            }
        })
    })
    .join()
    .map_err(|_| anyhow::anyhow!("the Epic sign-in step crashed"))?
}

/// The arguments in Legendary's order (`core.py` `get_launch_parameters`).
pub fn epic_args(row: &hearth_core::epic::EpicRow, code: &str, ovt: Option<&Path>, user: &str, user_id: &str, locale: &str) -> Vec<String> {
    let mut a = vec![
        "-AUTH_LOGIN=unused".to_owned(),
        format!("-AUTH_PASSWORD={code}"),
        "-AUTH_TYPE=exchangecode".to_owned(),
        format!("-epicapp={}", row.app_name),
        "-epicenv=Prod".to_owned(),
    ];
    if let Some(p) = ovt {
        a.push(format!("-epicovt={}", windows_path(p)));
    }
    a.extend(["-EpicPortal".to_owned(), format!("-epicusername={user}"), format!("-epicuserid={user_id}"), format!("-epiclocale={locale}"), format!("-epicsandboxid={}", row.namespace)]);
    a
}

/// A Unix path as Wine sees it (`Z:` is the root of the file system).
pub fn windows_path(p: &Path) -> String {
    format!("Z:{}", p.to_string_lossy().replace('/', "\\"))
}

/// Splits the manifest's launch command like a Windows command line
/// (quotes group, no escapes).
pub fn split_command(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in s.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> hearth_core::epic::EpicRow {
        hearth_core::epic::EpicRow {
            app_name: "ea8df71f".into(),
            namespace: "95d0b956".into(),
            catalog_item_id: "1044c517".into(),
            title: "Ghostrunner".into(),
            kind: "game".into(),
            windows_build: Some("42507".into()),
            requires_ot: false,
            can_run_offline: true,
            art: None,
            developer: None,
            catalog_fetched_at: 0,
            categories: None,
            unreal: false,
        }
    }

    #[test]
    fn launch_arguments_follow_legendary() {
        let a = epic_args(&row(), "CODE", None, "Ember", "acc1", "en-US");
        assert_eq!(
            a,
            [
                "-AUTH_LOGIN=unused",
                "-AUTH_PASSWORD=CODE",
                "-AUTH_TYPE=exchangecode",
                "-epicapp=ea8df71f",
                "-epicenv=Prod",
                "-EpicPortal",
                "-epicusername=Ember",
                "-epicuserid=acc1",
                "-epiclocale=en-US",
                "-epicsandboxid=95d0b956"
            ]
        );
        let with_ot = epic_args(&row(), "", Some(Path::new("/home/u/.cache/hearth/epic/x.ovt")), "E", "a", "de-DE");
        assert_eq!(with_ot[1], "-AUTH_PASSWORD=");
        assert_eq!(with_ot[5], "-epicovt=Z:\\home\\u\\.cache\\hearth\\epic\\x.ovt");
    }

    #[test]
    fn names_and_commands() {
        assert_eq!(folder_name("Ghostrunner"), "Ghostrunner");
        assert_eq!(folder_name("BioShock: Legacy Edition™"), "BioShock Legacy Edition");
        assert_eq!(folder_name("../.."), "Game");
        assert_eq!(split_command(r#"-nolauncher "-path=C:\My Games" -x"#), ["-nolauncher", r"-path=C:\My Games", "-x"]);
        assert_eq!(split_command("  "), Vec::<String>::new());
        assert_eq!(split_command(r#"-a "" -b"#), ["-a", "", "-b"]);
    }

    #[test]
    fn own_entries_inside_the_folder_are_adopted() {
        use hearth_core::library::{LocalEntry, StoreGame};
        use hearth_core::models::Category;
        let mut db = Database::open_in_memory().unwrap();
        db.sync_owned(ProviderId::Epic, &[StoreGame { provider_game_id: "ea8df71f".into(), title: "Ghostrunner".into(), sort_title: None, category: Category::Game, playtime_minutes: None, last_played: None, tag: None }]).unwrap();
        let mine = db.add_local(&LocalEntry { title: "Ghostrunner".into(), category: Category::Game, target: "/mnt/tank/games/Ghostrunner/Ghostrunner.exe".into(), args: vec![], working_dir: None }).unwrap();
        let other = db.add_local(&LocalEntry { title: "Other".into(), category: Category::Game, target: "/mnt/tank/games/Other/o.exe".into(), args: vec![], working_dir: None }).unwrap();
        assert_eq!(adopt_own_entries(&db, "ea8df71f", Path::new("/mnt/tank/games/Ghostrunner")).unwrap(), 1);
        let ids: Vec<i64> = db.games().unwrap().iter().map(|g| g.id).collect();
        assert!(!ids.contains(&mine) && ids.contains(&other));
    }
}
