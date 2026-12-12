//! Artwork cache: downloads store art into `~/.cache/hearth/art/` and makes
//! small capsule thumbnails so the library grid stays fast.
//!
//! Layout: `<root>/<provider>/<game id>/<slot>.<ext>`. Files are written to
//! a temporary name and renamed, so a crash never leaves half an image.
//! A changed URL (Steam adds `?t=<version>`) is handled by the database:
//! it clears the cached path and the art is fetched again.

use hearth_core::library::ArtJob;
use hearth_core::models::{ArtSlot, ProviderId};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Semaphore, mpsc};

/// Capsules are stored at this size (2:3), about 60 KB each.
pub const THUMB: (u32, u32) = (400, 600);
/// Largest image we accept.
const MAX_BYTES: usize = 25 * 1024 * 1024;
/// Parallel downloads; the Steam CDN is fine with this.
pub const PARALLEL: usize = 6;

#[derive(Debug, thiserror::Error)]
pub enum ArtError {
    #[error("HTTP client: {0}")]
    Client(String),
    #[error("cache directory {0}: {1}")]
    Dir(PathBuf, std::io::Error),
}

/// The result of fetching one piece of art.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Cached { path: PathBuf, size: Option<(u32, u32)> },
    /// The server says it does not exist (404/403/410): back off for days.
    Missing { status: u16 },
    /// Network or decode trouble: try again on the next sync.
    Failed(String),
}

#[derive(Clone)]
pub struct ArtCache {
    root: PathBuf,
    client: reqwest::Client,
}

impl ArtCache {
    pub fn new(root: &Path) -> Result<Self, ArtError> {
        std::fs::create_dir_all(root).map_err(|e| ArtError::Dir(root.into(), e))?;
        let client = reqwest::Client::builder()
            .user_agent(concat!("Hearth/", env!("CARGO_PKG_VERSION"), " (FreeBSD; game launcher)"))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| ArtError::Client(e.to_string()))?;
        Ok(Self { root: root.into(), client })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Where a slot of a game is stored (without extension).
    pub fn base_path(&self, provider: ProviderId, game: &str, slot: ArtSlot) -> PathBuf {
        // provider_game_id is an appid or a number; keep it to safe characters.
        let safe: String = game.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
        self.root.join(provider.as_str()).join(safe).join(slot.as_str())
    }

    /// Downloads one piece of art. Capsules are scaled to `THUMB`.
    pub async fn fetch(&self, provider: ProviderId, job: &ArtJob) -> Outcome {
        let resp = match self.client.get(&job.url).send().await {
            Ok(r) => r,
            Err(e) => return Outcome::Failed(e.to_string()),
        };
        let status = resp.status().as_u16();
        if matches!(status, 403 | 404 | 410) {
            return Outcome::Missing { status };
        }
        if !resp.status().is_success() {
            return Outcome::Failed(format!("HTTP {status}"));
        }
        if resp.content_length().is_some_and(|n| n as usize > MAX_BYTES) {
            return Outcome::Failed("image too large".into());
        }
        let ext = match resp.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()) {
            Some(t) if t.starts_with("image/png") => "png",
            Some(t) if t.starts_with("image/jpeg") => "jpg",
            Some(t) if t.starts_with("image/") => "img",
            // The CDN answers some missing files with an HTML page.
            _ => return Outcome::Missing { status },
        };
        let bytes = match resp.bytes().await {
            Ok(b) if b.len() <= MAX_BYTES => b,
            Ok(_) => return Outcome::Failed("image too large".into()),
            Err(e) => return Outcome::Failed(e.to_string()),
        };
        let base = self.base_path(provider, &job.provider_game_id, job.slot);
        let slot = job.slot;
        let ext = ext.to_owned();
        tokio::task::spawn_blocking(move || store(&base, slot, &ext, &bytes))
            .await
            .unwrap_or_else(|e| Outcome::Failed(e.to_string()))
    }

    /// Fetches `jobs` with `PARALLEL` downloads at a time; each result is
    /// sent on `done` as it finishes. Returns when all are done.
    pub async fn fetch_many(&self, jobs: Vec<ArtJob>, done: mpsc::UnboundedSender<(ArtJob, Outcome)>) {
        let gate = Arc::new(Semaphore::new(PARALLEL));
        let mut set = tokio::task::JoinSet::new();
        for job in jobs {
            let (cache, gate, done) = (self.clone(), gate.clone(), done.clone());
            set.spawn(async move {
                let Ok(_permit) = gate.acquire_owned().await else { return };
                let out = cache.fetch(job.provider, &job).await;
                let _ = done.send((job, out));
            });
        }
        while set.join_next().await.is_some() {}
    }

    /// Total size of the cache in bytes (doctor).
    pub fn size_on_disk(&self) -> u64 {
        fn walk(p: &Path) -> u64 {
            let Ok(rd) = std::fs::read_dir(p) else { return 0 };
            rd.filter_map(Result::ok)
                .map(|e| match e.file_type() {
                    Ok(t) if t.is_dir() => walk(&e.path()),
                    Ok(_) => e.metadata().map(|m| m.len()).unwrap_or(0),
                    Err(_) => 0,
                })
                .sum()
        }
        walk(&self.root)
    }
}

/// Where the greyscale copy of `art` lives: next to it, `<stem>.grey.<ext>`
/// (PNG stays PNG so logos keep their transparency; everything else is JPEG).
pub fn greyscale_path(art: &Path) -> PathBuf {
    let stem = art.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = if art.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) { "png" } else { "jpg" };
    art.with_file_name(format!("{stem}.grey.{ext}"))
}

/// Brightness of the grey copies (1.0 = same as the colour art).
const GREY_BRIGHTNESS: f32 = 0.8;

/// Makes (or refreshes, when the art is newer) a greyscale, slightly darker
/// copy of `art`, used for games that are not installed. Returns its path.
/// Blocking: call it from a blocking task.
pub fn greyscale(art: &Path) -> Result<PathBuf, String> {
    let out = greyscale_path(art);
    let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if let (Some(src), Some(dst)) = (mtime(art), mtime(&out))
        && dst >= src
    {
        return Ok(out);
    }
    let img = image::open(art).map_err(|e| format!("{}: {e}", art.display()))?;
    let mut grey = img.to_luma_alpha8();
    for p in grey.pixels_mut() {
        p.0[0] = (f32::from(p.0[0]) * GREY_BRIGHTNESS) as u8;
    }
    let tmp = out.with_extension("part");
    let written = if out.extension().is_some_and(|e| e == "png") {
        // RGBA, for the same reason as the JPEG below.
        image::DynamicImage::ImageLumaA8(grey).to_rgba8().save_with_format(&tmp, image::ImageFormat::Png).map_err(|e| e.to_string())
    } else {
        // JPEG has no alpha channel. Written as 3-channel RGB: the UI's image
        // loader did not show 1-channel (greyscale) JPEGs.
        let flat = image::DynamicImage::ImageLumaA8(grey).to_rgb8();
        std::fs::File::create(&tmp)
            .map_err(|e| e.to_string())
            .and_then(|f| image::codecs::jpeg::JpegEncoder::new_with_quality(std::io::BufWriter::new(f), 85).encode_image(&flat).map_err(|e| e.to_string()))
    };
    written.and_then(|()| std::fs::rename(&tmp, &out).map_err(|e| e.to_string())).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(out)
}

/// Writes the image (capsules scaled down) and returns where it went.
fn store(base: &Path, slot: ArtSlot, ext: &str, bytes: &[u8]) -> Outcome {
    let Some(dir) = base.parent() else { return Outcome::Failed("bad cache path".into()) };
    if let Err(e) = std::fs::create_dir_all(dir) {
        return Outcome::Failed(e.to_string());
    }
    let img = match image::load_from_memory(bytes) {
        Ok(i) => i,
        Err(e) => return Outcome::Failed(format!("not an image: {e}")),
    };
    let (path, data, size) = if slot == ArtSlot::Capsule {
        let thumb = img.resize_to_fill(THUMB.0, THUMB.1, image::imageops::FilterType::Lanczos3).to_rgb8();
        let mut out = std::io::Cursor::new(Vec::new());
        if let Err(e) = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88).encode_image(&thumb) {
            return Outcome::Failed(e.to_string());
        }
        (base.with_extension("jpg"), out.into_inner(), THUMB)
    } else {
        (base.with_extension(ext), bytes.to_vec(), (img.width(), img.height()))
    };
    let tmp = path.with_extension("part");
    if let Err(e) = std::fs::write(&tmp, &data).and_then(|_| std::fs::rename(&tmp, &path)) {
        let _ = std::fs::remove_file(&tmp);
        return Outcome::Failed(e.to_string());
    }
    Outcome::Cached { path, size: Some(size) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greyscale_copies_are_grey_and_cached() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("capsule.jpg");
        image::RgbImage::from_pixel(8, 12, image::Rgb([200, 40, 40])).save(&src).unwrap();
        let out = greyscale(&src).unwrap();
        assert_eq!(out, d.path().join("capsule.grey.jpg"));
        let g = image::open(&out).unwrap().to_rgb8();
        let px = g.get_pixel(4, 4).0;
        assert!(px[0].abs_diff(px[1]) <= 2 && px[1].abs_diff(px[2]) <= 2, "not grey: {px:?}");
        // Second call reuses the file.
        let before = std::fs::metadata(&out).unwrap().modified().unwrap();
        assert_eq!(greyscale(&src).unwrap(), out);
        assert_eq!(std::fs::metadata(&out).unwrap().modified().unwrap(), before);
        // PNG keeps PNG (transparency for logos).
        assert_eq!(greyscale_path(Path::new("/a/logo.png")), Path::new("/a/logo.grey.png"));
        assert!(greyscale(&d.path().join("missing.jpg")).is_err());
    }
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(w, h, image::Rgb([200, 40, 40]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    /// A one-shot HTTP server answering every request with `status`,
    /// `content_type` and `body`.
    async fn serve(status: u16, content_type: &'static str, body: Vec<u8>) -> String {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let body = body.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let _ = s.read(&mut buf).await;
                    let head = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = s.write_all(head.as_bytes()).await;
                    let _ = s.write_all(&body).await;
                });
            }
        });
        format!("http://{addr}/x")
    }

    fn job(slot: ArtSlot, url: String) -> ArtJob {
        ArtJob { game_id: 1, provider: ProviderId::Steam, provider_game_id: "1928420".into(), slot, url }
    }

    #[tokio::test]
    async fn capsules_become_thumbnails_and_others_stay_as_is() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ArtCache::new(dir.path()).unwrap();
        let url = serve(200, "image/png", png(600, 900)).await;
        let Outcome::Cached { path, size } = cache.fetch(ProviderId::Steam, &job(ArtSlot::Capsule, url.clone())).await else {
            panic!()
        };
        assert_eq!(size, Some(THUMB));
        assert!(path.ends_with("steam/1928420/capsule.jpg"));
        assert_eq!(image::image_dimensions(&path).unwrap(), THUMB);
        let Outcome::Cached { path, size } = cache.fetch(ProviderId::Steam, &job(ArtSlot::Logo, url)).await else { panic!() };
        assert!(path.ends_with("logo.png"));
        assert_eq!(size, Some((600, 900)));
        assert!(cache.size_on_disk() > 0);
    }

    #[tokio::test]
    async fn not_found_and_html_are_missing() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ArtCache::new(dir.path()).unwrap();
        let u404 = serve(404, "text/plain", b"no".to_vec()).await;
        let uhtml = serve(200, "text/html", b"<html>".to_vec()).await;
        assert_eq!(cache.fetch(ProviderId::Steam, &job(ArtSlot::Hero, u404)).await, Outcome::Missing { status: 404 });
        assert!(matches!(cache.fetch(ProviderId::Steam, &job(ArtSlot::Hero, uhtml)).await, Outcome::Missing { .. }));
    }

    #[tokio::test]
    async fn fetch_many_reports_every_job() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ArtCache::new(dir.path()).unwrap();
        let url = serve(200, "image/png", png(10, 10)).await;
        let jobs: Vec<ArtJob> = (0..10)
            .map(|i| ArtJob { game_id: i, provider: ProviderId::Steam, provider_game_id: i.to_string(), slot: ArtSlot::Icon, url: url.clone() })
            .collect();
        let (tx, mut rx) = mpsc::unbounded_channel();
        cache.fetch_many(jobs, tx).await;
        let mut n = 0;
        while let Ok((_, out)) = rx.try_recv() {
            assert!(matches!(out, Outcome::Cached { .. }));
            n += 1;
        }
        assert_eq!(n, 10);
    }

    #[test]
    fn ids_cannot_escape_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ArtCache::new(dir.path()).unwrap();
        let p = cache.base_path(ProviderId::Local, "../../etc", ArtSlot::Icon);
        assert!(p.starts_with(dir.path()) && !p.to_string_lossy().contains(".."));
    }
}
