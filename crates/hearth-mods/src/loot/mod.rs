//! Hearth's own LOOT-style load order sorting (BSD-2-Clause code).
//!
//! Behaviour follows LOOT's published documentation, not its code
//! (libloot `docs/api/sorting.rst` and `docs/metadata/`, read 2026-12-10):
//! - masters and non-masters are sorted separately (masters first);
//! - hard rules: a plugin loads after its masters, its `req` files and its
//!   `after` files (masterlist and the user's rules); a cycle in these is
//!   an error and the order is left alone;
//! - groups: a plugin loads after the plugins of every group its group
//!   loads after (recursively), unless that contradicts a hard rule;
//! - overlap: two plugins that touch the same record, or whose archives
//!   (BSA/BA2) hold the same asset path: if they share records and
//!   override different numbers of records, the one overriding more loads
//!   first; otherwise the one whose archives hold more assets loads first
//!   (LOOT docs, "Overlap edges"); never against earlier rules;
//! - otherwise the current order is kept (Hearth's tie-break: a stable
//!   topological sort by current position, new plugins by name; LOOT's
//!   own tie-break differs in detail but has the same aim).
//!
//! Morrowind: records compared by type + ID (no FormIDs); a plugin whose
//! masters are missing counts all its records as overrides (LOOT docs).
//! Not done: Starfield (see launcher/docs/nexus.md).
//!
//! Community rules come from LOOT's masterlists (CC0-1.0); see
//! [`masterlist`]. The user's own rules use the same file format
//! (`userlist.yaml`), so a LOOT userlist can be dropped in.

pub mod condition;
pub mod masterlist;

use crate::plugins::{self, Header};
use condition::Env;
use masterlist::{Level, Metadata};
use regex::Regex;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// LOOT masterlist repositories per Steam appid (github.com/loot/<repo>)
/// and the branch for the metadata syntax Hearth reads (v0.29: the
/// repositories' default branch on 2026-12-10).
/// OpenMW uses the Morrowind masterlist (LOOT has no OpenMW list).
pub const MASTERLIST_OPENMW: &str = "morrowind";

pub const MASTERLISTS: &[(u32, &str)] = &[(489830, "skyrimse"), (377160, "fallout4"), (22380, "falloutnv"), (22330, "oblivion"), (72850, "skyrim"), (22300, "fallout3"), (22320, "morrowind"), (1716740, "starfield"),
    // LOOT's defaults for these (game_settings.cpp getDefaultMasterlistRepositoryName).
    (611670, "skyrimse"), (611660, "fallout4"), (933480, "enderal"), (976620, "enderal"), (1014940, "oblivion"), (2623190, "oblivion")];
pub const BRANCH: &str = "v0.29";

pub fn masterlist_url(repo: &str) -> String {
    format!("https://raw.githubusercontent.com/loot/{repo}/{BRANCH}/masterlist.yaml")
}

pub fn prelude_url() -> String {
    format!("https://raw.githubusercontent.com/loot/prelude/{BRANCH}/prelude.yaml")
}

/// The active load order as players post it when asking for help: full
/// plugins with their hex index, light plugins as `FE:xxx` (the slot the
/// game gives them), off plugins left out.
pub fn load_order_text(r: &Report) -> String {
    let (mut full, mut light) = (0usize, 0usize);
    let mut out = String::new();
    for p in r.order.iter().filter(|p| !r.off.contains(p)) {
        if r.info.get(p).is_some_and(|i| i.light) {
            out.push_str(&format!("FE:{light:03X} {p}\n"));
            light += 1;
        } else {
            out.push_str(&format!("{full:02X}     {p}\n"));
            full += 1;
        }
    }
    out
}

/// The whole report as text, like LOOT's "Copy content": masterlist,
/// counts, general messages, then every plugin with its details.
pub fn report_text(r: &Report) -> String {
    let lvl = |l: Level| match l {
        Level::Error => "Error",
        Level::Warn => "Warning",
        Level::Say => "Note",
    };
    let mut s = String::new();
    if let Some(m) = &r.masterlist {
        s.push_str(&format!("{m}\n"));
    }
    let active = r.order.len() - r.off.len();
    s.push_str(&format!("{} plugins, {active} active; {} errors, {} warnings, {} notes\n", r.order.len(), r.count(Level::Error), r.count(Level::Warn), r.count(Level::Say)));
    if let Some(c) = &r.cycle {
        s.push_str(&format!("Sort failed: {c}\n"));
    }
    for n in r.notes.iter().filter(|n| n.plugin.is_none()) {
        s.push_str(&format!("{}: {}\n", lvl(n.level), n.text));
    }
    for (i, p) in r.order.iter().enumerate() {
        let info = r.info.get(p).cloned().unwrap_or_default();
        let mut bits: Vec<String> = Vec::new();
        if r.off.contains(p) {
            bits.push("inactive".into());
        }
        if info.master {
            bits.push("master".into());
        }
        if info.light {
            bits.push("light".into());
        }
        if info.empty {
            bits.push("empty".into());
        }
        if info.archives {
            bits.push("loads archive".into());
        }
        if let Some(v) = &info.version {
            bits.push(format!("v{v}"));
        }
        if let Some(c) = info.crc {
            bits.push(format!("CRC {c:08X}"));
        }
        if let Some(g) = r.groups.get(p) {
            bits.push(format!("group {g}"));
        }
        s.push_str(&format!("\n{i:>3} {p} [{}]\n", bits.join(", ")));
        if !info.current_tags.is_empty() {
            s.push_str(&format!("    Bash Tags in plugin: {}\n", info.current_tags.join(", ")));
        }
        if let Some(t) = r.tags.get(p) {
            s.push_str(&format!("    Bash Tags suggested: {}\n", t.join(", ")));
        }
        for n in r.notes.iter().filter(|n| n.plugin.as_deref() == Some(p.as_str())) {
            s.push_str(&format!("    {}: {}\n", lvl(n.level), n.text));
        }
    }
    s
}

/// One line of the sort report.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub plugin: Option<String>,
    pub level: Level,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub order: Vec<String>,
    pub moved: usize,
    /// A cycle in the hard rules: nothing was changed.
    pub cycle: Option<String>,
    pub notes: Vec<Note>,
    /// Group of every plugin (for the UI).
    pub groups: BTreeMap<String, String>,
    /// Every group defined (masterlist + user), for choosing one.
    pub group_names: Vec<String>,
    /// Description and "loads after" of every group.
    pub group_info: BTreeMap<String, (String, Vec<String>)>,
    /// Bash Tags suggested for plugins (for Wrye Bash's Bashed Patch):
    /// `Tag` to add, `-Tag` to remove (removal wins, LOOT docs `tag`).
    pub tags: BTreeMap<String, Vec<String>>,
    /// Plugins in the load order that are installed but off.
    pub off: Vec<String>,
    /// Where to get plugins (masterlist `url`): (link, name).
    pub urls: BTreeMap<String, Vec<(String, String)>>,
    /// Version, CRC and type of every plugin (what LOOT shows per plugin).
    pub info: BTreeMap<String, PluginInfo>,
    /// Where the masterlist came from and how old it is (set by the app).
    pub masterlist: Option<String>,
    /// Plugins that share records or archive assets with each plugin
    /// (LOOT's "show only plugins that conflict with" filter). Base game
    /// plugins (records not read) are matched through the records other
    /// plugins change in them; two base plugins are never compared.
    pub overlaps: BTreeMap<String, Vec<String>>,
    /// Each plugin's metadata (masterlist + user rules, conditions kept)
    /// as LOOT YAML, for "Copy metadata". Plugins without any are left out.
    pub metadata: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginInfo {
    pub version: Option<String>,
    pub crc: Option<u32>,
    pub master: bool,
    pub light: bool,
    /// Bash Tags already in the plugin's description (`{{BASH:...}}`,
    /// Wrye Bash's format; LOOT shows them as "current").
    pub current_tags: Vec<String>,
    /// The plugin has no records (LOOT's "Empty plugin" badge).
    pub empty: bool,
    /// The plugin loads at least one archive (BSA/BA2).
    pub archives: bool,
}

impl Report {
    pub fn count(&self, l: Level) -> usize {
        self.notes.iter().filter(|n| n.level == l).count()
    }
}

/// The game as conditions see it: files under the plugin folder (`Data/`,
/// `../` = game folder) and the active plugins.
pub struct GameEnv {
    data: PathBuf,
    active: Vec<String>,
    headers: HashMap<String, Header>,
    crc: RefCell<HashMap<String, Option<u32>>>,
    /// CRCs by (lower-case path, size, mtime), kept between sorts.
    crc_cache: RefCell<HashMap<String, (u64, i64, u32)>>,
    pe: RefCell<HashMap<String, Option<(String, String)>>>,
    /// Skyrim SE/Fallout 4: `.esm`/`.esl` make a master; older games:
    /// only the master flag (libloadorder docs, "Plugin Types").
    ext_masters: bool,
    /// Folders to look for files in, highest priority last (OpenMW).
    dirs: Vec<PathBuf>,
    /// The engine loads masters first (all but OpenMW, LOOT docs).
    masters_first: bool,
    /// Starfield's plugin flags (light 0x100, blueprint 0x800).
    starfield: bool,
}

impl GameEnv {
    pub fn new(data: &Path, active: &[String], headers: HashMap<String, Header>) -> GameEnv {
        GameEnv { data: data.to_path_buf(), active: active.to_vec(), headers, crc: Default::default(), crc_cache: Default::default(), pe: Default::default(), ext_masters: true, dirs: Vec::new(), masters_first: true, starfield: false }
    }

    pub fn starfield(mut self, on: bool) -> GameEnv {
        self.starfield = on;
        self
    }

    pub fn with_dirs(mut self, dirs: Vec<PathBuf>) -> GameEnv {
        self.dirs = dirs;
        self
    }

    pub fn masters_first(mut self, on: bool) -> GameEnv {
        self.masters_first = on;
        self
    }

    pub fn masters_by_extension(mut self, on: bool) -> GameEnv {
        self.ext_masters = on;
        self
    }

    /// Starts from CRCs computed by an earlier sort (checked against each
    /// file's size and modification time, so changed files are re-read).
    pub fn with_crc_cache(self, cache: HashMap<String, (u64, i64, u32)>) -> GameEnv {
        *self.crc_cache.borrow_mut() = cache;
        self
    }

    pub fn crc_cache(&self) -> HashMap<String, (u64, i64, u32)> {
        self.crc_cache.borrow().clone()
    }

    fn path(&self, rel: &str) -> Option<PathBuf> {
        self.dirs.iter().rev().find_map(|d| crate::fomod::resolve_ci(d, rel).filter(|p| p.exists())).or_else(|| crate::fomod::resolve_ci(&self.data, rel).filter(|p| p.exists()))
    }

    fn header(&self, plugin: &str) -> Option<Header> {
        if let Some(h) = self.headers.get(&plugin.to_ascii_lowercase()) {
            return Some(h.clone());
        }
        self.path(plugin).and_then(|p| plugins::read_header(&p).ok())
    }

    fn pe_versions(&self, rel: &str) -> Option<(String, String)> {
        let key = rel.to_ascii_lowercase();
        if let Some(v) = self.pe.borrow().get(&key) {
            return v.clone();
        }
        let v = self.path(rel).and_then(|p| pe_version(&p));
        self.pe.borrow_mut().insert(key, v.clone());
        v
    }
}

/// File and product version from a Windows executable's
/// `VS_FIXEDFILEINFO` (Microsoft docs: signature 0xFEEF04BD, then
/// dwStrucVersion, dwFileVersionMS/LS, dwProductVersionMS/LS).
pub fn pe_version(path: &Path) -> Option<(String, String)> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let sig = [0xBDu8, 0x04, 0xEF, 0xFE];
    let mut buf = vec![0u8; 1 << 20];
    let mut keep: Vec<u8> = Vec::new();
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            return None;
        }
        let mut window = std::mem::take(&mut keep);
        window.extend_from_slice(&buf[..n]);
        if let Some(i) = window.windows(4).position(|w| w == sig)
            && window.len() >= i + 24
        {
            let d = |o: usize| u32::from_le_bytes([window[i + o], window[i + o + 1], window[i + o + 2], window[i + o + 3]]);
            let v = |ms: u32, ls: u32| format!("{}.{}.{}.{}", ms >> 16, ms & 0xFFFF, ls >> 16, ls & 0xFFFF);
            return Some((v(d(8), d(12)), v(d(16), d(20))));
        }
        // Keep the tail so a signature across two reads is still found.
        keep = window[window.len().saturating_sub(24)..].to_vec();
    }
}

/// A version written in a plugin's description ("Version: 1.2", "v1.2").
pub fn description_version(d: &str) -> Option<String> {
    // The first version in the text, as libloot reads it (black-box tested
    // against libloot 0.29.8, docs/nexus.md round 8). Scanning left to
    // right:
    // 1. the first dotted version ("1.2", "0.78b.1", "1.0.0-beta.2",
    //    "1.2:3") that starts the text, follows whitespace or follows a
    //    "v", and is not followed by a digit or a comma (else the longest
    //    shorter one that is not);
    // 2. if there is none, the first plain number at the very start or
    //    right after "v".
    static TOKEN: std::sync::LazyLock<Option<Regex>> = std::sync::LazyLock::new(|| {
        Regex::new(r"(?i)^\d+[a-z0-9]*(?:\.\d+[a-z0-9]*)+(?:[-_:][a-z0-9]+(?:[.\-_:][a-z0-9]+)*)?$").ok()
    });
    let token = TOKEN.as_ref()?;
    let chars: Vec<(usize, char)> = d.char_indices().collect();
    for (k, &(i, c)) in chars.iter().enumerate() {
        if !c.is_ascii_digit() {
            continue;
        }
        let prev = if k == 0 { None } else { Some(chars[k - 1].1) };
        let after_v = matches!(prev, Some('v' | 'V'));
        if !(prev.is_none() || prev.is_some_and(char::is_whitespace) || after_v) {
            continue;
        }
        // Longest dotted version here whose next character is allowed.
        for e in (k + 1..=chars.len()).rev() {
            let end = chars.get(e).map_or(d.len(), |x| x.0);
            let next = chars.get(e).map(|x| x.1);
            if next.is_some_and(|n| n.is_ascii_digit() || n == ',') {
                continue;
            }
            if token.is_match(&d[i..end]) {
                return Some(d[i..end].to_owned());
            }
        }
    }
    for (k, &(i, c)) in chars.iter().enumerate() {
        if c.is_ascii_digit() && (k == 0 || matches!(chars[k - 1].1, 'v' | 'V')) {
            let end = chars[k..].iter().find(|x| !x.1.is_ascii_digit()).map_or(d.len(), |x| x.0);
            return Some(d[i..end].to_owned());
        }
    }
    None
}

/// Bash Tags written in a plugin description as `{{BASH:Tag1,Tag2}}`
/// (Wrye Bash's format, which LOOT reads too).
pub fn description_tags(d: &str) -> Vec<String> {
    let Some(start) = d.find("{{BASH:") else { return Vec::new() };
    let rest = &d[start + 7..];
    let Some(end) = rest.find("}}") else { return Vec::new() };
    let mut out: Vec<String> = Vec::new();
    for t in rest[..end].split(',').map(str::trim).filter(|t| !t.is_empty()) {
        if !out.iter().any(|o| o.eq_ignore_ascii_case(t)) {
            out.push(t.to_owned());
        }
    }
    out
}

/// Groups in load stages (what LOOT's group graph shows, as columns): a
/// group's stage is one more than the latest stage of the groups it loads
/// after. Unknown "after" names are ignored; a cycle stops growing.
pub fn group_stages(info: &BTreeMap<String, (String, Vec<String>)>) -> Vec<Vec<String>> {
    let mut stage: BTreeMap<&str, usize> = info.keys().map(|g| (g.as_str(), 0)).collect();
    for _ in 0..=info.len() {
        let mut changed = false;
        for (g, (_, after)) in info {
            let want = after.iter().filter_map(|a| stage.get(a.as_str())).map(|s| s + 1).max().unwrap_or(0);
            if want > stage[g.as_str()] && want <= info.len() {
                stage.insert(g, want);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let n = stage.values().max().map_or(0, |m| m + 1);
    let mut out = vec![Vec::new(); n];
    for (g, s) in stage {
        out[s].push(g.to_owned());
    }
    out
}

/// One plugin's metadata as a LOOT masterlist entry (what LOOT's "Copy
/// metadata" gives), or `None` when it has none.
pub fn plugin_yaml(name: &str, m: &masterlist::PluginMeta) -> Option<String> {
    let cond = |c: &Option<String>, ind: &str| c.as_ref().map(|c| format!("{ind}condition: {}\n", q(c))).unwrap_or_default();
    let mut s = format!("- name: {}\n", q(name));
    let start = s.len();
    if let Some(g) = &m.group {
        s.push_str(&format!("  group: {}\n", q(g)));
    }
    for (key, v) in [("after", &m.after), ("req", &m.req), ("inc", &m.inc)] {
        if v.is_empty() {
            continue;
        }
        s.push_str(&format!("  {key}:\n"));
        for f in v {
            if f.display.is_none() && f.detail.is_none() && f.condition.is_none() {
                s.push_str(&format!("    - {}\n", q(&f.name)));
                continue;
            }
            s.push_str(&format!("    - name: {}\n", q(&f.name)));
            if let Some(d) = &f.display {
                s.push_str(&format!("      display: {}\n", q(d)));
            }
            if let Some(d) = &f.detail {
                s.push_str(&format!("      detail: {}\n", q(d)));
            }
            s.push_str(&cond(&f.condition, "      "));
        }
    }
    if !m.msg.is_empty() {
        s.push_str("  msg:\n");
        for x in &m.msg {
            let kind = match x.level {
                Level::Say => "say",
                Level::Warn => "warn",
                Level::Error => "error",
            };
            s.push_str(&format!("    - type: {kind}\n      content: {}\n", q(x.md.as_deref().unwrap_or(&x.text))));
            s.push_str(&cond(&x.condition, "      "));
        }
    }
    if !m.tags.is_empty() {
        s.push_str("  tag:\n");
        for t in &m.tags {
            let name = if t.remove { format!("-{}", t.name) } else { t.name.clone() };
            match &t.condition {
                None => s.push_str(&format!("    - {}\n", q(&name))),
                Some(c) => s.push_str(&format!("    - name: {}\n      condition: {}\n", q(&name), q(c))),
            }
        }
    }
    for (key, v, counts) in [("dirty", &m.dirty, true), ("clean", &m.clean, false)] {
        if v.is_empty() {
            continue;
        }
        s.push_str(&format!("  {key}:\n"));
        for c in v {
            let (util, detail) = c.md.as_ref().map(|(u, d)| (u.as_str(), d.as_str())).unwrap_or((&c.util, &c.detail));
            s.push_str(&format!("    - crc: 0x{:08X}\n      util: {}\n", c.crc, q(util)));
            if counts {
                for (k, n) in [("itm", c.itm), ("udr", c.udr), ("nav", c.nav)] {
                    if n > 0 {
                        s.push_str(&format!("      {k}: {n}\n"));
                    }
                }
            }
            if !detail.is_empty() {
                s.push_str(&format!("      detail: {}\n", q(detail)));
            }
            s.push_str(&cond(&c.condition, "      "));
        }
    }
    if !m.urls.is_empty() {
        s.push_str("  url:\n");
        for (link, n) in &m.urls {
            s.push_str(&format!("    - link: {}\n", q(link)));
            if !n.is_empty() {
                s.push_str(&format!("      name: {}\n", q(n)));
            }
        }
    }
    (s.len() > start).then_some(s)
}

/// Which plugins share a record or an archive asset with which.
fn overlap_map(order: &[String], by_name: &HashMap<String, &PluginData>) -> BTreeMap<String, Vec<String>> {
    let mut pairs: HashSet<(usize, usize)> = HashSet::new();
    for pick in [0, 1] {
        let mut owners: HashMap<u64, Vec<usize>> = HashMap::new();
        for (i, p) in order.iter().enumerate() {
            let Some(d) = by_name.get(&p.to_ascii_lowercase()) else { continue };
            let keys = if pick == 0 { d.records.as_ref().map(|r| &r.keys[..]) } else { d.assets.as_deref() };
            for k in keys.unwrap_or_default() {
                let v = owners.entry(*k).or_default();
                if v.last() != Some(&i) {
                    v.push(i);
                }
            }
        }
        for v in owners.values().filter(|v| v.len() > 1) {
            for (x, &a) in v.iter().enumerate() {
                for &b in &v[x + 1..] {
                    pairs.insert((a.min(b), a.max(b)));
                }
            }
        }
    }
    // Plugins whose records were not read (the base game): a plugin that
    // changes one of their records conflicts with them.
    for (i, p) in order.iter().enumerate() {
        let Some(d) = by_name.get(&p.to_ascii_lowercase()) else { continue };
        for m in d.records.iter().flat_map(|r| r.touched.iter()) {
            if let Some(j) = order.iter().position(|o| o.eq_ignore_ascii_case(m))
                && by_name.get(&order[j].to_ascii_lowercase()).is_some_and(|b| b.records.is_none())
            {
                pairs.insert((i.min(j), i.max(j)));
            }
        }
    }
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut sorted: Vec<_> = pairs.into_iter().collect();
    sorted.sort_unstable();
    for (a, b) in sorted {
        out.entry(order[a].clone()).or_default().push(order[b].clone());
        out.entry(order[b].clone()).or_default().push(order[a].clone());
    }
    out
}

impl Env for GameEnv {
    fn exists(&self, path: &str) -> bool {
        self.path(path).is_some()
    }
    fn readable(&self, path: &str) -> bool {
        self.path(path).is_some_and(|p| std::fs::File::open(&p).is_ok() || std::fs::read_dir(&p).is_ok())
    }
    fn matching(&self, dir: &str, re: &Regex) -> Vec<String> {
        let base = if dir.is_empty() { Some(self.data.clone()) } else { self.path(dir) };
        base.and_then(|b| std::fs::read_dir(b).ok())
            .map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| re.is_match(n)).collect())
            .unwrap_or_default()
    }
    fn is_active(&self, plugin: &str) -> bool {
        self.active.iter().any(|a| a.eq_ignore_ascii_case(plugin))
    }
    fn active_plugins(&self) -> Vec<String> {
        self.active.clone()
    }
    fn is_master(&self, plugin: &str) -> bool {
        if !self.masters_first || !self.exists(plugin) {
            return false;
        }
        let h = self.header(plugin);
        if self.ext_masters { plugins::is_master(plugin, h.as_ref()) } else { h.is_some_and(|h| h.master) }
    }
    fn size(&self, path: &str) -> Option<u64> {
        self.path(path).and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len())
    }
    fn crc32(&self, path: &str) -> Option<u32> {
        let key = path.to_ascii_lowercase();
        if let Some(v) = self.crc.borrow().get(&key) {
            return *v;
        }
        let v = self.path(path).and_then(|p| {
            use std::io::Read;
            use std::os::unix::fs::MetadataExt;
            let md = std::fs::metadata(&p).ok()?;
            let ck = p.to_string_lossy().to_ascii_lowercase();
            if let Some(&(size, mtime, crc)) = self.crc_cache.borrow().get(&ck)
                && size == md.len()
                && mtime == md.mtime()
            {
                return Some(crc);
            }
            let mut f = std::fs::File::open(&p).ok()?;
            let mut h = crc32fast::Hasher::new();
            let mut buf = vec![0u8; 1 << 16];
            loop {
                let n = f.read(&mut buf).ok()?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            let crc = h.finalize();
            self.crc_cache.borrow_mut().insert(ck, (md.len(), md.mtime(), crc));
            Some(crc)
        });
        self.crc.borrow_mut().insert(key, v);
        v
    }
    fn version(&self, path: &str) -> Option<String> {
        let l = path.to_ascii_lowercase();
        if l.ends_with(".esp") || l.ends_with(".esm") || l.ends_with(".esl") {
            return self.header(path)?.description.as_deref().and_then(description_version);
        }
        self.pe_versions(path).map(|v| v.0)
    }
    fn product_version(&self, path: &str) -> Option<String> {
        self.pe_versions(path).map(|v| v.1)
    }
    fn description(&self, path: &str) -> Option<String> {
        self.header(path)?.description
    }
    fn is_blueprint_master(&self, plugin: &str) -> bool {
        self.starfield && self.header(plugin).is_some_and(|h| plugins::is_blueprint(&h)) && self.is_master(plugin)
    }
    fn is_light(&self, plugin: &str) -> bool {
        let esl = plugin.to_ascii_lowercase().ends_with(".esl");
        match self.header(plugin) {
            Some(h) if self.starfield => plugins::starfield_scale(plugin, &h) == plugins::Scale::Small,
            Some(h) => h.light || esl,
            None => esl,
        }
    }
    fn is_executable(&self, path: &str) -> bool {
        use std::io::Read;
        let mut b = [0u8; 2];
        self.path(path).and_then(|p| std::fs::File::open(p).ok()).is_some_and(|mut f| f.read_exact(&mut b).is_ok() && &b == b"MZ")
    }
}

/// Plugins and edges of one graph (masters or non-masters).
struct Graph {
    adj: Vec<Vec<usize>>,
    /// Plugin names, for debug traces only.
    names: Vec<String>,
}

impl Graph {
    /// A pinning edge: only when the order is not already implied.
    fn tie(&mut self, from: usize, to: usize) {
        if from != to && !self.path(from, to) {
            self.add_tie(from, to);
        }
    }

    /// The `current -> next` edge: added unless that very edge is there
    /// (an implied order still gets its own edge, as in libloot).
    fn tie_next(&mut self, from: usize, to: usize) {
        if from != to && !self.adj[from].contains(&to) {
            self.add_tie(from, to);
        }
    }

    fn add_tie(&mut self, from: usize, to: usize) {
        self.add(from, to);
        self.ll(format!("Adding Tie Break edge from \"{}\" to \"{}\".", self.nm(from), self.nm(to)));
    }

    /// Debug: a plugin's name (or its index).
    fn nm(&self, v: usize) -> String {
        self.names.get(v).cloned().unwrap_or_else(|| v.to_string())
    }

    /// Debug: a line in libloot's own log wording (`HEARTH_LOOT_LL=1`), so
    /// a differential test can compare the two step by step.
    fn ll(&self, line: String) {
        if !self.names.is_empty() && std::env::var_os("HEARTH_LOOT_LL").is_some() {
            eprintln!("LL: {line}");
        }
    }

    fn clone_graph(&self) -> Graph {
        Graph { adj: self.adj.clone(), names: self.names.clone() }
    }

    fn new(n: usize) -> Graph {
        Graph { adj: vec![Vec::new(); n], names: Vec::new() }
    }
    /// Adds an edge (an existing edge stays where it is: libloot does not
    /// add an edge that is already there).
    fn add(&mut self, from: usize, to: usize) {
        if from != to && !self.adj[from].contains(&to) {
            self.adj[from].push(to);
        }
    }
    fn path(&self, from: usize, to: usize) -> bool {
        let mut seen = vec![false; self.adj.len()];
        let mut stack = vec![from];
        while let Some(x) = stack.pop() {
            if x == to {
                return true;
            }
            if std::mem::replace(&mut seen[x], true) {
                continue;
            }
            stack.extend(self.adj[x].iter().copied());
        }
        false
    }
    /// A cycle, as node indices, if there is one.
    fn find_cycle(&self) -> Option<Vec<usize>> {
        let n = self.adj.len();
        let mut state = vec![0u8; n]; // 0 new, 1 on stack, 2 done
        let mut stack: Vec<(usize, usize)> = Vec::new();
        let mut path: Vec<usize> = Vec::new();
        for s in 0..n {
            if state[s] != 0 {
                continue;
            }
            stack.push((s, 0));
            state[s] = 1;
            path.push(s);
            while let Some((x, i)) = stack.pop() {
                if let Some(&y) = self.adj[x].get(i) {
                    stack.push((x, i + 1));
                    match state[y] {
                        0 => {
                            state[y] = 1;
                            path.push(y);
                            stack.push((y, 0));
                        }
                        1 => {
                            let at = path.iter().position(|&p| p == y).unwrap_or(0);
                            let mut c = path[at..].to_vec();
                            c.push(y);
                            return Some(c);
                        }
                        _ => {}
                    }
                } else {
                    state[x] = 2;
                    path.pop();
                }
            }
        }
        None
    }
    /// A path from `from` to `to` (breadth-first, newest edges first),
    /// including both ends. Which of two paths is found matters (every
    /// plugin on it gets pinned); this is the search that matched libloot
    /// best in differential tests.
    fn path_list(&self, from: usize, to: usize) -> Option<Vec<usize>> {
        let mut prev = vec![usize::MAX; self.adj.len()];
        let mut seen = vec![false; self.adj.len()];
        let mut q = std::collections::VecDeque::from([from]);
        seen[from] = true;
        while let Some(x) = q.pop_front() {
            if x == to {
                let mut p = vec![to];
                let mut c = to;
                while c != from {
                    c = prev[c];
                    p.push(c);
                }
                p.reverse();
                return Some(p);
            }
            for &y in self.adj[x].iter().rev() {
                if !std::mem::replace(&mut seen[y], true) {
                    prev[y] = x;
                    q.push_back(y);
                }
            }
        }
        None
    }

    /// LOOT's tie-break (libloot docs/api/sorting.rst "Tie-break edges"
    /// and "Pinning vertex positions"; the steps the docs leave open were
    /// settled by comparing with libloot's own trace, 2026-12-11).
    /// Vertices are in current load order; for each (current, next) pair:
    /// - no path from next to current, current not placed yet: the edge
    ///   current -> next (first pair: unless that very edge exists; later
    ///   pairs: unless the order is already implied), and current joins
    ///   the end of the new order;
    /// - no path, current already placed: the edge current -> next unless
    ///   that very edge exists or next already has a place; next is
    ///   pinned when current is not the last placed plugin;
    /// - a path, first pair: the path (ending with current) starts the new
    ///   order;
    /// - a path, later pairs: every plugin on it except current is pinned,
    ///   then current joins the end if it has no place yet.
    ///
    /// Pinning puts a plugin right after the last placed plugin it does
    /// not have to precede, adding edges so later checks see it. The result
    /// is a topological sort of the graph with all these edges.
    fn loot_tiebreak(&mut self) -> Option<Vec<usize>> {
        let n = self.adj.len();
        if n == 0 {
            return Some(Vec::new());
        }
        let mut lo: Vec<usize> = Vec::new();
        let mut done = vec![false; n];
        fn pin(g: &mut Graph, lo: &mut Vec<usize>, done: &mut [bool], u: usize) {
            if done[u] {
                g.ll(format!("The plugin \"{}\" has already been processed, skipping it.", g.nm(u)));
                return;
            }
            match (0..lo.len()).rev().find(|&i| !g.path(u, lo[i])) {
                Some(i) => {
                    g.tie(lo[i], u);
                    if i + 1 < lo.len() {
                        g.tie(u, lo[i + 1]);
                        g.ll(format!("The plugin \"{}\" loads before \"{}\" in the new load order.", g.nm(u), g.nm(lo[i + 1])));
                    } else {
                        g.ll(format!("The plugin \"{}\" loads at the end of the new load order so far.", g.nm(u)));
                    }
                    lo.insert(i + 1, u);
                }
                None => {
                    match lo.first() {
                        Some(&first) => g.ll(format!("The plugin \"{}\" loads before \"{}\" in the new load order.", g.nm(u), g.nm(first))),
                        None => g.ll(format!("The plugin \"{}\" loads at the end of the new load order so far.", g.nm(u))),
                    }
                    lo.insert(0, u);
                }
            }
            done[u] = true;
        }
        for i in 0..n - 1 {
            let (cur, next) = (i, i + 1);
            match self.path_list(next, cur) {
                Some(path) if i == 0 => {
                    self.ll(format!(
                        "The path ends with the first plugin checked, treating the following path as the start of the load order: {}",
                        path.iter().map(|&v| self.nm(v)).collect::<Vec<_>>().join(", ")
                    ));
                    for v in path {
                        lo.push(v);
                        done[v] = true;
                    }
                }
                Some(path) => {
                    for &v in &path[..path.len() - 1] {
                        pin(self, &mut lo, &mut done, v);
                    }
                    if !done[cur] {
                        lo.push(cur);
                        done[cur] = true;
                    }
                }
                None if !done[cur] => {
                    // The first pair always gets its edge; later ones only
                    // when the order is not already implied.
                    if i == 0 {
                        self.tie_next(cur, next);
                    } else {
                        self.tie(cur, next);
                    }
                    lo.push(cur);
                    done[cur] = true;
                    self.ll(format!("The plugin \"{}\" loads at the end of the new load order so far.", self.nm(cur)));
                }
                None if lo.last() != Some(&cur) => {
                    if !done[next] {
                        self.tie_next(cur, next);
                    }
                    self.ll(format!("The plugin \"{}\" has already been processed and is not the last in the new load order, determining where to place \"{}\".", self.nm(cur), self.nm(next)));
                    pin(self, &mut lo, &mut done, next);
                }
                None => {
                    if !done[next] {
                        self.tie_next(cur, next);
                    }
                }
            }
        }
        self.topo_by_index()
    }

    /// A topological order; among free vertices the lowest index first.
    fn topo_by_index(&self) -> Option<Vec<usize>> {
        let n = self.adj.len();
        let mut indeg = vec![0usize; n];
        for v in self.adj.iter().flatten() {
            indeg[*v] += 1;
        }
        let mut ready: std::collections::BTreeSet<usize> = (0..n).filter(|&i| indeg[i] == 0).collect();
        let mut out = Vec::with_capacity(n);
        while let Some(x) = ready.pop_first() {
            out.push(x);
            for &y in &self.adj[x] {
                indeg[y] -= 1;
                if indeg[y] == 0 {
                    ready.insert(y);
                }
            }
        }
        (out.len() == n).then_some(out)
    }

    /// The current order (vertex index order), changed only where edges
    /// demand it: each vertex, in turn, goes right before the earliest
    /// already placed vertex it must precede, else at the end. Like LOOT's
    /// tie-break "pinning" (docs/api/sorting.rst), a plugin that has to
    /// load earlier moves back just far enough, and everything else keeps
    /// its relative order. Valid for any acyclic graph: a vertex that must
    /// come before the new one also precedes everything it precedes.
    fn insertion_order(&self) -> Vec<usize> {
        let mut list: Vec<usize> = Vec::with_capacity(self.adj.len());
        let mut pos = vec![usize::MAX; self.adj.len()];
        for v in 0..self.adj.len() {
            // Earliest placed vertex reachable from v.
            let mut seen = vec![false; self.adj.len()];
            let mut stack = self.adj[v].clone();
            let mut at = list.len();
            while let Some(x) = stack.pop() {
                if std::mem::replace(&mut seen[x], true) {
                    continue;
                }
                if pos[x] != usize::MAX {
                    at = at.min(pos[x]);
                }
                stack.extend(self.adj[x].iter().copied());
            }
            list.insert(at, v);
            for (i, &x) in list.iter().enumerate().skip(at) {
                pos[x] = i;
            }
        }
        list
    }

}

/// What the sort needs for each plugin.
pub struct PluginData {
    pub name: String,
    pub header: Option<Header>,
    /// The plugin's records (keys, override count).
    pub records: Option<plugins::Records>,
    /// Hashes of the asset paths in the archives the plugin loads.
    pub assets: Option<Vec<u64>>,
}

/// A stable 64-bit key for an asset path (paths are compared, not the
/// archives' own weak hashes).
pub fn asset_key(path: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    h.finish()
}

/// Groups each group loads after, recursively (cycles stop the walk).
/// LOOT's group edges (libloot docs/api/sorting.rst "Group edges"): a
/// depth-first search of the groups graph from every group (roots first,
/// longest path first), keeping the path of edges; on each edge, edges go
/// from every plugin in the path's groups to every plugin in the edge's
/// target group, unless that would close a cycle. The first pass ignores
/// plugins in `default`; a last search from `default` includes them.
/// Details the docs leave open were settled by differential tests against
/// libloot (2026-12-11): groups in byte order of their names, a group's
/// edges in the order they were defined, and each start searches with
/// its own visited set.
/// `groups`: (name, loads after); `members`: plugins of each group
/// (graph indices, in lexicographical order of their names).
fn add_group_edges(g: &mut Graph, groups: &[(String, Vec<String>)], members: &HashMap<String, Vec<usize>>) {
    let n = groups.len();
    let idx: HashMap<&str, usize> = groups.iter().enumerate().map(|(i, (name, _))| (name.as_str(), i)).collect();
    // Edges after -> group, in the order they are defined.
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut indeg = vec![0usize; n];
    for (i, (_, after)) in groups.iter().enumerate() {
        for a in after {
            if let Some(&j) = idx.get(a.as_str())
                && !out[j].contains(&i)
            {
                out[j].push(i);
                indeg[i] += 1;
            }
        }
    }
    // Longest path (in edges) starting at each group.
    fn longest(v: usize, out: &[Vec<usize>], memo: &mut [Option<usize>], depth: usize) -> usize {
        if let Some(x) = memo[v] {
            return x;
        }
        let x = if depth > out.len() { 0 } else { out[v].iter().map(|&w| 1 + longest(w, out, memo, depth + 1)).max().unwrap_or(0) };
        memo[v] = Some(x);
        x
    }
    let mut memo = vec![None; n];
    let mut roots: Vec<usize> = (0..n).filter(|&v| indeg[v] == 0).collect();
    roots.sort_by_key(|&v| std::cmp::Reverse(longest(v, &out, &mut memo, 0)));
    let starts: Vec<usize> = roots.iter().copied().chain((0..n).filter(|v| indeg[*v] != 0)).collect();
    let default = idx.get("default").copied();
    let add_from = |g: &mut Graph, path: &[usize], target: usize, skip_default: bool| {
        for &src in path {
            if skip_default && Some(src) == default {
                continue;
            }
            for &p in members.get(&groups[src].0).map(Vec::as_slice).unwrap_or(&[]) {
                for &q in members.get(&groups[target].0).map(Vec::as_slice).unwrap_or(&[]) {
                    if p == q || g.adj[p].contains(&q) {
                        continue;
                    }
                    if g.path(q, p) {
                        g.ll(format!("Skipping a \"Masterlist Group\" edge from \"{}\" to \"{}\" as it would create a cycle.", g.nm(p), g.nm(q)));
                    } else {
                        g.add(p, q);
                        g.ll(format!("Adding Masterlist Group edge from \"{}\" to \"{}\".", g.nm(p), g.nm(q)));
                    }
                }
            }
        }
    };
    /// Adds plugin edges from a path of groups to a target group.
    type AddFrom<'a> = dyn Fn(&mut Graph, &[usize], usize, bool) + 'a;
    fn dfs(v: usize, path: &mut Vec<usize>, seen: &mut [bool], out: &[Vec<usize>], g: &mut Graph, skip_default: bool, add_from: &AddFrom) {
        seen[v] = true;
        path.push(v);
        for &w in &out[v] {
            add_from(g, path, w, skip_default);
            if !seen[w] {
                dfs(w, path, seen, out, g, skip_default, add_from);
            }
        }
        path.pop();
    }
    // Each search has its own visited set (a group reached again from
    // another start is searched again, so its plugins and the ones after
    // it get edges from this start's groups too); a group already
    // searched is not used as a start again.
    let mut finished = vec![false; n];
    for &s in &starts {
        if !finished[s] {
            let mut seen = vec![false; n];
            dfs(s, &mut Vec::new(), &mut seen, &out, g, true, &add_from);
            for (f, v) in finished.iter_mut().zip(&seen) {
                *f |= *v;
            }
        }
    }
    if let Some(d) = default {
        let mut seen = vec![false; n];
        dfs(d, &mut Vec::new(), &mut seen, &out, g, false, &add_from);
    }
}

/// The groups graph's vertices in LOOT's order (byte order of the
/// names), with what each loads after; `default` is always there.
fn group_vertices(meta: &Metadata) -> Vec<(String, Vec<String>)> {
    let mut v: Vec<(String, Vec<String>)> = meta.groups.iter().map(|x| (x.name.clone(), x.after.clone())).collect();
    if !v.iter().any(|(n, _)| n == "default") {
        v.push(("default".into(), Vec::new()));
    }
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}


/// Sorts `order` (the first `fixed` entries are the base game, kept as
/// they are) with `meta` and the plugins' own data; `env` answers
/// conditions. Missing or unreadable plugins keep their place.
pub fn sort(order: &[String], fixed: usize, data: &[PluginData], meta: &Metadata, env: &dyn Env) -> Report {
    let fixed = fixed.min(order.len());
    let by_name: HashMap<String, &PluginData> = data.iter().map(|d| (d.name.to_ascii_lowercase(), d)).collect();
    let mut notes = Vec::new();
    let groups = meta.group_graph();
    let mut group_names: Vec<String> = groups.keys().cloned().collect();
    group_names.sort();
    let group_info: BTreeMap<String, (String, Vec<String>)> = group_names
        .iter()
        .map(|g| (g.clone(), (meta.groups.iter().find(|x| &x.name == g).map(|x| masterlist::plain(&x.description)).unwrap_or_default(), groups.get(g).cloned().unwrap_or_default())))
        .collect();
    let metas: Vec<masterlist::PluginMeta> = order.iter().map(|p| meta.for_plugin(p)).collect();
    let mut group_of: BTreeMap<String, String> = BTreeMap::new();
    let mut tags: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let off: Vec<String> = order.iter().filter(|p| !env.is_active(p)).cloned().collect();
    let mut urls: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let info: BTreeMap<String, PluginInfo> = order
        .iter()
        .map(|p| {
            let h = by_name.get(&p.to_ascii_lowercase()).and_then(|d| d.header.as_ref());
            let i = PluginInfo {
                version: h.and_then(|h| h.description.as_deref()).and_then(description_version),
                crc: env.crc32(p),
                master: env.is_master(p),
                light: env.is_light(p),
                current_tags: h.and_then(|h| h.description.as_deref()).map(description_tags).unwrap_or_default(),
                empty: by_name.get(&p.to_ascii_lowercase()).and_then(|d| d.records.as_ref()).is_some_and(|r| r.keys.is_empty()),
                archives: by_name.get(&p.to_ascii_lowercase()).is_some_and(|d| d.assets.is_some()),
            };
            (p.clone(), i)
        })
        .collect();
    let overlaps = overlap_map(order, &by_name);
    let metadata: BTreeMap<String, String> = order.iter().zip(&metas).filter_map(|(p, m)| plugin_yaml(p, m).map(|y| (p.clone(), y))).collect();
    for g in &meta.globals {
        if condition::holds(g.condition.as_deref(), env) {
            notes.push(Note { plugin: None, level: g.level, text: g.text.clone() });
        }
    }
    // Messages for every plugin (base game ones too).
    for (i, p) in order.iter().enumerate() {
        let m = &metas[i];
        let d = by_name.get(&p.to_ascii_lowercase());
        let mut note = |level, text: String| notes.push(Note { plugin: Some(p.clone()), level, text });
        if d.is_some_and(|d| d.header.is_none()) && i >= fixed && !p.to_ascii_lowercase().ends_with(".omwscripts") {
            note(Level::Error, format!("{p} could not be read (not a valid plugin)"));
        }
        if env.is_active(p) {
            for master in d.and_then(|d| d.header.as_ref()).map(|h| h.masters.clone()).unwrap_or_default() {
                if !env.is_active(&master) {
                    let why = if order.iter().any(|o| o.eq_ignore_ascii_case(&master)) { "is installed but off" } else { "is not installed" };
                    note(Level::Error, format!("{p} needs {master}, which {why}"));
                }
            }
        }
        for r in m.req.iter().filter(|r| condition::holds(r.condition.as_deref(), env)) {
            if !env.exists(&r.name) {
                note(Level::Error, format!("{p} requires {}{}", r.shown(), r.detail.as_deref().map(|d| format!(". {}", masterlist::plain(d))).unwrap_or_default()));
            }
        }
        for r in m.inc.iter().filter(|r| condition::holds(r.condition.as_deref(), env)) {
            if env.exists(&r.name) && (!is_plugin_name(&r.name) || env.is_active(&r.name)) {
                note(Level::Error, format!("{p} is incompatible with {}{}", r.shown(), r.detail.as_deref().map(|d| format!(". {}", masterlist::plain(d))).unwrap_or_default()));
            }
        }
        for msg in m.msg.iter().filter(|x| condition::holds(x.condition.as_deref(), env)) {
            note(msg.level, msg.text.clone());
        }
        if !m.dirty.is_empty()
            && let Some(crc) = env.crc32(p)
        {
            for c in m.dirty.iter().filter(|c| c.crc == crc && condition::holds(c.condition.as_deref(), env)) {
                let mut parts = Vec::new();
                for (n, what) in [(c.itm, "identical-to-master"), (c.udr, "deleted records"), (c.nav, "deleted navmeshes")] {
                    if n > 0 {
                        parts.push(format!("{n} {what}"));
                    }
                }
                note(Level::Warn, format!("{p} has dirty edits ({}): clean it with {}", parts.join(", "), c.util));
            }
        }
        if !m.urls.is_empty() {
            urls.insert(p.clone(), m.urls.clone());
        }
        if !m.clean.is_empty()
            && let Some(crc) = env.crc32(p)
            && let Some(c) = m.clean.iter().find(|c| c.crc == crc && condition::holds(c.condition.as_deref(), env))
        {
            note(Level::Say, format!("{p} is verified clean by {}", c.util));
        }
        let mut add: Vec<String> = Vec::new();
        let mut remove: Vec<String> = Vec::new();
        for t in m.tags.iter().filter(|t| condition::holds(t.condition.as_deref(), env)) {
            let list = if t.remove { &mut remove } else { &mut add };
            if !list.contains(&t.name) {
                list.push(t.name.clone());
            }
        }
        add.retain(|a| !remove.contains(a));
        // A suggestion the plugin already carries is not shown (LOOT).
        if let Some(cur) = info.get(p).map(|i| &i.current_tags) {
            add.retain(|a| !cur.iter().any(|c| c.eq_ignore_ascii_case(a)));
        }
        let suggested: Vec<String> = add.into_iter().chain(remove.into_iter().map(|r| format!("-{r}"))).collect();
        if !suggested.is_empty() {
            tags.insert(p.clone(), suggested);
        }
        let g = m.group.clone().unwrap_or_else(|| "default".into());
        if !groups.contains_key(&g) {
            note(Level::Warn, format!("{p}: group \"{g}\" is not defined; using default"));
            group_of.insert(p.clone(), "default".into());
        } else {
            group_of.insert(p.clone(), g);
        }
    }
    // Two graphs: masters, then everything else (base game stays first).
    let rest: Vec<usize> = (fixed..order.len()).collect();
    let is_master = |i: &usize| match by_name.get(&order[*i].to_ascii_lowercase()).and_then(|d| d.header.as_ref()) {
        Some(_) => env.is_master(&order[*i]),
        None => plugins::is_master(&order[*i], None),
    };
    // Starfield: blueprint masters load after everything else (a third
    // graph, LOOT docs "Create plugin graph vertices").
    let (blueprints, rest): (Vec<usize>, Vec<usize>) = rest.into_iter().partition(|&i| env.is_blueprint_master(&order[i]));
    let (masters, others): (Vec<usize>, Vec<usize>) = rest.into_iter().partition(is_master);
    // LOOT's validation: a rule that loads a blueprint master before a
    // plugin cannot be met; depending on one (as a master) only warns.
    for (i, p) in order.iter().enumerate() {
        if blueprints.contains(&i) {
            continue;
        }
        let m = &metas[i];
        for f in m.after.iter().chain(m.req.iter()).filter(|f| condition::holds(f.condition.as_deref(), env)) {
            if let Some(j) = order.iter().position(|o| o.eq_ignore_ascii_case(&f.name))
                && blueprints.contains(&j)
            {
                return Report {
                    order: order.to_vec(),
                    moved: 0,
                    cycle: Some(format!("{p} has a rule to load after {}, a blueprint master; blueprint masters always load last. Fix or remove that rule.", order[j])),
                    notes,
                    groups: group_of,
                    group_names,
                    group_info,
                    tags,
                    off,
                    urls,
                    info,
                    masterlist: None,
                    overlaps,
                    metadata,
                };
            }
        }
        if let Some(h) = by_name.get(&p.to_ascii_lowercase()).and_then(|d| d.header.as_ref()) {
            for master in &h.masters {
                if order.iter().position(|o| o.eq_ignore_ascii_case(master)).is_some_and(|j| blueprints.contains(&j)) {
                    notes.push(Note { plugin: Some(p.clone()), level: Level::Warn, text: format!("{p} needs the blueprint master {master}, which loads after it") });
                }
            }
        }
    }
    // LOOT's validation (docs/api/sorting.rst): metadata that makes a
    // master load after a non-master cannot be satisfied (masters always
    // load first), so the sort stops with a cycle instead of ignoring it.
    let master_set: HashSet<usize> = masters.iter().copied().chain(0..fixed).collect();
    // A master whose own header lists a non-master: the game would load
    // that file after it, so LOOT reports an error and the sort fails.
    for &mi in &masters {
        let heads = by_name.get(&order[mi].to_ascii_lowercase()).and_then(|d| d.header.as_ref()).map(|h| h.masters.clone()).unwrap_or_default();
        if let Some((j, _)) = heads.iter().find_map(|h| order.iter().position(|o| o.eq_ignore_ascii_case(h)).filter(|j| *j >= fixed && !master_set.contains(j)).map(|j| (j, h))) {
            let text = format!("{} is a master and depends on the non-master plugin {}. This can break the game, and sorting fails while it is installed.", order[mi], order[j]);
            notes.push(Note { plugin: Some(order[mi].clone()), level: Level::Error, text: text.clone() });
            return Report { order: order.to_vec(), moved: 0, cycle: Some(text), notes, groups: group_of, group_names, group_info, tags, off, urls, info, masterlist: None, overlaps, metadata };
        }
    }
    for &mi in &masters {
        let m = &metas[mi];
        for f in m.after.iter().chain(m.req.iter()).filter(|f| condition::holds(f.condition.as_deref(), env)) {
            if let Some(j) = order.iter().position(|o| o.eq_ignore_ascii_case(&f.name))
                && j >= fixed
                && !master_set.contains(&j)
            {
                return Report {
                    order: order.to_vec(),
                    moved: 0,
                    cycle: Some(format!(
                        "{} is a master but a rule says it loads after {}, which is not a master; masters always load first. Fix or remove that rule.",
                        order[mi], order[j]
                    )),
                    notes,
                    groups: group_of,
                    group_names,
                    group_info,
                    tags,
                    off,
                    urls,
                    info,
                    masterlist: None,
                    overlaps,
                    metadata,
                };
            }
        }
    }
    let mut out: Vec<String> = order[..fixed].to_vec();
    for (pi, part) in [masters, others, blueprints].into_iter().enumerate() {
        let n = part.len();
        let local: HashMap<String, usize> = part.iter().enumerate().map(|(li, &gi)| (order[gi].to_ascii_lowercase(), li)).collect();
        let find = |name: &str| local.get(&name.to_ascii_lowercase()).copied();
        let mut g = Graph::new(n);
        // Hard edges plugin by plugin in lexicographical order (LOOT: the
        // graph's vertices are added sorted, then edges per vertex).
        let mut lex_hard: Vec<(usize, usize)> = part.iter().copied().enumerate().collect();
        lex_hard.sort_by_key(|&(_, gi)| order[gi].to_lowercase());
        for (li, gi) in lex_hard {
            let p = &order[gi];
            let m = &metas[gi];
            let d = by_name.get(&p.to_ascii_lowercase());
            for master in d.and_then(|d| d.header.as_ref()).map(|h| h.masters.clone()).unwrap_or_default() {
                if let Some(j) = find(&master) {
                    g.add(j, li);
                }
            }
            for f in m.req.iter().chain(m.after.iter()).filter(|f| condition::holds(f.condition.as_deref(), env)) {
                if let Some(j) = find(&f.name) {
                    g.add(j, li);
                }
            }
        }
        if let Some(c) = g.find_cycle() {
            let names: Vec<&str> = c.iter().map(|&li| order[part[li]].as_str()).collect();
            return Report {
                order: order.to_vec(),
                moved: 0,
                cycle: Some(format!("These rules contradict each other: {}. Fix or remove one of them (masters, requirements or \"load after\").", names.join(" → "))),
                notes,
                groups: group_of,
                group_names,
                group_info,
                tags,
                off,
                urls,
                info,
                masterlist: None,
                overlaps,
                metadata,
            };
        }
        // Group edges (LOOT's depth-first search over the groups graph).
        let mut lex: Vec<usize> = (0..n).collect();
        lex.sort_by_key(|&li| order[part[li]].to_lowercase());
        let mut members: HashMap<String, Vec<usize>> = HashMap::new();
        for li in lex {
            members.entry(group_of[&order[part[li]]].clone()).or_default().push(li);
        }
        if std::env::var_os("HEARTH_LOOT_LL").is_some() {
            g.names = part.iter().map(|&gi| order[gi].clone()).collect();
            g.ll("Adding edges based on plugin group memberships...".into());
        }
        add_group_edges(&mut g, &group_vertices(meta), &members);
        g.names.clear();
        // Overlap edges: shared records or shared archive assets.
        let mut owners: HashMap<u64, Vec<usize>> = HashMap::new();
        let mut asset_owners: HashMap<u64, Vec<usize>> = HashMap::new();
        let mut overrides = vec![0usize; n];
        let mut assets = vec![0usize; n];
        for (li, &gi) in part.iter().enumerate() {
            let d = by_name.get(&order[gi].to_ascii_lowercase());
            if let Some(recs) = d.and_then(|d| d.records.as_ref()) {
                // Morrowind with a missing master: all records count (LOOT docs).
                overrides[li] = recs.overrides.unwrap_or(recs.keys.len());
                for k in &recs.keys {
                    let v = owners.entry(*k).or_default();
                    if v.last() != Some(&li) {
                        v.push(li);
                    }
                }
            }
            if let Some(keys) = d.and_then(|d| d.assets.as_ref()) {
                assets[li] = keys.len();
                for k in keys {
                    let v = asset_owners.entry(*k).or_default();
                    if v.last() != Some(&li) {
                        v.push(li);
                    }
                }
            }
        }
        fn pairs_of<'a>(lists: impl Iterator<Item = &'a Vec<usize>>) -> HashSet<(usize, usize)> {
            let mut pairs = HashSet::new();
            // Something nearly every plugin touches says nothing about order.
            for v in lists.filter(|v| v.len() > 1 && v.len() <= 256) {
                for (x, &a) in v.iter().enumerate() {
                    for &b in &v[x + 1..] {
                        pairs.insert((a.min(b), a.max(b)));
                    }
                }
            }
            pairs
        }
        let rec_pairs = pairs_of(owners.values());
        let asset_pairs = pairs_of(asset_owners.values());
        // LOOT's order (docs/api/sorting.rst "Overlap edges"): plugins in
        // lexicographical order; each plugin that overrides records or loads
        // assets is compared with every other plugin, also in that order. When edges
        // contradict each other, the ones tried first win, so the order
        // matters.
        let mut lex: Vec<usize> = (0..n).collect();
        lex.sort_by_key(|&li| order[part[li]].to_lowercase());
        let mut overlap: Vec<(usize, usize)> = Vec::new();
        for &a in &lex {
            // Skipped only when it overrides nothing and loads no assets.
            if overrides[a] == 0 && assets[a] == 0 {
                continue;
            }
            for &b in lex.iter().filter(|&&b| b != a) {
                let key = (a.min(b), a.max(b));
                let (recs, assets_shared) = (rec_pairs.contains(&key), asset_pairs.contains(&key));
                if !recs && !assets_shared || (overrides[a] == overrides[b] && assets[a] == assets[b]) {
                    continue;
                }
                // Records decide when they overlap with different counts;
                // otherwise assets decide, but only when the archives share
                // files (checked against libloot's results).
                let edge = if recs && overrides[a] != overrides[b] {
                    if overrides[a] > overrides[b] { Some((a, b)) } else { Some((b, a)) }
                } else if !assets_shared {
                    None
                } else {
                    match assets[a].cmp(&assets[b]) {
                        std::cmp::Ordering::Greater => Some((a, b)),
                        std::cmp::Ordering::Less => Some((b, a)),
                        std::cmp::Ordering::Equal => None,
                    }
                };
                overlap.extend(edge);
            }
        }
        // Added one by one, in that order; skipped when it would close a
        // cycle.
        if std::env::var_os("HEARTH_LOOT_LL").is_some() {
            g.names = part.iter().map(|&gi| order[gi].clone()).collect();
        }
        for (a, b) in overlap {
            // Skipped when it would close a cycle.
            if a != b && !g.path(b, a) {
                if !g.adj[a].contains(&b) {
                    g.ll(format!("Adding Overlap edge from \"{}\" to \"{}\".", g.nm(a), g.nm(b)));
                }
                g.add(a, b);
            }
        }
        g.names.clear();
        if std::env::var_os("HEARTH_LOOT_DEBUG").is_some() {
            for (a, outs) in g.adj.iter().enumerate() {
                for &b in outs {
                    eprintln!("edge {} -> {}", order[part[a]], order[part[b]]);
                }
            }
        }
        // Keep the current order wherever the rules allow (LOOT's
        // tie-break). In LOOT the official plugins are the first vertices of
        // the masters graph, so a stand-in for them leads that walk (it
        // decides how the first pair is treated) and is dropped afterwards.
        let lead = pi == 0 && fixed > 0;
        let mut tg = if lead {
            let mut t = Graph::new(n + 1);
            for (a, outs) in g.adj.iter().enumerate() {
                for &b in outs {
                    t.add(a + 1, b + 1);
                }
            }
            // Like libloot's own vertex for them: edges only to plugins
            // that have a base game plugin as a master.
            let base: Vec<String> = order[..fixed].iter().map(|b| b.to_ascii_lowercase()).collect();
            for v in 1..=n {
                let masters = by_name.get(&order[part[v - 1]].to_ascii_lowercase()).and_then(|d| d.header.as_ref()).map(|h| h.masters.clone()).unwrap_or_default();
                if masters.iter().any(|m| base.contains(&m.to_ascii_lowercase())) {
                    t.add(0, v);
                }
            }
            t
        } else {
            g.clone_graph()
        };
        if std::env::var_os("HEARTH_LOOT_DEBUG").is_some() || std::env::var_os("HEARTH_LOOT_LL").is_some() {
            tg.names = if lead { std::iter::once("Skyrim.esm".to_owned()).chain(part.iter().map(|&gi| order[gi].clone())).collect() } else { part.iter().map(|&gi| order[gi].clone()).collect() };
        }
        let tb_result = tg.loot_tiebreak();
        if std::env::var_os("HEARTH_LOOT_DEBUG").is_some() {
            let name = |v: usize| if lead { if v == 0 { "Skyrim.esm".to_owned() } else { order[part[v - 1]].clone() } } else { order[part[v]].clone() };
            for (a, outs) in tg.adj.iter().enumerate() {
                for &b in outs {
                    let (ga, gb) = if lead { (a.wrapping_sub(1), b.wrapping_sub(1)) } else { (a, b) };
                    if !(lead && a == 0) && !g.adj.get(ga).is_some_and(|o| o.contains(&gb)) {
                        eprintln!("tie {} -> {}", name(a), name(b));
                    }
                }
            }
        }
        let sorted = match tb_result {
            Some(lo) if lead => lo.into_iter().filter(|&v| v != 0).map(|v| v - 1).collect(),
            Some(lo) => lo,
            None => g.insertion_order(),
        };
        out.extend(sorted.into_iter().map(|li| order[part[li]].clone()));
    }
    let moved = out.iter().zip(order).filter(|(a, b)| a != b).count();
    notes.sort_by_key(|n| std::cmp::Reverse(n.level));
    Report { order: out, moved, cycle: None, notes, groups: group_of, group_names, group_info, tags, off, urls, info, masterlist: None, overlaps, metadata }
}

fn is_plugin_name(n: &str) -> bool {
    let l = n.to_ascii_lowercase();
    l.ends_with(".esp") || l.ends_with(".esm") || l.ends_with(".esl")
}

/// The user's own rules (a LOOT userlist): per plugin its group, what it
/// loads after, what it requires or is incompatible with, the user's own
/// messages and Bash Tag changes; and the user's own groups. Saved as
/// `hearth-rules.yaml` in LOOT's userlist format (written by Hearth, only
/// these keys), the same keys LOOT's metadata editor offers apart from
/// cleaning data and locations.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserRules {
    pub plugins: BTreeMap<String, UserRule>,
    pub groups: Vec<masterlist::GroupDef>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserRule {
    pub group: Option<String>,
    pub after: Vec<String>,
    pub req: Vec<String>,
    pub inc: Vec<String>,
    /// (level, text)
    pub msgs: Vec<(Level, String)>,
    /// Bash Tags: `Name` to add, `-Name` to remove.
    pub tags: Vec<String>,
    /// Versions the user found dirty / verified clean (LOOT `dirty` /
    /// `clean`, matched by CRC).
    pub dirty: Vec<masterlist::Cleaning>,
    pub clean: Vec<masterlist::Cleaning>,
    /// Where to get it (LOOT `url`): (link, name).
    pub urls: Vec<(String, String)>,
}

impl UserRule {
    pub fn is_empty(&self) -> bool {
        self.group.is_none()
            && self.after.is_empty()
            && self.req.is_empty()
            && self.inc.is_empty()
            && self.msgs.is_empty()
            && self.tags.is_empty()
            && self.dirty.is_empty()
            && self.clean.is_empty()
            && self.urls.is_empty()
    }
}

/// Reads "SSEEdit 4.1.5 itm 3 udr 2 nav 0" (the cleaning tool, then
/// optional counts) into cleaning data for `crc`.
pub fn parse_cleaning(crc: u32, text: &str) -> masterlist::Cleaning {
    let mut util = Vec::new();
    let (mut itm, mut udr, mut nav) = (0, 0, 0);
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut i = 0;
    while i < words.len() {
        let w = words[i].trim_end_matches([',', ':']).to_ascii_lowercase();
        let n = words.get(i + 1).and_then(|x| x.trim_end_matches(',').parse::<u64>().ok());
        match (w.as_str(), n) {
            ("itm", Some(n)) => itm = n,
            ("udr", Some(n)) => udr = n,
            ("nav", Some(n)) => nav = n,
            _ => {
                util.push(words[i]);
                i += 1;
                continue;
            }
        }
        i += 2;
    }
    masterlist::Cleaning { crc, util: util.join(" "), detail: String::new(), itm, udr, nav, condition: None, md: None }
}

/// Reads "https://... Optional name" into a location.
pub fn parse_location(text: &str) -> Option<(String, String)> {
    let mut it = text.trim().splitn(2, char::is_whitespace);
    let link = it.next().filter(|l| l.starts_with("http://") || l.starts_with("https://"))?.to_owned();
    Some((link, it.next().unwrap_or("").trim().to_owned()))
}

/// One change to a plugin's rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleEdit {
    SetGroup(Option<String>),
    AddAfter(String),
    RemoveAfter(String),
    AddReq(String),
    RemoveReq(String),
    AddInc(String),
    RemoveInc(String),
    AddMessage(Level, String),
    RemoveMessage(usize),
    /// `Name` or `-Name`.
    AddTag(String),
    RemoveTag(String),
    AddDirty(masterlist::Cleaning),
    RemoveDirty(usize),
    AddClean(masterlist::Cleaning),
    RemoveClean(usize),
    /// (link, name)
    AddUrl(String, String),
    RemoveUrl(String),
    Clear,
}

fn q(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn push_unique(v: &mut Vec<String>, x: String) {
    if !x.trim().is_empty() && !v.iter().any(|y| y.eq_ignore_ascii_case(&x)) {
        v.push(x);
    }
}

impl UserRules {
    pub fn from_metadata(m: &Metadata) -> UserRules {
        let mut r = UserRules { groups: m.groups.clone(), ..UserRules::default() };
        for p in &m.plugins {
            let e = r.plugins.entry(p.name.clone()).or_default();
            if p.group.is_some() {
                e.group = p.group.clone();
            }
            e.after.extend(p.after.iter().map(|f| f.name.clone()));
            e.req.extend(p.req.iter().map(|f| f.name.clone()));
            e.inc.extend(p.inc.iter().map(|f| f.name.clone()));
            e.msgs.extend(p.msg.iter().map(|x| (x.level, x.text.clone())));
            e.tags.extend(p.tags.iter().map(|t| if t.remove { format!("-{}", t.name) } else { t.name.clone() }));
            e.dirty.extend(p.dirty.iter().cloned());
            e.clean.extend(p.clean.iter().cloned());
            e.urls.extend(p.urls.iter().cloned());
        }
        r
    }

    pub fn edit(&mut self, plugin: &str, e: RuleEdit) {
        let r = self.plugins.entry(plugin.to_owned()).or_default();
        let remove = |v: &mut Vec<String>, x: &str| v.retain(|y| !y.eq_ignore_ascii_case(x));
        match e {
            RuleEdit::SetGroup(g) => r.group = g,
            RuleEdit::AddAfter(x) => push_unique(&mut r.after, x),
            RuleEdit::RemoveAfter(x) => remove(&mut r.after, &x),
            RuleEdit::AddReq(x) => push_unique(&mut r.req, x),
            RuleEdit::RemoveReq(x) => remove(&mut r.req, &x),
            RuleEdit::AddInc(x) => push_unique(&mut r.inc, x),
            RuleEdit::RemoveInc(x) => remove(&mut r.inc, &x),
            RuleEdit::AddMessage(l, t) => {
                if !t.trim().is_empty() {
                    r.msgs.push((l, t.trim().to_owned()));
                }
            }
            RuleEdit::RemoveMessage(i) => {
                if i < r.msgs.len() {
                    r.msgs.remove(i);
                }
            }
            RuleEdit::AddTag(t) => {
                // Adding "X" drops "-X" and the other way round.
                let base = t.trim_start_matches('-').to_owned();
                r.tags.retain(|y| y.trim_start_matches('-') != base);
                push_unique(&mut r.tags, t);
            }
            RuleEdit::RemoveTag(t) => r.tags.retain(|y| *y != t),
            // One record per CRC: a newer entry for the same version wins.
            RuleEdit::AddDirty(c) => {
                r.dirty.retain(|d| d.crc != c.crc);
                r.clean.retain(|d| d.crc != c.crc);
                r.dirty.push(c);
            }
            RuleEdit::RemoveDirty(i) => {
                if i < r.dirty.len() {
                    r.dirty.remove(i);
                }
            }
            RuleEdit::AddClean(c) => {
                r.clean.retain(|d| d.crc != c.crc);
                r.dirty.retain(|d| d.crc != c.crc);
                r.clean.push(c);
            }
            RuleEdit::RemoveClean(i) => {
                if i < r.clean.len() {
                    r.clean.remove(i);
                }
            }
            RuleEdit::AddUrl(link, name) => {
                if !r.urls.iter().any(|u| u.0 == link) {
                    r.urls.push((link, name));
                }
            }
            RuleEdit::RemoveUrl(link) => r.urls.retain(|u| u.0 != link),
            RuleEdit::Clear => *r = UserRule::default(),
        }
        if r.is_empty() {
            self.plugins.remove(plugin);
        }
    }

    /// Adds (or changes) one of the user's groups and what it loads after.
    pub fn set_group(&mut self, name: &str, after: Vec<String>) {
        match self.groups.iter_mut().find(|g| g.name == name) {
            Some(g) => g.after = after,
            None => self.groups.push(masterlist::GroupDef { name: name.to_owned(), description: String::new(), after }),
        }
    }

    /// Sets a group's description (the user's own groups; for a
    /// masterlist group the user's entry adds to it, as LOOT merges groups).
    pub fn describe_group(&mut self, name: &str, description: &str) {
        match self.groups.iter_mut().find(|g| g.name == name) {
            Some(g) => g.description = description.trim().to_owned(),
            None => self.groups.push(masterlist::GroupDef { name: name.to_owned(), description: description.trim().to_owned(), after: Vec::new() }),
        }
    }

    /// Removes a group the user made (plugins in it fall back to the
    /// masterlist's group or `default`).
    pub fn remove_group(&mut self, name: &str) {
        self.groups.retain(|g| g.name != name);
        for r in self.plugins.values_mut() {
            if r.group.as_deref() == Some(name) {
                r.group = None;
            }
        }
        self.plugins.retain(|_, r| !r.is_empty());
    }

    pub fn to_yaml(&self) -> String {
        let mut s = String::from("# Hearth: your own load order rules (LOOT userlist format)\n");
        let list = |s: &mut String, key: &str, v: &[String]| {
            if !v.is_empty() {
                s.push_str(&format!("    {key}:\n"));
                for a in v {
                    s.push_str(&format!("      - {}\n", q(a)));
                }
            }
        };
        if !self.groups.is_empty() {
            s.push_str("groups:\n");
            for g in &self.groups {
                s.push_str(&format!("  - name: {}\n", q(&g.name)));
                if !g.description.is_empty() {
                    s.push_str(&format!("    description: {}\n", q(&g.description)));
                }
                list(&mut s, "after", &g.after);
            }
        }
        s.push_str("plugins:\n");
        for (name, r) in self.plugins.iter().filter(|(_, r)| !r.is_empty()) {
            s.push_str(&format!("  - name: {}\n", q(name)));
            if let Some(g) = &r.group {
                s.push_str(&format!("    group: {}\n", q(g)));
            }
            list(&mut s, "after", &r.after);
            list(&mut s, "req", &r.req);
            list(&mut s, "inc", &r.inc);
            if !r.msgs.is_empty() {
                s.push_str("    msg:\n");
                for (l, t) in &r.msgs {
                    let kind = match l {
                        Level::Say => "say",
                        Level::Warn => "warn",
                        Level::Error => "error",
                    };
                    s.push_str(&format!("      - type: {kind}\n        content: {}\n", q(t)));
                }
            }
            list(&mut s, "tag", &r.tags);
            let cleaning = |s: &mut String, key: &str, v: &[masterlist::Cleaning], counts: bool| {
                if v.is_empty() {
                    return;
                }
                s.push_str(&format!("    {key}:\n"));
                for c in v {
                    s.push_str(&format!("      - crc: 0x{:08X}\n        util: {}\n", c.crc, q(&c.util)));
                    if counts {
                        for (k, n) in [("itm", c.itm), ("udr", c.udr), ("nav", c.nav)] {
                            if n > 0 {
                                s.push_str(&format!("        {k}: {n}\n"));
                            }
                        }
                    }
                    if !c.detail.is_empty() {
                        s.push_str(&format!("        detail: {}\n", q(&c.detail)));
                    }
                }
            };
            cleaning(&mut s, "dirty", &r.dirty, true);
            cleaning(&mut s, "clean", &r.clean, false);
            if !r.urls.is_empty() {
                s.push_str("    url:\n");
                for (link, name) in &r.urls {
                    s.push_str(&format!("      - link: {}\n", q(link)));
                    if !name.is_empty() {
                        s.push_str(&format!("        name: {}\n", q(name)));
                    }
                }
            }
        }
        s
    }
}

#[cfg(test)]
mod tests;
