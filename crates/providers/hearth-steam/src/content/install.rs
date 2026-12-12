//! Downloading a Steam app's depots into a Steam library, without the
//! Steam client. One code path does install, update, resume and verify:
//! for every chunk, the bytes already on disk are checked against the
//! chunk's SHA-1 first, and only missing or different chunks are fetched.
//!
//! CM requests: `CMsgClientGetDepotDecryptionKey`,
//! `ContentServerDirectory.GetServersForSteamPipe#1` and
//! `ContentServerDirectory.GetManifestRequestCode#1`. CDN paths:
//! `/depot/<depot>/manifest/<gid>/5/<code>` and `/depot/<depot>/chunk/<sha>`.

use super::format::{self, Chunk, FLAG_DIRECTORY, FLAG_EXECUTABLE, FLAG_SYMLINK, Manifest};
use crate::appinfo::AppInfo;
use crate::{Result, SteamError};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use steam_vent::{Connection, ConnectionTrait};
use steam_vent_proto_steam::steammessages_clientserver_2::{CMsgClientGetDepotDecryptionKey, CMsgClientGetDepotDecryptionKeyResponse};
use steam_vent_proto_steam::steammessages_contentsystem_steamclient::{
    CContentServerDirectory_GetManifestRequestCode_Request, CContentServerDirectory_GetServersForSteamPipe_Request,
};
use tokio::sync::{Semaphore, mpsc::UnboundedSender};

/// Parallel chunk downloads.
pub const PARALLEL: usize = 24;

fn err(msg: impl Into<String>) -> SteamError {
    SteamError::Content(msg.into())
}

/// Steam's content servers, best first.
#[derive(Clone)]
pub struct Cdn {
    client: reqwest::Client,
    bases: Vec<String>,
}

impl Cdn {
    pub async fn discover(conn: &Connection) -> Result<Self> {
        let req = CContentServerDirectory_GetServersForSteamPipe_Request {
            cell_id: Some(conn.cell_id()),
            max_servers: Some(20),
            ..Default::default()
        };
        let resp = conn.service_method(req).await?;
        let mut servers: Vec<_> = resp
            .servers
            .iter()
            .filter(|s| matches!(s.type_(), "CDN" | "SteamCache") && !s.steam_china_only())
            .filter(|s| s.allowed_app_ids.is_empty())
            .collect();
        servers.sort_by(|a, b| a.weighted_load().total_cmp(&b.weighted_load()));
        let bases: Vec<String> = servers
            .iter()
            .map(|s| {
                let host = if s.vhost().is_empty() { s.host() } else { s.vhost() };
                let scheme = if s.https_support() == "none" { "http" } else { "https" };
                format!("{scheme}://{host}")
            })
            .collect();
        if bases.is_empty() {
            return Err(err("Steam returned no content servers"));
        }
        let client = reqwest::Client::builder()
            .user_agent("Valve/Steam HTTP Client 1.0")
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|e| err(e.to_string()))?;
        Ok(Self { client, bases })
    }

    /// GET with retries across servers.
    async fn get(&self, path: &str) -> Result<Vec<u8>> {
        let mut last = String::new();
        for attempt in 0..6 {
            let base = &self.bases[attempt % self.bases.len()];
            match self.client.get(format!("{base}{path}")).send().await {
                Ok(r) if r.status().is_success() => match r.bytes().await {
                    Ok(b) => return Ok(b.to_vec()),
                    Err(e) => last = e.to_string(),
                },
                Ok(r) if r.status().as_u16() == 401 || r.status().as_u16() == 403 => {
                    return Err(err(format!("{path}: access denied ({})", r.status())));
                }
                Ok(r) => last = format!("HTTP {}", r.status()),
                Err(e) => last = e.to_string(),
            }
            tokio::time::sleep(Duration::from_millis(300 * (attempt as u64 + 1))).await;
        }
        Err(err(format!("{path}: {last}")))
    }
}

pub async fn depot_key(conn: &Connection, appid: u32, depot: u32) -> Result<[u8; 32]> {
    let r: CMsgClientGetDepotDecryptionKeyResponse = conn
        .job(CMsgClientGetDepotDecryptionKey { depot_id: Some(depot), app_id: Some(appid), ..Default::default() })
        .await?;
    if r.eresult() != 1 {
        return Err(err(format!("no access to depot {depot} (Steam result {})", r.eresult())));
    }
    r.depot_encryption_key().try_into().map_err(|_| err("depot key has the wrong length"))
}

pub async fn manifest(conn: &Connection, cdn: &Cdn, appid: u32, depot: u32, gid: u64, key: &[u8; 32]) -> Result<Manifest> {
    let code = conn
        .service_method(CContentServerDirectory_GetManifestRequestCode_Request {
            app_id: Some(appid),
            depot_id: Some(depot),
            manifest_id: Some(gid),
            app_branch: Some("public".into()),
            ..Default::default()
        })
        .await?
        .manifest_request_code();
    let zipped = cdn.get(&format!("/depot/{depot}/manifest/{gid}/5/{code}")).await?;
    let raw = format::unzip_single(&zipped).map_err(|e| err(e.to_string()))?;
    format::parse_manifest(&raw, key).map_err(|e| err(e.to_string()))
}

/// Everything needed to install one app: its depots' manifests and keys.
#[derive(Debug, Clone)]
pub struct InstallPlan {
    pub appid: u32,
    pub name: String,
    pub build: Option<u32>,
    pub library: PathBuf,
    pub install_dir: PathBuf,
    pub depots: Vec<(Manifest, [u8; 32])>,
}

impl InstallPlan {
    pub fn size(&self) -> u64 {
        self.depots.iter().map(|(m, _)| m.size).sum()
    }
    pub fn download(&self) -> u64 {
        self.depots.iter().map(|(m, _)| m.download).sum()
    }
}

/// Fetches keys and manifests for the Windows depots of `info`.
pub async fn prepare(
    conn: &Connection,
    cdn: &Cdn,
    info: &AppInfo,
    library: &Path,
    language: &str,
    owned: &(dyn Fn(u32) -> bool + Sync),
) -> Result<InstallPlan> {
    if info.install_dir.is_empty() {
        return Err(err("Steam lists no install folder for this app"));
    }
    let mut depots = Vec::new();
    for d in info.windows_depots(language, owned) {
        let Some(gid) = d.manifest else { continue };
        let key = match depot_key(conn, info.appid, d.id).await {
            Ok(k) => k,
            // Optional depots the account cannot access (e.g. unowned DLC
            // without a dlcappid) are skipped, like Steam does.
            Err(e) => {
                tracing::info!(depot = d.id, "skipping depot: {e}");
                continue;
            }
        };
        depots.push((manifest(conn, cdn, info.appid, d.id, gid, &key).await?, key));
    }
    if depots.is_empty() {
        return Err(err("no Windows depot of this app is available to this account"));
    }
    Ok(InstallPlan {
        appid: info.appid,
        name: info.name.clone(),
        build: info.public_build,
        library: library.to_path_buf(),
        install_dir: library.join("steamapps/common").join(&info.install_dir),
        depots,
    })
}

/// Progress of a running install.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// Bytes of files checked or written so far, of `total`; bytes fetched.
    Working { done: u64, total: u64, downloaded: u64 },
    Done { downloaded: u64 },
}

/// Stops an install between chunks.
#[derive(Clone, Default, Debug)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// The flag itself (for installers outside this crate, e.g. Epic).
    pub fn flag(&self) -> Arc<AtomicBool> {
        self.0.clone()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Is `path` inside `root` (no `..`, no absolute)? Manifest names are
/// already checked; this guards symlink targets.
fn inside(root: &Path, rel: &str) -> bool {
    !rel.starts_with('/') && !rel.split('/').any(|p| p == "..") && root.join(rel).starts_with(root)
}

/// Downloads/verifies every file of the plan, then writes the Steam
/// appmanifest so the Steam client also sees the install.
pub async fn run(plan: &InstallPlan, cdn: &Cdn, progress: UnboundedSender<Progress>, cancel: Cancel) -> Result<u64> {
    let root = plan.install_dir.clone();
    std::fs::create_dir_all(&root).map_err(|e| err(format!("{}: {e}", root.display())))?;
    let total = plan.size();
    let done = Arc::new(AtomicU64::new(0));
    let downloaded = Arc::new(AtomicU64::new(0));
    let gate = Arc::new(Semaphore::new(PARALLEL));
    let mut tasks = tokio::task::JoinSet::new();

    for (manifest, key) in &plan.depots {
        for f in &manifest.files {
            let path = root.join(&f.name);
            if f.flags & FLAG_DIRECTORY != 0 {
                std::fs::create_dir_all(&path).map_err(|e| err(format!("{}: {e}", path.display())))?;
                continue;
            }
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| err(format!("{}: {e}", parent.display())))?;
            }
            if f.flags & FLAG_SYMLINK != 0 {
                if let Some(t) = &f.link_target
                    && inside(&root, t)
                {
                    let _ = std::fs::remove_file(&path);
                    let _ = std::os::unix::fs::symlink(t, &path);
                }
                continue;
            }
            let existed = path.is_file();
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)
                .map_err(|e| err(format!("{}: {e}", path.display())))?;
            file.set_len(f.size).map_err(|e| err(format!("{}: {e}", path.display())))?;
            if f.flags & FLAG_EXECUTABLE != 0 {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
            }
            let file = Arc::new(file);
            for chunk in f.chunks.clone() {
                if cancel.is_cancelled() {
                    break;
                }
                let permit = gate.clone().acquire_owned().await.map_err(|e| err(e.to_string()))?;
                let (file, cdn, key, done, downloaded, progress) =
                    (file.clone(), cdn.clone(), *key, done.clone(), downloaded.clone(), progress.clone());
                let depot = manifest.depot;
                tasks.spawn(async move {
                    let _permit = permit;
                    let r = fetch_chunk(&file, existed, &cdn, depot, &key, &chunk, &downloaded).await;
                    let d = done.fetch_add(chunk.size as u64, Ordering::Relaxed) + chunk.size as u64;
                    let _ = progress.send(Progress::Working { done: d, total, downloaded: downloaded.load(Ordering::Relaxed) });
                    r
                });
                // Collect finished tasks as we go so errors surface early.
                while let Some(r) = tasks.try_join_next() {
                    r.map_err(|e| err(e.to_string()))??;
                }
            }
        }
    }
    while let Some(r) = tasks.join_next().await {
        r.map_err(|e| err(e.to_string()))??;
    }
    if cancel.is_cancelled() {
        return Err(err("install paused"));
    }
    write_app_manifest(plan)?;
    let got = downloaded.load(Ordering::Relaxed);
    let _ = progress.send(Progress::Done { downloaded: got });
    Ok(got)
}

/// One chunk: keep it if the bytes on disk already match, else download.
async fn fetch_chunk(
    file: &Arc<std::fs::File>,
    existed: bool,
    cdn: &Cdn,
    depot: u32,
    key: &[u8; 32],
    chunk: &Chunk,
    downloaded: &AtomicU64,
) -> Result<()> {
    if existed {
        let (f, c) = (file.clone(), chunk.clone());
        let ok = tokio::task::spawn_blocking(move || {
            let mut buf = vec![0u8; c.size as usize];
            f.read_exact_at(&mut buf, c.offset).is_ok() && (format::sha1(&buf) == c.sha || format::adler_steam(&buf) == c.crc)
        })
        .await
        .unwrap_or(false);
        if ok {
            return Ok(());
        }
    }
    let data = cdn.get(&format!("/depot/{depot}/chunk/{}", hex::encode(chunk.sha))).await?;
    downloaded.fetch_add(data.len() as u64, Ordering::Relaxed);
    let (f, c, key) = (file.clone(), chunk.clone(), *key);
    tokio::task::spawn_blocking(move || -> Result<()> {
        let bytes = format::process_chunk(&data, &key, &c).map_err(|e| err(format!("chunk {}: {e}", hex::encode(c.sha))))?;
        f.write_all_at(&bytes, c.offset).map_err(|e| err(e.to_string()))
    })
    .await
    .map_err(|e| err(e.to_string()))?
}

fn vdf_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// `steamapps/appmanifest_<appid>.acf`, the file Steam uses to know an
/// app is installed (fields as in the manifests on this machine).
pub fn app_manifest_text(plan: &InstallPlan, now: i64) -> String {
    let dir = plan.install_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut depots = String::new();
    for (m, _) in &plan.depots {
        depots.push_str(&format!(
            "\t\t\"{}\"\n\t\t{{\n\t\t\t\"manifest\"\t\t\"{}\"\n\t\t\t\"size\"\t\t\"{}\"\n\t\t}}\n",
            m.depot, m.gid, m.size
        ));
    }
    format!(
        "\"AppState\"\n{{\n\t\"appid\"\t\t\"{appid}\"\n\t\"universe\"\t\t\"1\"\n\t\"name\"\t\t\"{name}\"\n\t\"StateFlags\"\t\t\"4\"\n\t\"installdir\"\t\t\"{dir}\"\n\t\"LastUpdated\"\t\t\"{now}\"\n\t\"SizeOnDisk\"\t\t\"{size}\"\n\t\"buildid\"\t\t\"{build}\"\n\t\"BytesToDownload\"\t\t\"0\"\n\t\"BytesDownloaded\"\t\t\"0\"\n\t\"AutoUpdateBehavior\"\t\t\"0\"\n\t\"InstalledDepots\"\n\t{{\n{depots}\t}}\n}}\n",
        appid = plan.appid,
        name = vdf_escape(&plan.name),
        dir = vdf_escape(&dir),
        size = plan.size(),
        build = plan.build.unwrap_or(0),
    )
}

fn write_app_manifest(plan: &InstallPlan) -> Result<()> {
    let path = plan.library.join(format!("steamapps/appmanifest_{}.acf", plan.appid));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let tmp = path.with_extension("acf.part");
    std::fs::write(&tmp, app_manifest_text(plan, now)).and_then(|_| std::fs::rename(&tmp, &path)).map_err(|e| err(format!("{}: {e}", path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::parse_app_manifest;

    #[test]
    fn app_manifest_is_readable_by_our_own_parser() {
        let m = Manifest { depot: 391541, gid: 99, files: vec![], size: 1000, download: 500 };
        let plan = InstallPlan {
            appid: 391540,
            name: "UNDERTALE \"test\"".into(),
            build: Some(7),
            library: "/lib".into(),
            install_dir: "/lib/steamapps/common/Undertale".into(),
            depots: vec![(m, [0; 32])],
        };
        let text = app_manifest_text(&plan, 1);
        let parsed = parse_app_manifest(Path::new("a.acf"), &text).unwrap();
        assert_eq!(parsed.appid, 391540);
        assert_eq!(parsed.install_dir, "Undertale");
        assert_eq!(parsed.name, "UNDERTALE \"test\"");
        assert_eq!(parsed.size_on_disk, Some(1000));
        assert!(parsed.fully_installed());
    }

    #[test]
    fn symlinks_stay_inside() {
        assert!(inside(Path::new("/g"), "bin/a"));
        assert!(!inside(Path::new("/g"), "../etc/passwd"));
        assert!(!inside(Path::new("/g"), "/etc/passwd"));
    }
}
