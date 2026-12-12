//! Plugin files of Bethesda games: the header and the records.
//! Sorting lives in [`crate::loot`].
//!
//! File formats (Hearth's own code, BSD-2-Clause):
//! - Oblivion, Fallout 3/NV, Skyrim, Fallout 4 (UESP "Mod File Format"
//!   pages): a `TES4` record first (header 20 bytes in Oblivion, 24 in
//!   later games: type, data size, flags, form id, version control info[,
//!   form version, unknown]), subrecords as type + u16 size + data; `HEDR`
//!   starts with the header version (f32); `MAST` = master file name,
//!   `SNAM` = description. Record flags: 0x1 master, 0x200 light.
//! - Morrowind (UESP "Morrowind Mod:Mod File Format" and ".../TES3"): a
//!   `TES3` record; record header 16 bytes (type, size, unused, flags),
//!   fields as type + u32 size + data; `HEDR` = version f32, flags u32
//!   (0x1 = master regardless of extension), company[32],
//!   description[256], record count; `MAST` + `DATA` per master. Records
//!   have no FormIDs: they are identified by their ID field (`NAME`;
//!   `INFO` by `INAM`, `LAND` by `INTV`, exterior `CELL`s by grid).

use std::hash::{Hash, Hasher};
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Header {
    pub master: bool,
    pub light: bool,
    pub masters: Vec<String>,
    /// Description, where mods usually put their version.
    pub description: Option<String>,
    /// Bytes per record/group header: 20 (Oblivion), 24, 16 (Morrowind).
    pub header_len: usize,
    /// `HEDR` version × 100 (e.g. 171 for Skyrim SE plugins saved by
    /// 1.6.1130+, 100 for Fallout 4).
    pub version100: u32,
    /// The header record's flags as stored (games read them differently,
    /// see [`starfield_scale`]).
    pub flags: u32,
}

/// A Starfield plugin's size class, which decides how FormIDs address it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scale {
    Full,
    Medium,
    Small,
}

/// Starfield's plugin types (esplugin facts, read 2026-12-10): light
/// (small) when flag 0x100 is set, or for `.esl` unless the "update" flag
/// 0x200 is set; medium when flag 0x400 is set; else full. Blueprint
/// plugins have flag 0x800.
pub fn starfield_scale(name: &str, h: &Header) -> Scale {
    let esl = name.to_ascii_lowercase().ends_with(".esl");
    if h.flags & 0x100 != 0 || (h.flags & 0x200 == 0 && esl) {
        Scale::Small
    } else if h.flags & 0x400 != 0 {
        Scale::Medium
    } else {
        Scale::Full
    }
}

pub fn is_blueprint(h: &Header) -> bool {
    h.flags & 0x800 != 0
}

/// (mod index bits, object index mask) of each scale in Starfield FormIDs.
fn object_mask(s: Scale) -> u32 {
    match s {
        Scale::Full => 0x00FF_FFFF,
        Scale::Medium => 0x0000_FFFF,
        Scale::Small => 0x0000_0FFF,
    }
}

/// Starfield records: a FormID's high bits name a master by its scale's
/// own counter (full masters 0x00, 0x01…; medium 0xFD + one byte; small
/// 0xFE + 12 bits); anything else is the plugin's own record, addressed by
/// its own scale. So the masters' scales must be known (LOOT needs every
/// Starfield master installed for the same reason).
pub fn read_records_starfield(path: &Path, own_name: &str, h: &Header, own: Scale, masters: &[(String, Scale)]) -> Result<Records, String> {
    use std::io::{Read, Seek, SeekFrom};
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    let f = std::fs::File::open(path).map_err(err)?;
    let len = f.metadata().map_err(err)?.len();
    let mut r = std::io::BufReader::with_capacity(1 << 16, f);
    let (mut full, mut medium, mut small) = (0u32, 0xFD00_0000u32, 0xFE00_0000u32);
    let mut masks: Vec<(u32, u32, String)> = Vec::new();
    for (m, sc) in masters {
        let mask = match sc {
            Scale::Full => {
                let v = full;
                full += 0x0100_0000;
                v
            }
            Scale::Medium => {
                let v = medium;
                medium += 0x0001_0000;
                v
            }
            Scale::Small => {
                let v = small;
                small += 0x0000_1000;
                v
            }
        };
        masks.push((mask, object_mask(*sc), m.to_ascii_lowercase()));
    }
    let own_lower = own_name.to_ascii_lowercase();
    let hl = h.header_len as u64;
    let mut out = Records { overrides: Some(0), ..Records::default() };
    let mut pos = 0u64;
    let mut head = vec![0u8; h.header_len];
    while pos + hl <= len {
        r.seek(SeekFrom::Start(pos)).map_err(err)?;
        r.read_exact(&mut head).map_err(err)?;
        let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as u64;
        if &head[0..4] == b"GRUP" {
            pos += hl;
            continue;
        }
        if pos > 0 {
            let id = u32::from_le_bytes([head[12], head[13], head[14], head[15]]);
            match masks.iter().find(|(mask, obj, _)| id & !obj == *mask) {
                Some((_, obj, m)) => {
                    out.keys.push(record_key(m, &(id & obj).to_string()));
                    *out.overrides.get_or_insert(0) += 1;
                    if !out.touched.contains(m) {
                        out.touched.push(m.clone());
                    }
                }
                None => {
                    let o = id & object_mask(own);
                    out.keys.push(record_key(&own_lower, &o.to_string()));
                    out.own_range = Some(out.own_range.map_or((o, o), |(a, b)| (a.min(o), b.max(o))));
                }
            }
        }
        pos += hl + size;
    }
    Ok(out)
}

impl Header {
    pub fn is_tes3(&self) -> bool {
        self.header_len == 16
    }
}

fn zstr(raw: &[u8]) -> String {
    raw.split(|b| *b == 0).next().unwrap_or(raw).iter().map(|&b| b as char).collect()
}

fn f32_100(b: &[u8]) -> u32 {
    if b.len() < 4 {
        return 0;
    }
    (f32::from_le_bytes([b[0], b[1], b[2], b[3]]) * 100.0).round().max(0.0) as u32
}

/// Reads a plugin's header (only the first record, a few KB).
pub fn read_header(path: &Path) -> Result<Header, String> {
    use std::io::Read;
    let e = |x: std::io::Error| format!("{}: {x}", path.display());
    let mut f = std::fs::File::open(path).map_err(e)?;
    let mut head = [0u8; 24];
    f.read_exact(&mut head[..16]).map_err(e)?;
    if &head[0..4] == b"TES3" {
        let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        if size > 16 << 20 {
            return Err(format!("{}: header too large", path.display()));
        }
        let mut body = vec![0u8; size];
        f.read_exact(&mut body).map_err(e)?;
        let (mut h, mut i) = (Header { header_len: 16, ..Header::default() }, 0);
        while i + 8 <= body.len() {
            let kind = &body[i..i + 4];
            let len = u32::from_le_bytes([body[i + 4], body[i + 5], body[i + 6], body[i + 7]]) as usize;
            let (start, end) = (i + 8, (i + 8 + len).min(body.len()));
            let d = &body[start..end];
            match kind {
                b"HEDR" if d.len() >= 296 => {
                    h.version100 = f32_100(d);
                    h.master = u32::from_le_bytes([d[4], d[5], d[6], d[7]]) & 1 != 0;
                    let desc = zstr(&d[40..296]);
                    h.description = (!desc.is_empty()).then_some(desc);
                }
                b"MAST" => h.masters.push(zstr(d)),
                _ => {}
            }
            i = end;
        }
        return Ok(h);
    }
    f.read_exact(&mut head[16..]).map_err(e)?;
    if &head[0..4] != b"TES4" {
        return Err(format!("{}: not a plugin (no TES4/TES3 header)", path.display()));
    }
    let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
    let flags = u32::from_le_bytes([head[8], head[9], head[10], head[11]]);
    if size > 16 << 20 {
        return Err(format!("{}: header too large", path.display()));
    }
    let mut data = vec![0u8; size + 4];
    let n = f.read(&mut data).map_err(e)?;
    data.truncate(n);
    // Later games: 24-byte header, subrecords start right after it.
    // Oblivion: 20 bytes, so the first subrecord began 4 bytes earlier.
    let (body, header_len): (Vec<u8>, usize) = if data.len() >= 4 && &data[0..4] == b"HEDR" {
        (data[..size.min(data.len())].to_vec(), 24)
    } else if &head[20..24] == b"HEDR" {
        let mut v = head[20..24].to_vec();
        v.extend_from_slice(&data);
        v.truncate(size);
        (v, 20)
    } else {
        return Err(format!("{}: unknown header layout", path.display()));
    };
    let mut h = Header { master: flags & 0x1 != 0, light: flags & 0x200 != 0, header_len, flags, ..Header::default() };
    let mut i = 0;
    while i + 6 <= body.len() {
        let kind = &body[i..i + 4];
        let len = u16::from_le_bytes([body[i + 4], body[i + 5]]) as usize;
        let (start, end) = (i + 6, (i + 6 + len).min(body.len()));
        let d = &body[start..end];
        match kind {
            b"HEDR" => h.version100 = f32_100(d),
            // Names are Windows-1252; plain ASCII in practice.
            b"MAST" => h.masters.push(zstr(d)),
            b"SNAM" => h.description = Some(zstr(d)),
            _ => {}
        }
        i = end;
    }
    Ok(h)
}

/// Does the game load it with the masters (ESM flag, or `.esm`/`.esl`)?
/// An ESL-flagged `.esp` is light but loads as a normal plugin.
pub fn is_master(name: &str, h: Option<&Header>) -> bool {
    let l = name.to_ascii_lowercase();
    h.is_some_and(|h| h.master) || l.ends_with(".esm") || l.ends_with(".esl")
}

/// A record's identity as a number (only compared for equality).
pub fn record_key(owner_or_type: &str, id: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    owner_or_type.to_ascii_lowercase().hash(&mut h);
    id.to_ascii_lowercase().hash(&mut h);
    h.finish()
}

/// What a plugin's records are, for overlap checks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Records {
    /// [`record_key`] of every record.
    pub keys: Vec<u64>,
    /// How many override a master's record (Morrowind: `None` until
    /// compared with the masters' records, see [`count_overrides`]).
    pub overrides: Option<usize>,
    /// Smallest and largest object id of the plugin's own new records
    /// (for the light plugin check).
    pub own_range: Option<(u32, u32)>,
    /// Masters (lower case) whose records it changes: who it conflicts
    /// with among plugins whose records are not read (the base game).
    pub touched: Vec<String>,
}

/// Reads every record of a plugin.
///
/// TES4 games: walks the file linearly; a `GRUP` header is skipped (its
/// contents follow), every other record is skipped by its data size; the
/// FormID is at offset 12, its top byte indexes the master list (index =
/// number of masters means the plugin's own record).
pub fn read_records(path: &Path, own_name: &str, h: &Header) -> Result<Records, String> {
    use std::io::{Read, Seek, SeekFrom};
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    let f = std::fs::File::open(path).map_err(err)?;
    let len = f.metadata().map_err(err)?.len();
    let mut r = std::io::BufReader::with_capacity(1 << 16, f);
    if h.is_tes3() {
        return read_tes3_records(&mut r, len).map_err(|e| format!("{}: {e}", path.display()));
    }
    let hl = h.header_len as u64;
    let masters: Vec<String> = h.masters.iter().map(|m| m.to_ascii_lowercase()).collect();
    let own = own_name.to_ascii_lowercase();
    let mut out = Records { overrides: Some(0), ..Records::default() };
    let mut pos = 0u64;
    let mut head = vec![0u8; h.header_len];
    while pos + hl <= len {
        r.seek(SeekFrom::Start(pos)).map_err(err)?;
        r.read_exact(&mut head).map_err(err)?;
        let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as u64;
        if &head[0..4] == b"GRUP" {
            pos += hl;
            continue;
        }
        if pos > 0 {
            let id = u32::from_le_bytes([head[12], head[13], head[14], head[15]]);
            let obj = id & 0x00FF_FFFF;
            match masters.get((id >> 24) as usize) {
                Some(m) => {
                    out.keys.push(record_key(m, &obj.to_string()));
                    *out.overrides.get_or_insert(0) += 1;
                    if !out.touched.contains(m) {
                        out.touched.push(m.clone());
                    }
                }
                None => {
                    out.keys.push(record_key(&own, &obj.to_string()));
                    out.own_range = Some(out.own_range.map_or((obj, obj), |(a, b)| (a.min(obj), b.max(obj))));
                }
            }
        }
        pos += hl + size;
    }
    Ok(out)
}

/// Morrowind records: (type, ID) keys; overrides need the masters.
fn read_tes3_records(r: &mut (impl std::io::Read + std::io::Seek), len: u64) -> std::io::Result<Records> {
    use std::io::SeekFrom;
    let mut out = Records::default();
    let mut pos = 0u64;
    let mut head = [0u8; 16];
    while pos + 16 <= len {
        r.seek(SeekFrom::Start(pos))?;
        r.read_exact(&mut head)?;
        let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let kind = String::from_utf8_lossy(&head[0..4]).into_owned();
        if pos > 0 && size < (64 << 20) {
            let mut d = vec![0u8; size];
            r.read_exact(&mut d)?;
            if let Some(id) = tes3_id(&kind, &d) {
                out.keys.push(record_key(&kind, &id));
            }
        }
        pos += 16 + size as u64;
    }
    Ok(out)
}

/// The identifying field of a Morrowind record.
fn tes3_id(kind: &str, d: &[u8]) -> Option<String> {
    let mut fields: Vec<(&[u8], &[u8])> = Vec::new();
    let mut i = 0;
    while i + 8 <= d.len() {
        let len = u32::from_le_bytes([d[i + 4], d[i + 5], d[i + 6], d[i + 7]]) as usize;
        let end = (i + 8 + len).min(d.len());
        fields.push((&d[i..i + 4], &d[i + 8..end]));
        i = end;
    }
    let get = |t: &[u8]| fields.iter().find(|f| f.0 == t).map(|f| f.1);
    let grid = |b: &[u8]| (b.len() >= 8).then(|| format!("{},{}", i32::from_le_bytes([b[0], b[1], b[2], b[3]]), i32::from_le_bytes([b[4], b[5], b[6], b[7]])));
    match kind {
        "INFO" => get(b"INAM").map(zstr),
        "LAND" => get(b"INTV").and_then(grid),
        "CELL" => {
            let data = get(b"DATA")?;
            let interior = data.len() >= 4 && u32::from_le_bytes([data[0], data[1], data[2], data[3]]) & 1 != 0;
            if interior { get(b"NAME").map(zstr) } else { data.get(4..12).and_then(grid).map(|g| format!("ext:{g}")) }
        }
        "PGRD" => {
            let name = get(b"NAME").map(zstr).unwrap_or_default();
            let at = get(b"DATA").and_then(grid).unwrap_or_default();
            Some(format!("{name}@{at}"))
        }
        _ => get(b"NAME").map(zstr).filter(|n| !n.is_empty()),
    }
}

/// Morrowind: how many of `keys` exist in the masters' records.
pub fn count_overrides(keys: &[u64], masters: &std::collections::HashSet<u64>) -> usize {
    keys.iter().filter(|k| masters.contains(k)).count()
}

/// The object id range a light plugin's new records must stay in (LOOT
/// changelog, `IsValidAsLightPlugin`: 0x800–0xFFF; Fallout 4 plugins with
/// header version >= 1.0 and Skyrim SE plugins with header version >= 1.71
/// may use the extended range from 0x001).
pub fn light_range(fallout4: bool, version100: u32) -> (u32, u32) {
    if (fallout4 && version100 >= 100) || (!fallout4 && version100 >= 171) { (0x001, 0xFFF) } else { (0x800, 0xFFF) }
}

#[cfg(test)]
pub(crate) fn fake_plugin(path: &Path, flags: u32, masters: &[&str], oblivion: bool) {
    fake_plugin_with(path, flags, masters, None, &[], oblivion)
}

/// A minimal plugin: TES4 header (HEDR, MAST/DATA, SNAM) and one GRUP of
/// empty records with the given FormIDs.
#[cfg(test)]
pub(crate) fn fake_plugin_with(path: &Path, flags: u32, masters: &[&str], description: Option<&str>, records: &[u32], oblivion: bool) {
    let hl = if oblivion { 20 } else { 24 };
    let header = |kind: &[u8], size: u32, flags: u32, id: u32| {
        let mut v = Vec::new();
        v.extend_from_slice(kind);
        v.extend_from_slice(&size.to_le_bytes());
        v.extend_from_slice(&flags.to_le_bytes());
        v.extend_from_slice(&id.to_le_bytes());
        v.extend_from_slice(&[0u8; 4]);
        if !oblivion {
            v.extend_from_slice(&[0u8; 4]);
        }
        v
    };
    let mut sub = Vec::new();
    sub.extend_from_slice(b"HEDR");
    sub.extend_from_slice(&12u16.to_le_bytes());
    sub.extend_from_slice(&[0u8; 12]);
    if let Some(d) = description {
        sub.extend_from_slice(b"SNAM");
        sub.extend_from_slice(&((d.len() + 1) as u16).to_le_bytes());
        sub.extend_from_slice(d.as_bytes());
        sub.push(0);
    }
    for m in masters {
        sub.extend_from_slice(b"MAST");
        sub.extend_from_slice(&((m.len() + 1) as u16).to_le_bytes());
        sub.extend_from_slice(m.as_bytes());
        sub.push(0);
        sub.extend_from_slice(b"DATA");
        sub.extend_from_slice(&8u16.to_le_bytes());
        sub.extend_from_slice(&[0u8; 8]);
    }
    let mut out = header(b"TES4", sub.len() as u32, flags, 0);
    out.extend_from_slice(&sub);
    if !records.is_empty() {
        // GRUP size counts its own header; label "WEAP", type 0.
        let size = (hl + records.len() * hl) as u32;
        let mut g = header(b"GRUP", size, 0, 0);
        g[8..12].copy_from_slice(b"WEAP");
        out.extend_from_slice(&g);
        for id in records {
            out.extend_from_slice(&header(b"WEAP", 0, 0, *id));
        }
    }
    std::fs::write(path, out).unwrap();
}

/// A minimal Morrowind plugin: TES3 header and records given as (type,
/// fields).
/// A test record: type and its (field, data) pairs.
#[cfg(test)]
pub(crate) type FakeRecord<'a> = (&'a str, &'a [(&'a str, &'a [u8])]);

#[cfg(test)]
pub(crate) fn fake_tes3(path: &Path, master_flag: bool, masters: &[&str], records: &[FakeRecord]) {
    let field = |t: &str, d: &[u8]| {
        let mut v = t.as_bytes().to_vec();
        v.extend((d.len() as u32).to_le_bytes());
        v.extend(d);
        v
    };
    let record = |t: &str, body: Vec<u8>| {
        let mut v = t.as_bytes().to_vec();
        v.extend((body.len() as u32).to_le_bytes());
        v.extend([0u8; 8]);
        v.extend(body);
        v
    };
    let mut hedr = 1.3f32.to_le_bytes().to_vec();
    hedr.extend((master_flag as u32).to_le_bytes());
    hedr.extend([0u8; 32]);
    let mut desc = b"Test plugin v2.1".to_vec();
    desc.resize(256, 0);
    hedr.extend(desc);
    hedr.extend((records.len() as u32).to_le_bytes());
    let mut body = field("HEDR", &hedr);
    for m in masters {
        body.extend(field("MAST", &[m.as_bytes(), &[0]].concat()));
        body.extend(field("DATA", &[0u8; 8]));
    }
    let mut out = record("TES3", body);
    for (t, fields) in records {
        let b: Vec<u8> = fields.iter().flat_map(|(ft, d)| field(ft, d)).collect();
        out.extend(record(t, b));
    }
    std::fs::write(path, out).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_morrowind_plugins() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("Mod.esp");
        let mut cell = 0u32.to_le_bytes().to_vec();
        cell.extend(3i32.to_le_bytes());
        cell.extend((-2i32).to_le_bytes());
        fake_tes3(&p, false, &["Morrowind.esm"], &[("WEAP", &[("NAME", b"iron dagger\0")]), ("CELL", &[("NAME", b"\0"), ("DATA", &cell)]), ("INFO", &[("INAM", b"12345\0")])]);
        let h = read_header(&p).unwrap();
        assert!(h.is_tes3() && !h.master);
        assert_eq!(h.masters, ["Morrowind.esm"]);
        assert_eq!(h.description.as_deref(), Some("Test plugin v2.1"));
        assert_eq!(h.version100, 130);
        let r = read_records(&p, "Mod.esp", &h).unwrap();
        assert_eq!(r.keys, vec![record_key("WEAP", "Iron Dagger"), record_key("CELL", "ext:3,-2"), record_key("INFO", "12345")]);
        assert_eq!(r.overrides, None);
        let masters: std::collections::HashSet<u64> = [record_key("WEAP", "iron dagger")].into();
        assert_eq!(count_overrides(&r.keys, &masters), 1);
    }

    #[test]
    fn reads_headers_of_both_layouts() {
        let t = tempfile::tempdir().unwrap();
        let a = t.path().join("a.esp");
        fake_plugin(&a, 0x200, &["Skyrim.esm", "Update.esm"], false);
        let ha = read_header(&a).unwrap();
        assert_eq!((ha.master, ha.light, ha.masters.clone(), ha.header_len), (false, true, vec!["Skyrim.esm".to_string(), "Update.esm".to_string()], 24));
        assert_eq!(light_range(false, 170), (0x800, 0xFFF));
        assert_eq!(light_range(false, 171), (0x001, 0xFFF));
        assert_eq!(light_range(true, 95), (0x800, 0xFFF));
        let o = t.path().join("o.esp");
        fake_plugin(&o, 0x1, &["Oblivion.esm"], true);
        let ho = read_header(&o).unwrap();
        assert_eq!((ho.master, ho.masters.clone(), ho.header_len), (true, vec!["Oblivion.esm".to_string()], 20));
        std::fs::write(t.path().join("x.esp"), b"nope, not a plugin at all").unwrap();
        // Records: one override of Skyrim.esm (index 0), two of its own.
        let r = t.path().join("r.esp");
        fake_plugin_with(&r, 0, &["Skyrim.esm"], Some("Weapons v1.2"), &[0x0001_2345, 0x0100_0800, 0x0100_0801], false);
        let hr = read_header(&r).unwrap();
        assert_eq!(hr.description.as_deref(), Some("Weapons v1.2"));
        let recs = read_records(&r, "R.esp", &hr).unwrap();
        assert_eq!(recs.overrides, Some(1));
        assert_eq!(recs.keys, vec![record_key("Skyrim.esm", "74565"), record_key("r.esp", "2048"), record_key("r.esp", "2049")]);
        assert_eq!(recs.own_range, Some((0x800, 0x801)));
        let ob = t.path().join("ob.esp");
        fake_plugin_with(&ob, 0, &["Oblivion.esm"], None, &[0x0000_0007], true);
        let hob = read_header(&ob).unwrap();
        assert_eq!(read_records(&ob, "ob.esp", &hob).unwrap().overrides, Some(1));
        assert!(read_header(&t.path().join("x.esp")).is_err());
    }
}
