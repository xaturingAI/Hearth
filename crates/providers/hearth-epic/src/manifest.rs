//! Epic build manifests: which files a build has and which chunks hold
//! their bytes.
//!
//! Format facts from Legendary (`legendary/models/manifest.py`,
//! `models/chunk.py`, `core.py` `get_cdn_urls`/`get_cdn_manifest`; GPL-3.0,
//! read for facts only, written fresh here):
//! - header: magic `0x44BEC00C`, header size, uncompressed size, compressed
//!   size, SHA-1 of the body, `stored_as` (bit 0 zlib, bit 1 encrypted),
//!   version; version ≥ 22 adds a secret GUID and a 16-byte tag;
//! - body: meta, chunk data list (columns: GUIDs, rolling hashes, SHA-1s,
//!   group numbers, window sizes, file sizes; ≥ 22 adds secret GUIDs,
//!   compressed window sizes, tags), file manifest list (columns: names,
//!   symlink targets, SHA-1s, flags, install tags, chunk parts; v1 MD5 +
//!   MIME, v2 SHA-256), custom fields;
//! - strings: i32 length, negative = UTF-16 (length in characters, with
//!   terminator);
//! - chunk path: `ChunksV4/{group:02}/{hash:016X}_{guid as 4×%08X}.chunk`
//!   (V3 from version 6, V4 from 15, V5 with a secret part from 22).
//!
//! Encrypted manifests (bit 1) are refused with a clear error for now.

use std::collections::HashMap;

pub const MAGIC: u32 = 0x44BE_C00C;
pub const CHUNK_MAGIC: u32 = 0xB1FE_3AA2;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ManifestError {
    #[error("not an Epic manifest")]
    NotAManifest,
    #[error("the manifest ends too early ({0})")]
    Short(&'static str),
    #[error("the manifest is damaged: {0}")]
    Damaged(String),
    #[error("this game uses an encrypted manifest, which Hearth cannot read yet")]
    Encrypted,
    #[error("this game only has an old JSON manifest, which Hearth cannot read yet")]
    Json,
}

type R<T> = Result<T, ManifestError>;

/// A chunk's id: four little-endian u32 words.
pub type Guid = [u32; 4];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub guid: Guid,
    pub hash: u64,
    pub sha1: [u8; 20],
    pub group: u8,
    /// Uncompressed size.
    pub window_size: u32,
    /// Download size.
    pub file_size: i64,
    /// Version ≥ 22: the key id of an encrypted chunk; all zero = plain.
    pub secret_guid: Guid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkPart {
    pub guid: Guid,
    /// Where in the uncompressed chunk the bytes start.
    pub offset: u32,
    pub size: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    /// Path inside the install folder, `/`-separated as Epic writes it.
    pub name: String,
    pub sha1: [u8; 20],
    /// Bit 0 read-only, bit 1 compressed, bit 2 executable.
    pub flags: u8,
    pub install_tags: Vec<String>,
    pub parts: Vec<ChunkPart>,
}

impl File {
    pub fn size(&self) -> u64 {
        self.parts.iter().map(|p| p.size as u64).sum()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub version: u32,
    pub feature_level: u32,
    pub app_name: String,
    pub build_version: String,
    pub launch_exe: String,
    pub launch_command: String,
    pub prereq_ids: Vec<String>,
    pub prereq_name: String,
    pub prereq_path: String,
    pub prereq_args: String,
    pub chunks: Vec<Chunk>,
    pub files: Vec<File>,
    pub custom: HashMap<String, String>,
}

impl Manifest {
    /// Bytes on disk once installed.
    pub fn install_size(&self) -> u64 {
        self.files.iter().map(File::size).sum()
    }

    /// Bytes to download for a fresh install.
    pub fn download_size(&self) -> u64 {
        self.chunks.iter().map(|c| c.file_size.max(0) as u64).sum()
    }

    pub fn chunk_dir(&self) -> &'static str {
        chunk_dir(self.feature_level)
    }

    /// The chunk's path under the CDN base URL. Version ≥ 22 (Legendary
    /// `ChunkInfo.path`): `ChunksV5/{secret or "plain"}/{group}/{hash}_{guid}`
    /// with URL-safe unpadded base64 of the little-endian bytes.
    pub fn chunk_path(&self, c: &Chunk) -> String {
        if self.feature_level >= 22 {
            let le = |g: &Guid| g.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
            let secret = if c.secret_guid == [0; 4] { "plain".to_owned() } else { b64url(&le(&c.secret_guid)) };
            return format!("{}/{secret}/{:02}/{}_{}.chunk", self.chunk_dir(), c.group, b64url(&c.hash.to_le_bytes()), b64url(&le(&c.guid)));
        }
        format!("{}/{:02}/{:016X}_{:08X}{:08X}{:08X}{:08X}.chunk", self.chunk_dir(), c.group, c.hash, c.guid[0], c.guid[1], c.guid[2], c.guid[3])
    }

    /// Chunks by GUID.
    pub fn chunk_map(&self) -> HashMap<Guid, &Chunk> {
        self.chunks.iter().map(|c| (c.guid, c)).collect()
    }
}

/// URL-safe base64 without padding.
fn b64url(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        let k = c.len() + 1;
        for i in 0..k {
            out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

/// SHA-1 of `data`.
pub fn sha1_of(data: &[u8]) -> [u8; 20] {
    use sha1::Digest;
    sha1::Sha1::digest(data).into()
}

/// Folder name of chunks for a manifest version (Legendary `get_chunk_dir`).
pub fn chunk_dir(version: u32) -> &'static str {
    match version {
        22.. => "ChunksV5",
        15.. => "ChunksV4",
        6.. => "ChunksV3",
        3.. => "ChunksV2",
        _ => "Chunks",
    }
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(b: &'a [u8]) -> Self {
        Reader { b, at: 0 }
    }
    fn take(&mut self, n: usize, what: &'static str) -> R<&'a [u8]> {
        let end = self.at.checked_add(n).filter(|e| *e <= self.b.len()).ok_or(ManifestError::Short(what))?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn u8(&mut self, w: &'static str) -> R<u8> {
        Ok(self.take(1, w)?[0])
    }
    fn u32(&mut self, w: &'static str) -> R<u32> {
        Ok(u32::from_le_bytes(self.take(4, w)?.try_into().expect("4 bytes")))
    }
    fn i32(&mut self, w: &'static str) -> R<i32> {
        Ok(i32::from_le_bytes(self.take(4, w)?.try_into().expect("4 bytes")))
    }
    fn u64(&mut self, w: &'static str) -> R<u64> {
        Ok(u64::from_le_bytes(self.take(8, w)?.try_into().expect("8 bytes")))
    }
    fn i64(&mut self, w: &'static str) -> R<i64> {
        Ok(i64::from_le_bytes(self.take(8, w)?.try_into().expect("8 bytes")))
    }
    fn guid(&mut self, w: &'static str) -> R<Guid> {
        Ok([self.u32(w)?, self.u32(w)?, self.u32(w)?, self.u32(w)?])
    }
    fn sha1(&mut self, w: &'static str) -> R<[u8; 20]> {
        Ok(self.take(20, w)?.try_into().expect("20 bytes"))
    }
    /// Count of a list, checked against what is left so a damaged count
    /// cannot ask for gigabytes.
    fn count(&mut self, min_item: usize, w: &'static str) -> R<usize> {
        let n = self.u32(w)? as usize;
        if n.saturating_mul(min_item) > self.b.len() - self.at {
            return Err(ManifestError::Damaged(format!("{w}: {n} entries cannot fit")));
        }
        Ok(n)
    }
    fn fstring(&mut self, w: &'static str) -> R<String> {
        let len = self.i32(w)?;
        match len {
            0 => Ok(String::new()),
            n if n > 0 => {
                let raw = self.take(n as usize, w)?;
                Ok(String::from_utf8_lossy(&raw[..raw.len() - 1]).into_owned())
            }
            n => {
                let chars = n.unsigned_abs() as usize;
                let raw = self.take(chars * 2, w)?;
                let units: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
                Ok(String::from_utf16_lossy(&units[..units.len().saturating_sub(1)]))
            }
        }
    }
    /// Moves to the end of a section that declared its own size.
    fn end_section(&mut self, start: usize, size: u32) -> R<()> {
        let end = start + size as usize;
        if end > self.b.len() || end < self.at {
            return Err(ManifestError::Damaged("a section is longer than its declared size".into()));
        }
        self.at = end;
        Ok(())
    }
}

/// Bytes in Epic's JSON manifests: each byte as three decimal digits
/// (Legendary `json_manifest.py` `blob_to_num`, little-endian numbers).
fn blob_bytes(s: &str) -> R<Vec<u8>> {
    if !s.len().is_multiple_of(3) {
        return Err(ManifestError::Damaged(format!("bad number blob {s:?}")));
    }
    s.as_bytes()
        .chunks(3)
        .map(|c| std::str::from_utf8(c).ok().and_then(|t| t.parse::<u8>().ok()).ok_or_else(|| ManifestError::Damaged(format!("bad number blob {s:?}"))))
        .collect()
}

/// A little-endian number blob (at most 16 bytes).
fn blob(s: &str) -> R<u128> {
    let b = blob_bytes(s)?;
    if b.len() > 16 {
        return Err(ManifestError::Damaged(format!("number blob too long {s:?}")));
    }
    Ok(b.iter().enumerate().fold(0u128, |n, (i, v)| n | (*v as u128) << (8 * i)))
}

/// A GUID in JSON manifests: 32 hex digits, four big-endian words.
fn json_guid(s: &str) -> R<Guid> {
    if s.len() != 32 {
        return Err(ManifestError::Damaged(format!("bad GUID {s:?}")));
    }
    let w = |i: usize| u32::from_str_radix(&s[i * 8..i * 8 + 8], 16).map_err(|_| ManifestError::Damaged(format!("bad GUID {s:?}")));
    Ok([w(0)?, w(1)?, w(2)?, w(3)?])
}

/// Reads an old JSON manifest (Legendary `JSONManifest`): numbers are
/// [`blob`]s, chunks are 1 MiB windows.
fn parse_json(data: &[u8]) -> R<Manifest> {
    use serde_json::Value;
    let v: Value = serde_json::from_slice(data).map_err(|e| ManifestError::Damaged(format!("JSON: {e}")))?;
    let st = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let version = blob(v.get("ManifestFileVersion").and_then(Value::as_str).unwrap_or("013000000000"))? as u32;
    let map = |k: &str| v.get(k).and_then(Value::as_object).cloned().unwrap_or_default();
    let (sizes, hashes, shas, groups) = (map("ChunkFilesizeList"), map("ChunkHashList"), map("ChunkShaList"), map("DataGroupList"));
    let mut chunks = Vec::with_capacity(sizes.len());
    for (g, size) in &sizes {
        let get = |m: &serde_json::Map<String, Value>| m.get(g).and_then(Value::as_str).map(str::to_owned).ok_or_else(|| ManifestError::Damaged(format!("chunk {g} is missing a field")));
        let sha_hex = get(&shas)?;
        let mut sha1 = [0u8; 20];
        if sha_hex.len() == 40 {
            for (i, b) in sha1.iter_mut().enumerate() {
                *b = u8::from_str_radix(&sha_hex[i * 2..i * 2 + 2], 16).map_err(|_| ManifestError::Damaged("bad chunk SHA-1".into()))?;
            }
        }
        chunks.push(Chunk {
            guid: json_guid(g)?,
            hash: blob(&get(&hashes)?)? as u64,
            sha1,
            group: blob(&get(&groups)?)? as u8,
            window_size: 1 << 20,
            file_size: blob(size.as_str().unwrap_or("000"))? as i64,
            secret_guid: [0; 4],
        });
    }
    let mut files = Vec::new();
    for f in v.get("FileManifestList").and_then(Value::as_array).into_iter().flatten() {
        let s = |k: &str| f.get(k).and_then(Value::as_str).unwrap_or("");
        let flag = |k: &str| f.get(k).and_then(Value::as_bool).unwrap_or(false) as u8;
        // The SHA-1 as 20 blob bytes (Legendary: to_bytes(20, 'little')).
        let mut sha1 = [0u8; 20];
        for (d, v) in sha1.iter_mut().zip(blob_bytes(s("FileHash"))?) {
            *d = v;
        }
        let mut parts = Vec::new();
        for p in f.get("FileChunkParts").and_then(Value::as_array).into_iter().flatten() {
            let ps = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or("");
            parts.push(ChunkPart { guid: json_guid(ps("Guid"))?, offset: blob(ps("Offset"))? as u32, size: blob(ps("Size"))? as u32 });
        }
        files.push(File {
            name: s("Filename").to_owned(),
            sha1,
            flags: flag("bIsReadOnly") | flag("bIsCompressed") << 1 | flag("bIsUnixExecutable") << 2,
            install_tags: f.get("InstallTags").and_then(Value::as_array).into_iter().flatten().filter_map(|t| t.as_str().map(str::to_owned)).collect(),
            parts,
        });
    }
    let custom = v.get("CustomFields").and_then(Value::as_object).map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned()))).collect()).unwrap_or_default();
    let m = Manifest {
        version,
        feature_level: version,
        app_name: st("AppNameString"),
        build_version: st("BuildVersionString"),
        launch_exe: st("LaunchExeString"),
        launch_command: st("LaunchCommand"),
        prereq_ids: v.get("PrereqIds").and_then(Value::as_array).into_iter().flatten().filter_map(|t| t.as_str().map(str::to_owned)).collect(),
        prereq_name: st("PrereqName"),
        prereq_path: st("PrereqPath"),
        prereq_args: st("PrereqArgs"),
        chunks,
        files,
        custom,
    };
    check_parts(&m)?;
    Ok(m)
}

fn check_parts(m: &Manifest) -> R<()> {
    let map: HashMap<Guid, u32> = m.chunks.iter().map(|c| (c.guid, c.window_size)).collect();
    for f in &m.files {
        for p in &f.parts {
            match map.get(&p.guid) {
                Some(w) if p.offset as u64 + p.size as u64 <= *w as u64 => {}
                Some(_) => return Err(ManifestError::Damaged(format!("{}: a part is outside its chunk", f.name))),
                None => return Err(ManifestError::Damaged(format!("{}: refers to a chunk that is not listed", f.name))),
            }
        }
    }
    Ok(())
}

/// Reads a manifest as downloaded from Epic's CDN (binary or old JSON).
pub fn parse(data: &[u8]) -> R<Manifest> {
    if data.first() == Some(&b'{') {
        return parse_json(data);
    }
    let mut h = Reader::new(data);
    if h.u32("magic").map_err(|_| ManifestError::NotAManifest)? != MAGIC {
        return Err(ManifestError::NotAManifest);
    }
    let header_size = h.u32("header")?;
    let size_uncompressed = h.u32("header")?;
    let _size_compressed = h.u32("header")?;
    let sha = h.sha1("header")?;
    let stored_as = h.u8("header")?;
    let version = h.u32("header")?;
    if stored_as & 0x2 != 0 {
        return Err(ManifestError::Encrypted);
    }
    if (header_size as usize) > data.len() {
        return Err(ManifestError::Short("header"));
    }
    let raw = &data[header_size as usize..];
    let body: Vec<u8> = if stored_as & 0x1 != 0 {
        use std::io::Read;
        let mut out = Vec::with_capacity(size_uncompressed.min(512 << 20) as usize);
        flate2::read::ZlibDecoder::new(raw).read_to_end(&mut out).map_err(|e| ManifestError::Damaged(format!("unpacking: {e}")))?;
        let got: [u8; 20] = sha1_of(&out);
        if got != sha {
            return Err(ManifestError::Damaged("SHA-1 of the manifest body does not match".into()));
        }
        out
    } else {
        raw.to_vec()
    };
    let mut r = Reader::new(&body);

    // Meta.
    let start = r.at;
    let meta_size = r.u32("meta")?;
    let data_version = r.u8("meta")?;
    let feature_level = r.u32("meta")?;
    let _is_file_data = r.u8("meta")?;
    let _app_id = r.u32("meta")?;
    let app_name = r.fstring("meta")?;
    let build_version = r.fstring("meta")?;
    let launch_exe = r.fstring("meta")?;
    let launch_command = r.fstring("meta")?;
    let n = r.count(4, "prerequisites")?;
    let mut prereq_ids = Vec::with_capacity(n);
    for _ in 0..n {
        prereq_ids.push(r.fstring("meta")?);
    }
    let prereq_name = r.fstring("meta")?;
    let prereq_path = r.fstring("meta")?;
    let prereq_args = r.fstring("meta")?;
    if data_version >= 1 {
        let _build_id = r.fstring("meta")?;
    }
    if data_version >= 2 {
        let _uninstall_path = r.fstring("meta")?;
        let _uninstall_args = r.fstring("meta")?;
    }
    r.end_section(start, meta_size)?;

    // Chunk data list (column by column).
    let start = r.at;
    let cdl_size = r.u32("chunk list")?;
    let _cdl_version = r.u8("chunk list")?;
    let n = r.count(16 + 8 + 20 + 1 + 4 + 8, "chunk list")?;
    let mut chunks: Vec<Chunk> = (0..n).map(|_| Chunk { guid: [0; 4], hash: 0, sha1: [0; 20], group: 0, window_size: 0, file_size: 0, secret_guid: [0; 4] }).collect();
    for c in &mut chunks {
        c.guid = r.guid("chunk guids")?;
    }
    for c in &mut chunks {
        c.hash = r.u64("chunk hashes")?;
    }
    for c in &mut chunks {
        c.sha1 = r.sha1("chunk sha1s")?;
    }
    for c in &mut chunks {
        c.group = r.u8("chunk groups")?;
    }
    for c in &mut chunks {
        c.window_size = r.u32("chunk sizes")?;
    }
    for c in &mut chunks {
        c.file_size = r.i64("chunk download sizes")?;
    }
    // Version ≥ 22 (by feature level): secret GUIDs, compressed window
    // sizes, encryption tags.
    if feature_level >= 22 {
        for c in &mut chunks {
            c.secret_guid = r.guid("chunk secret guids")?;
        }
    }
    r.end_section(start, cdl_size)?;

    // File manifest list.
    let start = r.at;
    let fml_size = r.u32("file list")?;
    let fml_version = r.u8("file list")?;
    let n = r.count(4 + 4 + 20 + 1 + 4 + 4, "file list")?;
    let mut files: Vec<File> = (0..n).map(|_| File { name: String::new(), sha1: [0; 20], flags: 0, install_tags: Vec::new(), parts: Vec::new() }).collect();
    for f in &mut files {
        f.name = r.fstring("file names")?;
    }
    for _ in 0..n {
        let _symlink = r.fstring("symlinks")?;
    }
    for f in &mut files {
        f.sha1 = r.sha1("file sha1s")?;
    }
    for f in &mut files {
        f.flags = r.u8("file flags")?;
    }
    for f in &mut files {
        let k = r.count(4, "install tags")?;
        for _ in 0..k {
            f.install_tags.push(r.fstring("install tags")?);
        }
    }
    for f in &mut files {
        let k = r.count(28, "chunk parts")?;
        for _ in 0..k {
            let s = r.at;
            let size = r.u32("chunk part")?;
            let guid = r.guid("chunk part")?;
            let offset = r.u32("chunk part")?;
            let psize = r.u32("chunk part")?;
            if size >= 28 {
                r.at = s + size as usize;
            }
            f.parts.push(ChunkPart { guid, offset, size: psize });
        }
    }
    let _ = fml_version;
    r.end_section(start, fml_size)?;

    // Custom fields.
    let mut custom = HashMap::new();
    if r.at < body.len() {
        let start = r.at;
        let cf_size = r.u32("custom fields")?;
        let _v = r.u8("custom fields")?;
        let n = r.count(8, "custom fields")?;
        let keys: Vec<String> = (0..n).map(|_| r.fstring("custom fields")).collect::<R<_>>()?;
        let values: Vec<String> = (0..n).map(|_| r.fstring("custom fields")).collect::<R<_>>()?;
        custom = keys.into_iter().zip(values).collect();
        r.end_section(start, cf_size)?;
    }

    let m = Manifest {
        version,
        feature_level: feature_level.max(version),
        app_name,
        build_version,
        launch_exe,
        launch_command,
        prereq_ids,
        prereq_name,
        prereq_path,
        prereq_args,
        chunks,
        files,
        custom,
    };
    // Every file part must point at a listed chunk, inside its size.
    check_parts(&m)?;
    Ok(m)
}

/// A downloaded chunk file, unpacked: its uncompressed bytes, checked
/// against the SHA-1 the manifest lists.
pub fn read_chunk(data: &[u8], expected: &Chunk) -> R<Vec<u8>> {
    let mut r = Reader::new(data);
    if r.u32("chunk")? != CHUNK_MAGIC {
        return Err(ManifestError::Damaged("not a chunk file".into()));
    }
    let _header_version = r.u32("chunk")?;
    let header_size = r.u32("chunk")?;
    let compressed_size = r.u32("chunk")?;
    let guid = r.guid("chunk")?;
    let _hash = r.u64("chunk")?;
    let stored_as = r.u8("chunk")?;
    // Header v4 adds a secret GUID and a tag; only encrypted chunks
    // (bit 1) need them, and those are refused.
    if stored_as & 0x2 != 0 {
        return Err(ManifestError::Encrypted);
    }
    if guid != expected.guid {
        return Err(ManifestError::Damaged("the CDN sent a different chunk".into()));
    }
    if (header_size as usize) > data.len() {
        return Err(ManifestError::Short("chunk header"));
    }
    let raw = data.get(header_size as usize..header_size as usize + compressed_size as usize).ok_or(ManifestError::Short("chunk data"))?;
    let out = if stored_as & 0x1 != 0 {
        use std::io::Read;
        let mut out = Vec::with_capacity(expected.window_size as usize);
        flate2::read::ZlibDecoder::new(raw).read_to_end(&mut out).map_err(|e| ManifestError::Damaged(format!("unpacking a chunk: {e}")))?;
        out
    } else {
        raw.to_vec()
    };
    if expected.sha1 != [0; 20] && sha1_of(&out) != expected.sha1 {
        return Err(ManifestError::Damaged("a chunk's SHA-1 does not match".into()));
    }
    Ok(out)
}

/// Where a build's manifest is and where its chunks are
/// (`launcher/api/public/assets/v2/...` answer, Legendary `get_cdn_urls`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locations {
    /// Manifest URLs with their query parameters, to try in order.
    pub manifest_urls: Vec<String>,
    /// Chunk base URLs (each manifest URL without its file name).
    pub base_urls: Vec<String>,
    /// SHA-1 (hex) of the manifest file.
    pub hash: String,
}

/// Reads the assets v2 answer.
pub fn locations(answer: &serde_json::Value) -> R<Locations> {
    let el = answer.pointer("/elements/0").ok_or_else(|| ManifestError::Damaged("Epic sent no build for this game".into()))?;
    let hash = el.get("hash").and_then(|v| v.as_str()).unwrap_or_default().to_ascii_lowercase();
    let mut manifest_urls = Vec::new();
    let mut base_urls = Vec::new();
    for m in el.get("manifests").and_then(|v| v.as_array()).into_iter().flatten() {
        let Some(uri) = m.get("uri").and_then(|v| v.as_str()) else { continue };
        if let Some((base, _)) = uri.rsplit_once('/')
            && !base_urls.iter().any(|b| b == base)
        {
            base_urls.push(base.to_owned());
        }
        let params: Vec<String> = m
            .get("queryParams")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|p| Some(format!("{}={}", p.get("name")?.as_str()?, p.get("value")?.as_str()?)))
            .collect();
        manifest_urls.push(if params.is_empty() { uri.to_owned() } else { format!("{uri}?{}", params.join("&")) });
    }
    if manifest_urls.is_empty() {
        return Err(ManifestError::Damaged("Epic sent no manifest address".into()));
    }
    Ok(Locations { manifest_urls, base_urls, hash })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    fn fstr(out: &mut Vec<u8>, s: &str) {
        if s.is_empty() {
            out.extend(0i32.to_le_bytes());
        } else if s.is_ascii() {
            out.extend(((s.len() + 1) as i32).to_le_bytes());
            out.extend(s.as_bytes());
            out.push(0);
        } else {
            let u: Vec<u16> = s.encode_utf16().collect();
            out.extend((-((u.len() + 1) as i32)).to_le_bytes());
            for c in u {
                out.extend(c.to_le_bytes());
            }
            out.extend([0, 0]);
        }
    }

    fn section(out: &mut Vec<u8>, body: Vec<u8>) {
        out.extend(((body.len() + 4) as u32).to_le_bytes());
        out.extend(body);
    }

    /// A small valid manifest: two files over two chunks.
    pub(crate) fn sample(chunk_a: &[u8], chunk_b: &[u8]) -> (Vec<u8>, Manifest) {
        let ga: Guid = [1, 2, 3, 4];
        let gb: Guid = [5, 6, 7, 8];
        let sha = |d: &[u8]| sha1_of(d);
        let mut body = Vec::new();
        // meta
        let mut m = vec![0u8];
        m.extend(18u32.to_le_bytes());
        m.push(0);
        m.extend(0u32.to_le_bytes());
        fstr(&mut m, "Sugar");
        fstr(&mut m, "1.0.0-Win");
        fstr(&mut m, "Bin/Game.exe");
        fstr(&mut m, "-nolauncher");
        m.extend(1u32.to_le_bytes());
        fstr(&mut m, "prereq-1");
        fstr(&mut m, "VC Redist");
        fstr(&mut m, "Redist/vc.exe");
        fstr(&mut m, "/quiet");
        section(&mut body, m);
        // chunk list
        let mut c = vec![0u8];
        c.extend(2u32.to_le_bytes());
        for g in [ga, gb] {
            for w in g {
                c.extend(w.to_le_bytes());
            }
        }
        c.extend(0xAABBu64.to_le_bytes());
        c.extend(0xCCDDu64.to_le_bytes());
        c.extend(sha(chunk_a));
        c.extend(sha(chunk_b));
        c.extend([7u8, 42u8]);
        c.extend((chunk_a.len() as u32).to_le_bytes());
        c.extend((chunk_b.len() as u32).to_le_bytes());
        c.extend(100i64.to_le_bytes());
        c.extend(200i64.to_le_bytes());
        section(&mut body, c);
        // file list: "Bin/Game.exe" = a[0..3] + b[0..2], "Data/ä.txt" = a[3..]
        let mut f = vec![0u8];
        f.extend(2u32.to_le_bytes());
        fstr(&mut f, "Bin/Game.exe");
        fstr(&mut f, "Data/ä.txt");
        fstr(&mut f, "");
        fstr(&mut f, "");
        let exe: Vec<u8> = chunk_a[..3].iter().chain(&chunk_b[..2]).copied().collect();
        f.extend(sha(&exe));
        f.extend(sha(&chunk_a[3..]));
        f.extend([4u8, 0u8]);
        f.extend(0u32.to_le_bytes());
        f.extend(0u32.to_le_bytes());
        let part = |f: &mut Vec<u8>, g: Guid, off: u32, size: u32| {
            f.extend(28u32.to_le_bytes());
            for w in g {
                f.extend(w.to_le_bytes());
            }
            f.extend(off.to_le_bytes());
            f.extend(size.to_le_bytes());
        };
        f.extend(2u32.to_le_bytes());
        part(&mut f, ga, 0, 3);
        part(&mut f, gb, 0, 2);
        f.extend(1u32.to_le_bytes());
        part(&mut f, ga, 3, (chunk_a.len() - 3) as u32);
        section(&mut body, f);
        // custom fields
        let mut cf = vec![0u8];
        cf.extend(1u32.to_le_bytes());
        fstr(&mut cf, "CloudSaveFolder");
        fstr(&mut cf, "{AppData}/Sugar");
        section(&mut body, cf);

        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&body).unwrap();
        let packed = z.finish().unwrap();
        let mut out = Vec::new();
        out.extend(MAGIC.to_le_bytes());
        out.extend(41u32.to_le_bytes());
        out.extend((body.len() as u32).to_le_bytes());
        out.extend((packed.len() as u32).to_le_bytes());
        out.extend(sha(&body));
        out.push(1);
        out.extend(18u32.to_le_bytes());
        out.extend(packed);
        let m = parse(&out).unwrap();
        (out, m)
    }

    pub(crate) fn chunk_file(guid: Guid, data: &[u8], compress: bool) -> Vec<u8> {
        let payload = if compress {
            let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            z.write_all(data).unwrap();
            z.finish().unwrap()
        } else {
            data.to_vec()
        };
        let mut out = Vec::new();
        out.extend(CHUNK_MAGIC.to_le_bytes());
        out.extend(3u32.to_le_bytes());
        out.extend(66u32.to_le_bytes());
        out.extend((payload.len() as u32).to_le_bytes());
        for w in guid {
            out.extend(w.to_le_bytes());
        }
        out.extend(0u64.to_le_bytes());
        out.push(compress as u8);
        out.extend(sha1_of(data));
        out.push(2);
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(payload);
        out
    }

    #[test]
    fn reads_build_locations() {
        let answer = serde_json::json!({"elements": [{"appName": "Sugar", "labelName": "Live", "buildVersion": "1.0", "hash": "ABCDEF",
            "manifests": [
                {"uri": "https://cdn1.example/Builds/Org/x/default/Sugar.manifest", "queryParams": [{"name": "f_token", "value": "t1"}, {"name": "x", "value": "2"}]},
                {"uri": "https://cdn2.example/Builds/Org/x/default/Sugar.manifest"}
            ]}]});
        let l = locations(&answer).unwrap();
        assert_eq!(l.hash, "abcdef");
        assert_eq!(l.manifest_urls, ["https://cdn1.example/Builds/Org/x/default/Sugar.manifest?f_token=t1&x=2", "https://cdn2.example/Builds/Org/x/default/Sugar.manifest"]);
        assert_eq!(l.base_urls, ["https://cdn1.example/Builds/Org/x/default", "https://cdn2.example/Builds/Org/x/default"]);
        assert!(locations(&serde_json::json!({"elements": []})).is_err());
    }

    #[test]
    fn reads_a_manifest() {
        let (_, m) = sample(b"HELLOWORLD", b"!?");
        assert_eq!((m.app_name.as_str(), m.build_version.as_str(), m.launch_exe.as_str()), ("Sugar", "1.0.0-Win", "Bin/Game.exe"));
        assert_eq!(m.launch_command, "-nolauncher");
        assert_eq!(m.prereq_ids, ["prereq-1"]);
        assert_eq!(m.files[1].name, "Data/ä.txt");
        assert_eq!(m.files[0].size(), 5);
        assert_eq!(m.install_size(), 5 + 7);
        assert_eq!(m.download_size(), 300);
        assert_eq!(m.custom.get("CloudSaveFolder").map(String::as_str), Some("{AppData}/Sugar"));
        assert_eq!(m.chunk_path(&m.chunks[0]), "ChunksV4/07/000000000000AABB_00000001000000020000000300000004.chunk");
        let mut v24 = m.clone();
        v24.feature_level = 24;
        // hash 0xAABB LE = bb aa 00.. ; guid words 1,2,3,4 LE.
        assert_eq!(v24.chunk_path(&v24.chunks[0]), "ChunksV5/plain/07/u6oAAAAAAAA_AQAAAAIAAAADAAAABAAAAA.chunk");
        let mut secret = v24.chunks[0].clone();
        secret.secret_guid = [0xFFFF_FFFF, 0, 0, 1];
        assert!(v24.chunk_path(&secret).starts_with("ChunksV5/_____wAAAAAAAAAAAQAAAA/07/"));
        assert_eq!(b64url(b"\xfb\xff"), "-_8");
    }

    #[test]
    fn refuses_damage() {
        let (raw, _) = sample(b"HELLOWORLD", b"!?");
        assert!(parse(b"{\"ManifestFileVersion\":\"1\"}").is_err(), "a bad blob");
        assert_eq!(parse(b"nope"), Err(ManifestError::NotAManifest));
        let mut bad = raw.clone();
        let last = bad.len() - 1;
        bad[last] ^= 0xFF;
        assert!(parse(&bad).is_err());
        let mut enc = raw.clone();
        enc[36] = 3;
        assert_eq!(parse(&enc), Err(ManifestError::Encrypted));
        assert!(parse(&raw[..60]).is_err());
    }

    #[test]
    fn reads_json_manifests() {
        // Shape from Legendary json_manifest.py; numbers as 3-digit blobs.
        let num = |n: u64, bytes: usize| (0..bytes).map(|i| format!("{:03}", (n >> (8 * i)) & 0xFF)).collect::<String>();
        let sha: String = (0..20).map(|i| format!("{:03}", i + 1)).collect();
        let j = serde_json::json!({
            "ManifestFileVersion": num(13, 4),
            "bIsFileData": false,
            "AppID": num(0, 4),
            "AppNameString": "Old",
            "BuildVersionString": "1.2",
            "LaunchExeString": "Old.exe",
            "LaunchCommand": "",
            "PrereqIds": [], "PrereqName": "", "PrereqPath": "", "PrereqArgs": "",
            "FileManifestList": [{"Filename": "Old.exe", "FileHash": sha, "bIsUnixExecutable": true,
                "FileChunkParts": [{"Guid": "0000000100000002000000030000000A", "Offset": num(0, 4), "Size": num(5, 4)}]}],
            "ChunkHashList": {"0000000100000002000000030000000A": num(0x1122, 8)},
            "ChunkShaList": {"0000000100000002000000030000000A": "00112233445566778899aabbccddeeff00112233"},
            "DataGroupList": {"0000000100000002000000030000000A": num(42, 1)},
            "ChunkFilesizeList": {"0000000100000002000000030000000A": num(777, 8)},
            "CustomFields": {"Key": "Value"}
        });
        let m = parse(serde_json::to_vec(&j).unwrap().as_slice()).unwrap();
        assert_eq!((m.version, m.app_name.as_str(), m.launch_exe.as_str()), (13, "Old", "Old.exe"));
        assert_eq!(m.chunks[0].guid, [1, 2, 3, 10]);
        assert_eq!((m.chunks[0].hash, m.chunks[0].group, m.chunks[0].file_size, m.chunks[0].window_size), (0x1122, 42, 777, 1 << 20));
        assert_eq!(m.chunks[0].sha1[0..2], [0x00, 0x11]);
        assert_eq!(m.files[0].sha1, core::array::from_fn::<u8, 20, _>(|i| i as u8 + 1));
        assert_eq!((m.files[0].flags, m.files[0].size()), (4, 5));
        assert_eq!(m.chunk_path(&m.chunks[0]), "ChunksV3/42/0000000000001122_000000010000000200000003000000\
0A.chunk");
        assert_eq!(m.custom.get("Key").map(String::as_str), Some("Value"));
    }

    #[test]
    fn reads_chunks_and_checks_them() {
        let (_, m) = sample(b"HELLOWORLD", b"!?");
        let c = &m.chunks[0];
        assert_eq!(read_chunk(&chunk_file(c.guid, b"HELLOWORLD", true), c).unwrap(), b"HELLOWORLD");
        assert_eq!(read_chunk(&chunk_file(c.guid, b"HELLOWORLD", false), c).unwrap(), b"HELLOWORLD");
        assert!(read_chunk(&chunk_file(c.guid, b"HELLOWORLX", true), c).is_err(), "sha1 mismatch");
        assert!(read_chunk(&chunk_file([9, 9, 9, 9], b"HELLOWORLD", true), c).is_err(), "other guid");
    }
}
