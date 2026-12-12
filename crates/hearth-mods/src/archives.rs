//! Bethesda archives (BSA, BA2): which a plugin loads, and the asset paths
//! inside, for the sort's asset overlap check (LOOT docs: plugins overlap
//! when the archives they load contain the same file path; compared by
//! path, not by the archives' weak hashes, as LOOT does since v0.24 /
//! libloot changelog "asset paths instead of hashes").
//!
//! BSA layout (v103 Oblivion, v104 Fallout 3/NV/Skyrim, v105 Skyrim SE):
//! UESP "Oblivion Mod:BSA File Format" and "Skyrim Mod:Archive File
//! Format": 36-byte header (`BSA\0`, version, offset 36, archive flags,
//! folder count, file count, total folder name length, total file name
//! length, file flags), folder records (hash u64, count u32, [pad u32 in
//! v105], offset u32, [pad u32 in v105]), then per folder a bzstring name
//! (flag 0x1) and `count` 16-byte file records, then the file name block
//! (flag 0x2): `\0`-terminated names in the same order. Archives without
//! names (flags 0x1/0x2 unset) are skipped, as LOOT does. Xbox 360
//! (big-endian, flag 0x40) archives are not read.
//!
//! BA2 (Fallout 4): `BTDX`, version u32, type `GNRL`/`DX10`, file count
//! u32, name table offset u64; the name table holds a u16 length + name
//! per file. This follows the format as open BA2 tools implement it; it
//! is tested with a built archive only (no Fallout 4 install here yet).
//!
//! Which archives a plugin loads is the engines' behaviour as the modding
//! community documents it (not from LOOT): see [`ArchiveRule`].

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveRule {
    /// Skyrim (LE/SE/VR): `<plugin>.bsa` and `<plugin> - Textures.bsa`.
    Skyrim,
    /// Oblivion, Fallout 3, Fallout: New Vegas: every `.bsa` whose name
    /// starts with the plugin's name.
    BsaPrefix,
    /// Fallout 4: `<plugin> - <anything>.ba2`.
    Fallout4,
}

impl ArchiveRule {
    pub fn for_appid(appid: u32) -> Option<ArchiveRule> {
        Some(match appid {
            489830 | 72850 | 611670 | 933480 | 976620 => ArchiveRule::Skyrim,
            22330 | 22300 | 22380 | 1014940 => ArchiveRule::BsaPrefix,
            // Starfield archives follow Fallout 4's naming (<plugin> - *.ba2).
            377160 | 611660 | 1716740 => ArchiveRule::Fallout4,
            _ => return None,
        })
    }
}

/// Archive file names (from `files`, the folder's entries) that `plugin`
/// loads under `rule`.
pub fn loaded_by(plugin: &str, files: &[String], rule: ArchiveRule) -> Vec<String> {
    let base = match plugin.rfind('.') {
        Some(i) => plugin[..i].to_lowercase(),
        None => plugin.to_lowercase(),
    };
    files
        .iter()
        .filter(|f| {
            let l = f.to_lowercase();
            match rule {
                ArchiveRule::Skyrim => l == format!("{base}.bsa") || l == format!("{base} - textures.bsa"),
                ArchiveRule::BsaPrefix => l.ends_with(".bsa") && l.starts_with(&base),
                ArchiveRule::Fallout4 => l.ends_with(".ba2") && l.starts_with(&format!("{base} - ")),
            }
        })
        .cloned()
        .collect()
}

fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// Asset paths in an archive (lower case, `/` separators).
pub fn read_paths(path: &Path) -> Result<Vec<String>, String> {
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut f = std::io::BufReader::new(std::fs::File::open(path).map_err(err)?);
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic).map_err(err)?;
    match &magic {
        b"BSA\0" => read_bsa(&mut f).map_err(|e| format!("{}: {e}", path.display())),
        b"BTDX" => read_ba2(&mut f).map_err(|e| format!("{}: {e}", path.display())),
        _ => Err(format!("{}: not a BSA or BA2 archive", path.display())),
    }
}

fn read_bsa(f: &mut (impl Read + Seek)) -> Result<Vec<String>, String> {
    let io = |e: std::io::Error| e.to_string();
    let mut h = [0u8; 32];
    f.read_exact(&mut h).map_err(io)?;
    let version = u32le(&h, 0);
    let flags = u32le(&h, 8);
    let folders = u32le(&h, 12) as usize;
    let files = u32le(&h, 16) as usize;
    let names_len = u32le(&h, 24) as usize;
    if !matches!(version, 103..=105) {
        return Err(format!("BSA version {version} is not supported"));
    }
    if flags & 0x40 != 0 {
        return Err("Xbox 360 archive".into());
    }
    if flags & 0x3 != 0x3 {
        return Err("archive has no folder/file names".into());
    }
    if folders > 1 << 20 || files > 1 << 24 {
        return Err("archive header is implausible".into());
    }
    let rec = if version == 105 { 24 } else { 16 };
    let mut fr = vec![0u8; folders * rec];
    f.seek(SeekFrom::Start(36)).map_err(io)?;
    f.read_exact(&mut fr).map_err(io)?;
    let counts: Vec<usize> = (0..folders).map(|i| u32le(&fr, i * rec + 8) as usize).collect();
    // Folder name blocks follow the folder records directly, in order.
    let mut dirs = Vec::with_capacity(folders);
    for &n in &counts {
        let mut len = [0u8; 1];
        f.read_exact(&mut len).map_err(io)?;
        let mut name = vec![0u8; len[0] as usize];
        f.read_exact(&mut name).map_err(io)?;
        let name: String = name.split(|b| *b == 0).next().unwrap_or(&[]).iter().map(|&b| b as char).collect();
        dirs.push(name);
        f.seek(SeekFrom::Current((n * 16) as i64)).map_err(io)?;
    }
    if counts.iter().sum::<usize>() != files {
        return Err("folder file counts do not add up".into());
    }
    let mut block = vec![0u8; names_len];
    f.read_exact(&mut block).map_err(io)?;
    let mut names = block.split(|b| *b == 0).map(|n| n.iter().map(|&b| b as char).collect::<String>());
    let mut out = Vec::with_capacity(files);
    for (dir, &n) in dirs.iter().zip(&counts) {
        let dir = dir.replace('\\', "/").to_lowercase();
        for _ in 0..n {
            let file = names.next().ok_or("file name block is too short")?.to_lowercase();
            out.push(if dir.is_empty() || dir == "." { file } else { format!("{dir}/{file}") });
        }
    }
    Ok(out)
}

fn read_ba2(f: &mut (impl Read + Seek)) -> Result<Vec<String>, String> {
    let io = |e: std::io::Error| e.to_string();
    let mut h = [0u8; 20];
    f.read_exact(&mut h).map_err(io)?;
    let files = u32le(&h, 8) as usize;
    let table = u64::from_le_bytes(h[12..20].try_into().expect("8 bytes"));
    if files > 1 << 24 || table == 0 {
        return Err("archive has no name table".into());
    }
    f.seek(SeekFrom::Start(table)).map_err(io)?;
    let mut out = Vec::with_capacity(files);
    for _ in 0..files {
        let mut len = [0u8; 2];
        f.read_exact(&mut len).map_err(io)?;
        let mut name = vec![0u8; u16::from_le_bytes(len) as usize];
        f.read_exact(&mut name).map_err(io)?;
        out.push(name.iter().map(|&b| b as char).collect::<String>().replace('\\', "/").to_lowercase());
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) fn fake_bsa(path: &Path, version: u32, tree: &[(&str, &[&str])]) {
    let rec = if version == 105 { 24 } else { 16 };
    let files: usize = tree.iter().map(|t| t.1.len()).sum();
    let names: Vec<u8> = tree.iter().flat_map(|t| t.1.iter()).flat_map(|n| n.bytes().chain(std::iter::once(0))).collect();
    let mut v = b"BSA\0".to_vec();
    for x in [version, 36, 0x3, tree.len() as u32, files as u32, 0, names.len() as u32] {
        v.extend(x.to_le_bytes());
    }
    v.extend([0u8; 4]);
    for (_, fs) in tree {
        let mut r = vec![0u8; rec];
        r[8..12].copy_from_slice(&(fs.len() as u32).to_le_bytes());
        v.extend(r);
    }
    for (dir, fs) in tree {
        v.push(dir.len() as u8 + 1);
        v.extend(dir.bytes());
        v.push(0);
        v.extend(vec![0u8; 16 * fs.len()]);
    }
    v.extend(names);
    std::fs::write(path, v).unwrap();
}

#[cfg(test)]
pub(crate) fn fake_ba2(path: &Path, names: &[&str]) {
    let mut v = b"BTDX".to_vec();
    v.extend(1u32.to_le_bytes());
    v.extend(b"GNRL");
    v.extend((names.len() as u32).to_le_bytes());
    let table = 24 + 36 * names.len() as u64;
    v.extend(table.to_le_bytes());
    v.extend(vec![0u8; 36 * names.len()]);
    for n in names {
        v.extend((n.len() as u16).to_le_bytes());
        v.extend(n.bytes());
    }
    std::fs::write(path, v).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_bsa_versions_and_ba2() {
        let t = tempfile::tempdir().unwrap();
        for v in [103, 104, 105] {
            let p = t.path().join(format!("a{v}.bsa"));
            fake_bsa(&p, v, &[("textures\\sky", &["Sky.dds", "moon.dds"]), ("meshes", &["a.nif"])]);
            assert_eq!(read_paths(&p).unwrap(), ["textures/sky/sky.dds", "textures/sky/moon.dds", "meshes/a.nif"], "v{v}");
        }
        let b = t.path().join("m - Main.ba2");
        fake_ba2(&b, &["Meshes\\A.nif", "textures/b.dds"]);
        assert_eq!(read_paths(&b).unwrap(), ["meshes/a.nif", "textures/b.dds"]);
        std::fs::write(t.path().join("x.bsa"), b"nope").unwrap();
        assert!(read_paths(&t.path().join("x.bsa")).is_err());
    }

    #[test]
    fn which_archives_a_plugin_loads() {
        let files: Vec<String> = ["Mod.bsa", "Mod - Textures.bsa", "Mod - Meshes.bsa", "Mod2.bsa", "Mod - Main.ba2", "Other.bsa"].iter().map(|s| s.to_string()).collect();
        assert_eq!(loaded_by("Mod.esp", &files, ArchiveRule::Skyrim), ["Mod.bsa", "Mod - Textures.bsa"]);
        assert_eq!(loaded_by("mod.esp", &files, ArchiveRule::BsaPrefix), ["Mod.bsa", "Mod - Textures.bsa", "Mod - Meshes.bsa", "Mod2.bsa"]);
        assert_eq!(loaded_by("Mod.esp", &files, ArchiveRule::Fallout4), ["Mod - Main.ba2"]);
    }
}
