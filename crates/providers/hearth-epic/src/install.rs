//! Installing, updating and verifying Epic games from a build manifest.
//!
//! Hearth's own downloader (no Epic launcher): chunks come from the CDN
//! base URLs of the build ([`crate::library::Build`]); each file is built
//! from its chunk parts into `<file>.hearthpart`, its SHA-1 is checked
//! against the manifest, then it is renamed into place. A stopped install
//! keeps every finished file, so starting again only redoes the rest.
//!
//! Chunks are fetched in the order files first need them, `pace.parallel`
//! at a time (`[downloads]` in the config), and kept in memory only while
//! later parts still need them (with a cap; a dropped chunk is fetched
//! again). The CDN source waits under the shared speed limit, and files are
//! pushed to disk every so often when "gentle on slow disks" is on.

use crate::manifest::{Chunk, Guid, Manifest, read_chunk, sha1_of};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hearth_core::pace::{Pace, RateLimit};
/// Chunks kept for later parts, at most (bytes).
const CACHE_CAP: usize = 768 << 20;
const PART: &str = "hearthpart";

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("downloading {what}: {why}")]
    Download { what: String, why: String },
    #[error("{0}")]
    Manifest(#[from] crate::manifest::ManifestError),
    #[error("stopped")]
    Cancelled,
    #[error("{0} is not a safe file name inside the game folder")]
    BadName(String),
    #[error("{file} came out different from Epic's build (SHA-1 mismatch)")]
    Mismatch { file: String },
}

type R<T> = Result<T, InstallError>;

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> InstallError + '_ {
    move |source| InstallError::Io { path: path.to_path_buf(), source }
}

/// What a check or install is doing (for a progress bar).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Reading files already on disk.
    Checking,
    Downloading,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub phase: Phase,
    pub done: u64,
    pub total: u64,
    pub files_done: usize,
    pub files_total: usize,
}

/// Safe path of a manifest file inside `dir` (no `..`, no absolute
/// paths, `\` read as `/`).
pub fn file_path(dir: &Path, name: &str) -> R<PathBuf> {
    let clean = name.replace('\\', "/");
    let mut p = dir.to_path_buf();
    for part in clean.split('/') {
        match part {
            "" | "." => {}
            ".." => return Err(InstallError::BadName(name.into())),
            s if s.contains('\0') => return Err(InstallError::BadName(name.into())),
            s => p.push(s),
        }
    }
    if p == dir {
        return Err(InstallError::BadName(name.into()));
    }
    Ok(p)
}

/// How thoroughly to look at files already on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    /// Present with the right size counts as good (fast: before installs,
    /// after a stop; finished files were SHA-1 checked when written).
    Size,
    /// Read every file and compare its SHA-1 (Verify / linking a folder).
    Full,
}

/// Indexes of manifest files that must be (re)written in `dir`.
pub fn check(m: &Manifest, dir: &Path, how: Check, cancel: &AtomicBool, progress: &mut dyn FnMut(Progress)) -> R<Vec<usize>> {
    let total = if how == Check::Full { m.install_size() } else { m.files.len() as u64 };
    let mut p = Progress { phase: Phase::Checking, done: 0, total, files_done: 0, files_total: m.files.len() };
    let mut need = Vec::new();
    let mut buf = vec![0u8; 1 << 20];
    for (i, f) in m.files.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(InstallError::Cancelled);
        }
        let path = file_path(dir, &f.name)?;
        let good = match std::fs::metadata(&path) {
            Ok(md) if md.is_file() && md.len() == f.size() => match how {
                Check::Size => true,
                Check::Full => {
                    use sha1::Digest;
                    let mut h = sha1::Sha1::new();
                    let mut file = std::fs::File::open(&path).map_err(io(&path))?;
                    loop {
                        if cancel.load(Ordering::Relaxed) {
                            return Err(InstallError::Cancelled);
                        }
                        let n = file.read(&mut buf).map_err(io(&path))?;
                        if n == 0 {
                            break;
                        }
                        h.update(&buf[..n]);
                        p.done += n as u64;
                        progress(p);
                    }
                    let got: [u8; 20] = h.finalize().into();
                    got == f.sha1
                }
            },
            _ => {
                if how == Check::Full {
                    p.done += f.size();
                }
                false
            }
        };
        if !good {
            need.push(i);
        }
        p.files_done += 1;
        if how == Check::Size {
            p.done += 1;
        }
        progress(p);
    }
    Ok(need)
}

/// Bytes to download for writing `files` (each chunk once).
pub fn download_size(m: &Manifest, files: &[usize]) -> u64 {
    let map = m.chunk_map();
    let mut seen = std::collections::HashSet::new();
    files
        .iter()
        .flat_map(|&i| m.files[i].parts.iter())
        .filter(|p| seen.insert(p.guid))
        .filter_map(|p| map.get(&p.guid))
        .map(|c| c.file_size.max(0) as u64)
        .sum()
}

/// Fetches chunks over HTTP from the build's CDNs (first that works).
#[derive(Clone)]
pub struct Cdn {
    pub http: reqwest::Client,
    pub base_urls: Arc<Vec<String>>,
    /// The speed limit shared with other downloads.
    pub limit: Arc<RateLimit>,
}

impl Cdn {
    async fn get(&self, m: &Manifest, c: &Chunk) -> R<Vec<u8>> {
        let path = m.chunk_path(c);
        let mut why = String::from("no download address");
        for attempt in 0..3 {
            for base in self.base_urls.iter() {
                match self.http.get(format!("{base}/{path}")).send().await {
                    Ok(r) if r.status().is_success() => match read_body(r, &self.limit).await {
                        Ok(b) => match read_chunk(&b, c) {
                            Ok(data) => return Ok(data),
                            Err(e) => why = e.to_string(),
                        },
                        Err(e) => why = e.to_string(),
                    },
                    Ok(r) => why = format!("HTTP {}", r.status().as_u16()),
                    Err(e) => why = e.to_string(),
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(500 * (attempt + 1))).await;
        }
        Err(InstallError::Download { what: format!("chunk {path}"), why })
    }
}

/// A response body, read whole, or piece by piece under `limit`.
async fn read_body(mut r: reqwest::Response, limit: &RateLimit) -> Result<Vec<u8>, reqwest::Error> {
    if limit.bytes_per_sec() == 0 {
        return Ok(r.bytes().await?.to_vec());
    }
    let mut out = Vec::with_capacity(r.content_length().unwrap_or(0).min(64 << 20) as usize);
    while let Some(piece) = r.chunk().await? {
        out.extend_from_slice(&piece);
        let wait = limit.delay(piece.len());
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }
    Ok(out)
}

/// Where chunks come from: the CDN, or (tests) anything else.
pub trait Source: Clone + Send + Sync + 'static {
    fn chunk(&self, m: Arc<Manifest>, c: Chunk) -> impl std::future::Future<Output = R<Vec<u8>>> + Send;
}

impl Source for Cdn {
    async fn chunk(&self, m: Arc<Manifest>, c: Chunk) -> R<Vec<u8>> {
        self.get(&m, &c).await
    }
}

/// Writes manifest `files` into `dir` from chunks of `src`.
pub async fn install<S: Source>(m: Arc<Manifest>, src: S, dir: &Path, files: &[usize], cancel: Arc<AtomicBool>, pace: &Pace, progress: &mut (dyn FnMut(Progress) + Send)) -> R<()> {
    use futures_util::StreamExt;
    std::fs::create_dir_all(dir).map_err(io(dir))?;
    let map: HashMap<Guid, Chunk> = m.chunks.iter().map(|c| (c.guid, c.clone())).collect();
    // First-use order and how often each chunk is still needed.
    let mut order: Vec<Guid> = Vec::new();
    let mut uses: HashMap<Guid, usize> = HashMap::new();
    for &i in files {
        for p in &m.files[i].parts {
            let n = uses.entry(p.guid).or_insert(0);
            if *n == 0 {
                order.push(p.guid);
            }
            *n += 1;
        }
    }
    for g in &order {
        if !map.contains_key(g) {
            return Err(InstallError::Manifest(crate::manifest::ManifestError::Damaged("a file needs a chunk that is not listed".into())));
        }
    }
    let total: u64 = order.iter().filter_map(|g| map.get(g)).map(|c| c.file_size.max(0) as u64).sum();
    let mut p = Progress { phase: Phase::Downloading, done: 0, total, files_done: 0, files_total: files.len() };
    progress(p);

    let fetches = {
        let (m, src, map, cancel) = (m.clone(), src.clone(), map.clone(), cancel.clone());
        futures_util::stream::iter(order.clone())
            .map(move |g| {
                let (m, src, c, cancel) = (m.clone(), src.clone(), map[&g].clone(), cancel.clone());
                async move {
                    if cancel.load(Ordering::Relaxed) {
                        return (g, Err(InstallError::Cancelled));
                    }
                    (g, src.chunk(m, c).await)
                }
            })
            .buffered(pace.parallel.max(1))
    };
    tokio::pin!(fetches);
    let mut pending: VecDeque<Guid> = order.into();
    let mut cache: HashMap<Guid, Arc<Vec<u8>>> = HashMap::new();
    let mut cached_bytes = 0usize;

    for &i in files {
        let f = &m.files[i];
        let dest = file_path(dir, &f.name)?;
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(io(parent))?;
        }
        let tmp = dest.with_file_name(format!("{}.{PART}", dest.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()));
        let mut out = std::io::BufWriter::with_capacity(4 << 20, std::fs::File::create(&tmp).map_err(io(&tmp))?);
        let mut written = 0u64;
        use sha1::Digest;
        let mut h = sha1::Sha1::new();
        for part in &f.parts {
            if cancel.load(Ordering::Relaxed) {
                drop(out);
                let _ = std::fs::remove_file(&tmp);
                return Err(InstallError::Cancelled);
            }
            let data = match cache.get(&part.guid) {
                Some(d) => d.clone(),
                None => {
                    // Not cached: it is the next in first-use order, or it
                    // was dropped by the cap and is fetched again.
                    let d = if pending.front() == Some(&part.guid) {
                        pending.pop_front();
                        let (g, r) = fetches.next().await.expect("one fetch per pending chunk");
                        debug_assert_eq!(g, part.guid);
                        let d = Arc::new(r?);
                        p.done += map[&g].file_size.max(0) as u64;
                        progress(p);
                        d
                    } else {
                        Arc::new(src.chunk(m.clone(), map[&part.guid].clone()).await?)
                    };
                    if uses[&part.guid] > 1 && cached_bytes + d.len() <= CACHE_CAP {
                        cached_bytes += d.len();
                        cache.insert(part.guid, d.clone());
                    }
                    d
                }
            };
            let end = part.offset as usize + part.size as usize;
            let bytes = data.get(part.offset as usize..end).ok_or_else(|| InstallError::Mismatch { file: f.name.clone() })?;
            h.update(bytes);
            out.write_all(bytes).map_err(io(&tmp))?;
            written += bytes.len() as u64;
            // Gentle on slow disks: wait until this much is on the disk.
            if pace.sync_due(written, bytes.len() as u64) {
                out.flush().map_err(io(&tmp))?;
                out.get_ref().sync_data().map_err(io(&tmp))?;
            }
            let left = uses.get_mut(&part.guid).expect("counted");
            *left -= 1;
            if *left == 0
                && let Some(d) = cache.remove(&part.guid)
            {
                cached_bytes -= d.len();
            }
        }
        out.flush().map_err(io(&tmp))?;
        drop(out);
        let got: [u8; 20] = h.finalize().into();
        if got != f.sha1 && f.sha1 != [0; 20] {
            let _ = std::fs::remove_file(&tmp);
            return Err(InstallError::Mismatch { file: f.name.clone() });
        }
        if f.flags & 0x4 != 0 {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755));
        }
        std::fs::rename(&tmp, &dest).map_err(io(&dest))?;
        p.files_done += 1;
        progress(p);
    }
    Ok(())
}

/// Files of an `old` build that the `new` one no longer has (to delete
/// after an update).
pub fn removed_files<'a>(old: &'a Manifest, new: &Manifest) -> Vec<&'a str> {
    let keep: std::collections::HashSet<String> = new.files.iter().map(|f| f.name.to_lowercase()).collect();
    old.files.iter().filter(|f| !keep.contains(&f.name.to_lowercase())).map(|f| f.name.as_str()).collect()
}

/// Leftover `.hearthpart` files of a stopped install (deleted on cancel).
pub fn leftovers(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == PART) {
                out.push(p);
            }
        }
    }
    out
}

/// SHA-1 of a whole file (tests and spot checks).
pub fn file_sha1(path: &Path) -> std::io::Result<[u8; 20]> {
    Ok(sha1_of(&std::fs::read(path)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::tests::{chunk_file, sample};
    use std::sync::Mutex;

    /// Serves chunk files from memory and counts requests.
    #[derive(Clone)]
    struct Mem {
        files: Arc<HashMap<Guid, Vec<u8>>>,
        asked: Arc<Mutex<Vec<Guid>>>,
        fail: Arc<AtomicBool>,
    }

    impl Source for Mem {
        async fn chunk(&self, _m: Arc<Manifest>, c: Chunk) -> R<Vec<u8>> {
            self.asked.lock().unwrap().push(c.guid);
            if self.fail.load(Ordering::Relaxed) {
                return Err(InstallError::Download { what: "chunk".into(), why: "offline".into() });
            }
            Ok(read_chunk(&self.files[&c.guid], &c)?)
        }
    }

    fn setup() -> (Arc<Manifest>, Mem) {
        let (a, b) = (b"HELLOWORLD".to_vec(), b"!?".to_vec());
        let (_, m) = sample(&a, &b);
        let files: HashMap<Guid, Vec<u8>> = [(m.chunks[0].guid, chunk_file(m.chunks[0].guid, &a, true)), (m.chunks[1].guid, chunk_file(m.chunks[1].guid, &b, true))].into();
        (Arc::new(m), Mem { files: Arc::new(files), asked: Default::default(), fail: Default::default() })
    }

    #[tokio::test]
    async fn installs_checks_and_repairs() {
        let (m, src) = setup();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Sugar");
        let no = AtomicBool::new(false);
        let all: Vec<usize> = (0..m.files.len()).collect();
        assert_eq!(check(&m, &root, Check::Size, &no, &mut |_| {}).unwrap(), all);
        assert_eq!(download_size(&m, &all), 300);
        let mut last = None;
        install(m.clone(), src.clone(), &root, &all, Arc::new(AtomicBool::new(false)), &Pace::unlimited(8), &mut |p| last = Some(p)).await.unwrap();
        assert_eq!(std::fs::read(root.join("Bin/Game.exe")).unwrap(), b"HEL!?");
        assert_eq!(std::fs::read(root.join("Data/ä.txt")).unwrap(), b"LOWORLD");
        let last = last.unwrap();
        assert_eq!((last.files_done, last.done, last.total), (2, 300, 300));
        // Chunk A serves both files but is downloaded once.
        assert_eq!(src.asked.lock().unwrap().len(), 2);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(root.join("Bin/Game.exe")).unwrap().permissions().mode() & 0o111, 0o111);
        assert!(check(&m, &root, Check::Full, &no, &mut |_| {}).unwrap().is_empty());
        assert!(leftovers(&root).is_empty());

        // Same size but changed bytes: only a full check notices.
        std::fs::write(root.join("Data/ä.txt"), b"LOWORLX").unwrap();
        assert!(check(&m, &root, Check::Size, &no, &mut |_| {}).unwrap().is_empty());
        assert_eq!(check(&m, &root, Check::Full, &no, &mut |_| {}).unwrap(), [1]);
        install(m.clone(), src, &root, &[1], Arc::new(AtomicBool::new(false)), &Pace::unlimited(8), &mut |_| {}).await.unwrap();
        assert!(check(&m, &root, Check::Full, &no, &mut |_| {}).unwrap().is_empty());
    }

    #[tokio::test]
    async fn failures_leave_no_half_files() {
        let (m, src) = setup();
        let dir = tempfile::tempdir().unwrap();
        src.fail.store(true, Ordering::Relaxed);
        let r = install(m.clone(), src.clone(), dir.path(), &[0, 1], Arc::new(AtomicBool::new(false)), &Pace::unlimited(8), &mut |_| {}).await;
        assert!(matches!(r, Err(InstallError::Download { .. })));
        assert!(!dir.path().join("Bin/Game.exe").exists());
        let r = install(m.clone(), src, dir.path(), &[0, 1], Arc::new(AtomicBool::new(true)), &Pace::unlimited(8), &mut |_| {}).await;
        assert!(matches!(r, Err(InstallError::Cancelled)));
        assert!(leftovers(dir.path()).is_empty());
    }

    #[test]
    fn names_stay_inside_the_folder() {
        let d = Path::new("/games/Sugar");
        assert_eq!(file_path(d, "Bin\\Game.exe").unwrap(), Path::new("/games/Sugar/Bin/Game.exe"));
        assert!(file_path(d, "../evil").is_err());
        assert!(file_path(d, "a/../../evil").is_err());
        assert_eq!(file_path(d, "/abs/x").unwrap(), Path::new("/games/Sugar/abs/x"));
        assert!(file_path(d, "").is_err());
    }

    #[test]
    fn removed_files_after_update() {
        let (_, old) = sample(b"HELLOWORLD", b"!?");
        let mut new = old.clone();
        new.files.truncate(1);
        assert_eq!(removed_files(&old, &new), ["Data/ä.txt"]);
    }
}
