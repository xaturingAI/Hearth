//! Steam content formats: depot-key decryption, chunk decompression and
//! the binary manifest. Layouts follow SteamKit2 (CryptoHelper,
//! VZipUtil, VZstdUtil, DepotManifest), which document Valve's formats.

use aes::Aes256;
use aes::cipher::{BlockDecrypt, BlockDecryptMut, KeyInit, KeyIvInit, generic_array::GenericArray};
use sha1::{Digest, Sha1};
use std::io::Read;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum FormatError {
    #[error("encrypted data is too short")]
    Short,
    #[error("decryption failed (wrong depot key?)")]
    Decrypt,
    #[error("unknown chunk compression")]
    UnknownCompression,
    #[error("decompression failed: {0}")]
    Decompress(String),
    #[error("chunk checksum mismatch")]
    Checksum,
    #[error("manifest: {0}")]
    Manifest(String),
}

/// Steam's symmetric decryption: the first 16 bytes are the IV, encrypted
/// with AES-256-ECB; the rest is AES-256-CBC with PKCS7 padding.
pub fn symmetric_decrypt(data: &[u8], key: &[u8; 32]) -> Result<Vec<u8>, FormatError> {
    if data.len() < 32 {
        return Err(FormatError::Short);
    }
    let ecb = Aes256::new(GenericArray::from_slice(key));
    let mut iv = GenericArray::clone_from_slice(&data[..16]);
    ecb.decrypt_block(&mut iv);
    let cbc = cbc::Decryptor::<Aes256>::new(GenericArray::from_slice(key), &iv);
    let mut buf = data[16..].to_vec();
    let n = cbc.decrypt_padded_mut::<aes::cipher::block_padding::Pkcs7>(&mut buf).map_err(|_| FormatError::Decrypt)?.len();
    buf.truncate(n);
    Ok(buf)
}

/// Steam's Adler-32 variant (both sums start at 0).
pub fn adler_steam(data: &[u8]) -> u32 {
    let (mut a, mut b) = (0u32, 0u32);
    for chunk in data.chunks(5552) {
        for &x in chunk {
            a += x as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    a | (b << 16)
}

pub fn sha1(data: &[u8]) -> [u8; 20] {
    Sha1::digest(data).into()
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// Decompresses a decrypted chunk: "VSZa" (zstd), "VZa" (LZMA) or a zip.
pub fn decompress(buf: &[u8], expected_size: usize) -> Result<Vec<u8>, FormatError> {
    let out = if buf.starts_with(b"VSZa") {
        // header: magic(4) crc(4); footer: crc(4) size(4) ?(4) "zsv"(3)
        if buf.len() < 8 + 15 || &buf[buf.len() - 3..] != b"zsv" {
            return Err(FormatError::Decompress("bad VSZa frame".into()));
        }
        zstd::bulk::decompress(&buf[8..buf.len() - 15], expected_size).map_err(|e| FormatError::Decompress(e.to_string()))?
    } else if buf.starts_with(b"VZa") {
        // header: "VZ" 'a' timestamp/crc(4) lzma-props(5); footer: crc(4) size(4) "zv"
        if buf.len() < 12 + 10 || &buf[buf.len() - 2..] != b"zv" {
            return Err(FormatError::Decompress("bad VZip frame".into()));
        }
        let props = &buf[7..12];
        let size = u32_at(buf, buf.len() - 6) as u64;
        // Rebuild a classic .lzma header (props + u64 size) for lzma-rs.
        let mut lz = Vec::with_capacity(13 + buf.len());
        lz.extend_from_slice(props);
        lz.extend_from_slice(&size.to_le_bytes());
        lz.extend_from_slice(&buf[12..buf.len() - 10]);
        let mut out = Vec::with_capacity(size as usize);
        lzma_rs::lzma_decompress(&mut std::io::Cursor::new(lz), &mut out).map_err(|e| FormatError::Decompress(e.to_string()))?;
        out
    } else if buf.starts_with(b"PK\x03\x04") {
        unzip_single(buf)?
    } else {
        return Err(FormatError::UnknownCompression);
    };
    if out.len() != expected_size {
        return Err(FormatError::Decompress(format!("size {} != {expected_size}", out.len())));
    }
    Ok(out)
}

/// The one file inside a zip (manifests and old chunks).
pub fn unzip_single(buf: &[u8]) -> Result<Vec<u8>, FormatError> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(buf)).map_err(|e| FormatError::Decompress(e.to_string()))?;
    let mut f = z.by_index(0).map_err(|e| FormatError::Decompress(e.to_string()))?;
    let mut out = Vec::new();
    f.read_to_end(&mut out).map_err(|e| FormatError::Decompress(e.to_string()))?;
    Ok(out)
}

/// A downloaded chunk -> file bytes, checked against the manifest.
pub fn process_chunk(data: &[u8], key: &[u8; 32], chunk: &Chunk) -> Result<Vec<u8>, FormatError> {
    let plain = symmetric_decrypt(data, key)?;
    let out = decompress(&plain, chunk.size as usize)?;
    if adler_steam(&out) != chunk.crc && sha1(&out) != chunk.sha {
        return Err(FormatError::Checksum);
    }
    Ok(out)
}

// ------------------------------------------------------------- manifest

/// EDepotFileFlag bits Hearth uses.
pub const FLAG_EXECUTABLE: u32 = 32;
pub const FLAG_DIRECTORY: u32 = 64;
pub const FLAG_SYMLINK: u32 = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub sha: [u8; 20],
    pub crc: u32,
    pub offset: u64,
    pub size: u32,
    pub compressed: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// Relative path with `/` separators.
    pub name: String,
    pub size: u64,
    pub flags: u32,
    pub chunks: Vec<Chunk>,
    pub link_target: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub depot: u32,
    pub gid: u64,
    pub files: Vec<FileEntry>,
    /// Sum of file sizes.
    pub size: u64,
    /// Sum of compressed chunk sizes (what a fresh download costs).
    pub download: u64,
}

const PAYLOAD_MAGIC: u32 = 0x71F6_17D0;
const METADATA_MAGIC: u32 = 0x1F48_12BE;
const SIGNATURE_MAGIC: u32 = 0x1B81_B817;
const END_MAGIC: u32 = 0x32C4_15AB;

/// Parses a manifest (already unzipped). Encrypted file names are
/// decrypted with `key`.
pub fn parse_manifest(data: &[u8], key: &[u8; 32]) -> Result<Manifest, FormatError> {
    use steam_vent_proto_common::protobuf::Message;
    use steam_vent_proto_steam::content_manifest::{ContentManifestMetadata, ContentManifestPayload};
    let bad = |m: &str| FormatError::Manifest(m.to_owned());
    let mut payload = None;
    let mut meta = None;
    let mut at = 0usize;
    while at + 4 <= data.len() {
        let magic = u32_at(data, at);
        at += 4;
        if magic == END_MAGIC {
            break;
        }
        if at + 4 > data.len() {
            return Err(bad("truncated section header"));
        }
        let len = u32_at(data, at) as usize;
        at += 4;
        let body = data.get(at..at + len).ok_or_else(|| bad("truncated section"))?;
        at += len;
        match magic {
            PAYLOAD_MAGIC => payload = Some(ContentManifestPayload::parse_from_bytes(body).map_err(|e| bad(&e.to_string()))?),
            METADATA_MAGIC => meta = Some(ContentManifestMetadata::parse_from_bytes(body).map_err(|e| bad(&e.to_string()))?),
            SIGNATURE_MAGIC => {}
            other => return Err(bad(&format!("unknown section {other:#x}"))),
        }
    }
    let payload = payload.ok_or_else(|| bad("no payload"))?;
    let meta = meta.ok_or_else(|| bad("no metadata"))?;
    let encrypted = meta.filenames_encrypted();
    let decode_name = |raw: &str| -> Result<String, FormatError> {
        let name = if encrypted {
            use base64::Engine;
            // Like .NET's Convert.FromBase64String (SteamKit2), ignore
            // whitespace such as line breaks inside the text.
            let clean: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(&clean)
                .map_err(|e| bad(&format!("file name is not base64 ({e}): {:?}", raw.chars().take(40).collect::<String>())))?;
            String::from_utf8_lossy(&symmetric_decrypt(&bytes, key)?).trim_end_matches('\0').to_owned()
        } else {
            raw.to_owned()
        };
        Ok(name.replace('\\', "/"))
    };
    let mut files = Vec::with_capacity(payload.mappings.len());
    let (mut size, mut download) = (0u64, 0u64);
    for m in &payload.mappings {
        let name = decode_name(m.filename())?;
        if name.split('/').any(|p| p == "..") || name.starts_with('/') {
            return Err(bad("file name escapes the install folder"));
        }
        let mut chunks: Vec<Chunk> = m
            .chunks
            .iter()
            .map(|c| {
                let mut sha = [0u8; 20];
                let s = c.sha();
                sha[..s.len().min(20)].copy_from_slice(&s[..s.len().min(20)]);
                Chunk { sha, crc: c.crc(), offset: c.offset(), size: c.cb_original(), compressed: c.cb_compressed() }
            })
            .collect();
        chunks.sort_by_key(|c| c.offset);
        download += chunks.iter().map(|c| c.compressed as u64).sum::<u64>();
        size += m.size();
        let link_target = if m.linktarget().is_empty() { None } else { Some(decode_name(m.linktarget())?) };
        files.push(FileEntry { name, size: m.size(), flags: m.flags(), chunks, link_target });
    }
    Ok(Manifest { depot: meta.depot_id(), gid: meta.gid_manifest(), files, size, download })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use aes::cipher::{BlockEncrypt, BlockEncryptMut};

    pub const KEY: [u8; 32] = [7u8; 32];

    /// The inverse of `symmetric_decrypt`, for tests.
    pub fn encrypt(plain: &[u8], key: &[u8; 32]) -> Vec<u8> {
        let iv = [3u8; 16];
        let mut eiv = GenericArray::clone_from_slice(&iv);
        Aes256::new(GenericArray::from_slice(key)).encrypt_block(&mut eiv);
        let mut buf = plain.to_vec();
        buf.resize(plain.len() + 16, 0);
        let enc = cbc::Encryptor::<Aes256>::new(GenericArray::from_slice(key), GenericArray::from_slice(&iv))
            .encrypt_padded_mut::<aes::cipher::block_padding::Pkcs7>(&mut buf, plain.len())
            .unwrap()
            .to_vec();
        [eiv.as_slice(), &enc].concat()
    }

    pub fn vzstd(plain: &[u8]) -> Vec<u8> {
        let z = zstd::bulk::compress(plain, 3).unwrap();
        let mut v = b"VSZa".to_vec();
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(&z);
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(&(plain.len() as u32).to_le_bytes());
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(b"zsv");
        v
    }

    fn vzip(plain: &[u8]) -> Vec<u8> {
        let mut lz = Vec::new();
        lzma_rs::lzma_compress(&mut std::io::Cursor::new(plain), &mut lz).unwrap();
        // .lzma = props(5) + size(8) + data
        let mut v = b"VZa".to_vec();
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(&lz[..5]);
        v.extend_from_slice(&lz[13..]);
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(&(plain.len() as u32).to_le_bytes());
        v.extend_from_slice(b"zv");
        v
    }

    #[test]
    fn decrypts_steam_layout() {
        let plain = b"hello steam content".repeat(5);
        assert_eq!(symmetric_decrypt(&encrypt(&plain, &KEY), &KEY).unwrap(), plain);
        assert!(symmetric_decrypt(&encrypt(&plain, &KEY), &[1u8; 32]).is_err());
    }

    #[test]
    fn decompresses_all_three_formats() {
        let plain: Vec<u8> = (0..20_000u32).map(|i| (i % 251) as u8).collect();
        assert_eq!(decompress(&vzstd(&plain), plain.len()).unwrap(), plain);
        assert_eq!(decompress(&vzip(&plain), plain.len()).unwrap(), plain);
        let mut zipped = std::io::Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut zipped);
            w.start_file("z", zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut w, &plain).unwrap();
            w.finish().unwrap();
        }
        assert_eq!(decompress(zipped.get_ref(), plain.len()).unwrap(), plain);
        assert_eq!(decompress(b"????", 1), Err(FormatError::UnknownCompression));
    }

    #[test]
    fn chunks_are_checked() {
        let plain = b"chunk data".repeat(100);
        let c = Chunk { sha: sha1(&plain), crc: adler_steam(&plain), offset: 0, size: plain.len() as u32, compressed: 0 };
        let data = encrypt(&vzstd(&plain), &KEY);
        assert_eq!(process_chunk(&data, &KEY, &c).unwrap(), plain);
        let wrong = Chunk { sha: [0; 20], crc: 1, ..c };
        assert_eq!(process_chunk(&data, &KEY, &wrong), Err(FormatError::Checksum));
    }

    #[test]
    fn adler_matches_steamkit() {
        // SteamKit2 Utils.AdlerHash starts both sums at 0.
        assert_eq!(adler_steam(b""), 0);
        assert_eq!(adler_steam(b"a"), 97 | (97 << 16));
    }

    #[test]
    fn manifest_round_trip_with_encrypted_names() {
        use base64::Engine;
        use steam_vent_proto_common::protobuf::Message;
        use steam_vent_proto_steam::content_manifest::{ContentManifestMetadata, ContentManifestPayload, content_manifest_payload};
        let mut payload = ContentManifestPayload::new();
        let mut f = content_manifest_payload::FileMapping::new();
        let enc_name = base64::engine::general_purpose::STANDARD.encode(encrypt(b"Game\\bin\\game.exe\0", &KEY));
        f.set_filename(enc_name);
        f.set_size(10);
        f.set_flags(FLAG_EXECUTABLE);
        let mut c = content_manifest_payload::file_mapping::ChunkData::new();
        c.set_sha(vec![1; 20]);
        c.set_offset(0);
        c.set_cb_original(10);
        c.set_cb_compressed(8);
        f.chunks.push(c);
        payload.mappings.push(f);
        let mut meta = ContentManifestMetadata::new();
        meta.set_depot_id(11);
        meta.set_gid_manifest(123);
        meta.set_filenames_encrypted(true);
        let mut data = Vec::new();
        for (magic, body) in [(PAYLOAD_MAGIC, payload.write_to_bytes().unwrap()), (METADATA_MAGIC, meta.write_to_bytes().unwrap())] {
            data.extend_from_slice(&magic.to_le_bytes());
            data.extend_from_slice(&(body.len() as u32).to_le_bytes());
            data.extend_from_slice(&body);
        }
        data.extend_from_slice(&END_MAGIC.to_le_bytes());
        let m = parse_manifest(&data, &KEY).unwrap();
        assert_eq!((m.depot, m.gid, m.size, m.download), (11, 123, 10, 8));
        assert_eq!(m.files[0].name, "Game/bin/game.exe");
        assert_eq!(m.files[0].chunks[0].size, 10);
    }
}
