//! LOOT metadata files (masterlist, prelude, and the same structure for
//! Hearth's own rules).
//!
//! Written from LOOT's documentation (libloot `docs/metadata/`:
//! `file_structure.rst`, `data_structures/{plugin,file,group,message,
//! cleaning}.rst`, read 2026-12-10). Masterlists are CC0-1.0
//! (github.com/loot/<game>). The `prelude:` block of a masterlist is
//! replaced by the prelude file before parsing, as the docs describe
//! (block style, unquoted `prelude:` key at the start of a line). YAML
//! merge keys (`<<: *anchor`) are applied after parsing.

use regex::Regex;
use std::collections::HashMap;
use yaml_rust2::{Yaml, YamlLoader};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Say,
    Warn,
    Error,
}

impl std::fmt::Display for Level {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Level::Say => "note",
            Level::Warn => "warning",
            Level::Error => "error",
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub level: Level,
    /// For showing: markdown links as "text (link)".
    pub text: String,
    pub condition: Option<String>,
    /// The masterlist's own text (markdown), when it differs from `text`.
    pub md: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileRef {
    pub name: String,
    pub display: Option<String>,
    pub detail: Option<String>,
    pub condition: Option<String>,
}

impl FileRef {
    pub fn shown(&self) -> String {
        self.display.clone().map(|d| plain(&d)).unwrap_or_else(|| self.name.clone())
    }
}

/// A Bash Tag suggestion (`-Name` = remove it), LOOT docs `tag.rst`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    pub name: String,
    pub remove: bool,
    pub condition: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cleaning {
    pub crc: u32,
    pub util: String,
    pub detail: String,
    pub itm: u64,
    pub udr: u64,
    pub nav: u64,
    pub condition: Option<String>,
    /// The masterlist's own `util` and `detail` (markdown), when they
    /// differ from the shown ones.
    pub md: Option<(String, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct PluginMeta {
    pub name: String,
    regex: Option<Regex>,
    pub group: Option<String>,
    pub after: Vec<FileRef>,
    pub req: Vec<FileRef>,
    pub inc: Vec<FileRef>,
    pub msg: Vec<Message>,
    pub dirty: Vec<Cleaning>,
    /// Versions verified clean (LOOT docs `clean`: crc + util).
    pub clean: Vec<Cleaning>,
    pub tags: Vec<Tag>,
    /// Where to get the plugin (`url`: link, name).
    pub urls: Vec<(String, String)>,
}

impl PluginMeta {
    pub fn new(name: &str) -> PluginMeta {
        PluginMeta { name: name.to_owned(), ..PluginMeta::default() }
    }

    fn matches(&self, plugin: &str) -> bool {
        match &self.regex {
            Some(r) => r.is_match(plugin),
            None => self.name.eq_ignore_ascii_case(plugin),
        }
    }

    /// Merges `b` into `self` (docs: "Merging Behaviour"); `replace_group`
    /// lets a later file (the user's rules) override the group.
    fn merge(&mut self, b: &PluginMeta, replace_group: bool) {
        if self.group.is_none() || (replace_group && b.group.is_some()) {
            self.group = b.group.clone().or(self.group.take());
        }
        let add = |a: &mut Vec<FileRef>, b: &[FileRef]| {
            for f in b {
                if !a.iter().any(|x| x.name.eq_ignore_ascii_case(&f.name) && x.condition == f.condition) {
                    a.push(f.clone());
                }
            }
        };
        add(&mut self.after, &b.after);
        add(&mut self.req, &b.req);
        add(&mut self.inc, &b.inc);
        self.msg.extend(b.msg.iter().cloned());
        self.dirty.extend(b.dirty.iter().cloned());
        self.clean.extend(b.clean.iter().cloned());
        for u in &b.urls {
            if !self.urls.contains(u) {
                self.urls.push(u.clone());
            }
        }
        for t in &b.tags {
            if !self.tags.contains(t) {
                self.tags.push(t.clone());
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupDef {
    pub name: String,
    pub description: String,
    pub after: Vec<String>,
}

/// Everything from one or more metadata files.
#[derive(Debug, Clone, Default)]
pub struct Metadata {
    pub groups: Vec<GroupDef>,
    pub globals: Vec<Message>,
    exact: HashMap<String, usize>,
    pub plugins: Vec<PluginMeta>,
    /// Index of the first entry from the user's rules (merge order).
    user_from: Option<usize>,
}

/// CommonMark to plain text: `[text](url)` → `text (url)`, no `**`.
pub fn plain(s: &str) -> String {
    static LINK: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r"\[([^\]]*)\]\(([^)]*)\)").expect("static regex"));
    if !s.contains('[') && !s.contains('*') && !s.contains('`') {
        return s.to_owned();
    }
    LINK.replace_all(s, "$1 ($2)").replace("**", "").replace('`', "")
}

fn s(y: &Yaml) -> Option<String> {
    match y {
        Yaml::String(x) => Some(x.clone()),
        Yaml::Integer(i) => Some(i.to_string()),
        Yaml::Real(r) => Some(r.clone()),
        Yaml::Boolean(b) => Some(b.to_string()),
        _ => None,
    }
}

/// The user's language as a LOOT language or locale code (`de`,
/// `pt_BR`), from `LC_ALL`, `LC_MESSAGES` or `LANG`.
pub fn user_language() -> String {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|v| !v.is_empty() && v != "C" && v != "POSIX")
        .map(|v| v.split(['.', '@']).next().unwrap_or("en").to_owned())
        .unwrap_or_else(|| "en".into())
}

thread_local! {
    static LANGUAGE: std::cell::RefCell<String> = std::cell::RefCell::new(user_language());
}

/// Picks message text in this language while parsing (tests, settings).
pub fn set_language(code: &str) {
    LANGUAGE.with(|l| *l.borrow_mut() = code.to_owned());
}

/// A string, or a localised content list: the user's locale, else the same
/// language (a language code matches any of its locales; a locale code
/// matches its bare language), else English (LOOT docs, "Language
/// Support").
fn content(y: &Yaml) -> Option<String> {
    if let Some(x) = s(y) {
        return Some(x);
    }
    let list = y.as_vec()?;
    let lang_of = |c: &Yaml| c["lang"].as_str().unwrap_or("").to_owned();
    let want = LANGUAGE.with(|l| l.borrow().clone());
    let base = want.split('_').next().unwrap_or("").to_owned();
    let pick = list
        .iter()
        .find(|c| lang_of(c) == want)
        .or_else(|| if want.contains('_') { list.iter().find(|c| lang_of(c) == base) } else { list.iter().find(|c| lang_of(c).split('_').next() == Some(&base)) })
        // Fallback: the entry in English, "en" exactly (as libloot).
        .or_else(|| list.iter().find(|c| lang_of(c) == "en"))
        .or(list.first())?;
    s(&pick["text"])
}

/// Applies `<<` merge keys everywhere (YAML 1.1 merge, used by the
/// masterlists to reuse message and cleaning anchors).
fn resolve_merges(y: &mut Yaml) {
    match y {
        Yaml::Hash(h) => {
            for (_, v) in h.iter_mut() {
                resolve_merges(v);
            }
            let key = Yaml::String("<<".into());
            if let Some(m) = h.remove(&key) {
                let sources: Vec<Yaml> = match m {
                    Yaml::Array(a) => a,
                    other => vec![other],
                };
                for src in sources {
                    if let Yaml::Hash(sh) = src {
                        for (k, v) in sh {
                            h.entry(k).or_insert(v);
                        }
                    }
                }
            }
        }
        Yaml::Array(a) => a.iter_mut().for_each(resolve_merges),
        _ => {}
    }
}

/// Puts the prelude file in place of the masterlist's `prelude:` block.
pub fn substitute_prelude(masterlist: &str, prelude: &str) -> String {
    let lines: Vec<&str> = masterlist.lines().collect();
    let Some(start) = lines.iter().position(|l| l.trim_end() == "prelude:") else { return masterlist.to_owned() };
    let end = (start + 1..lines.len()).find(|&i| {
        let l = lines[i];
        !l.is_empty() && !l.starts_with([' ', '\t', '#'])
    });
    let mut out = lines[..=start].join("\n");
    out.push('\n');
    for l in prelude.lines() {
        out.push_str("  ");
        out.push_str(l);
        out.push('\n');
    }
    if let Some(e) = end {
        out.push_str(&lines[e..].join("\n"));
        out.push('\n');
    }
    out
}

fn file_ref(y: &Yaml) -> Option<FileRef> {
    if let Some(n) = s(y) {
        return Some(FileRef { name: n, display: None, detail: None, condition: None });
    }
    Some(FileRef { name: s(&y["name"])?, display: s(&y["display"]), detail: content(&y["detail"]), condition: s(&y["condition"]) })
}

fn files(y: &Yaml) -> Vec<FileRef> {
    y.as_vec().map(|v| v.iter().filter_map(file_ref).collect()).unwrap_or_default()
}

fn message(y: &Yaml) -> Option<Message> {
    let level = match y["type"].as_str()? {
        "warn" => Level::Warn,
        "error" => Level::Error,
        _ => Level::Say,
    };
    let mut text = content(&y["content"])?;
    if let Some(subs) = y["subs"].as_vec() {
        for (i, sub) in subs.iter().enumerate() {
            text = text.replace(&format!("{{{i}}}"), &s(sub).unwrap_or_default());
        }
    }
    let shown = plain(&text);
    let md = (shown != text).then_some(text);
    Some(Message { level, text: shown, condition: s(&y["condition"]), md })
}

fn messages(y: &Yaml) -> Vec<Message> {
    y.as_vec().map(|v| v.iter().filter_map(message).collect()).unwrap_or_default()
}

fn tag(y: &Yaml) -> Option<Tag> {
    let (raw, condition) = match s(y) {
        Some(n) => (n, None),
        None => (s(&y["name"])?, s(&y["condition"])),
    };
    let (name, remove) = match raw.strip_prefix('-') {
        Some(n) => (n.to_owned(), true),
        None => (raw, false),
    };
    Some(Tag { name, remove, condition })
}

fn cleaning(y: &Yaml) -> Option<Cleaning> {
    let crc = match &y["crc"] {
        Yaml::Integer(i) => *i as u32,
        Yaml::String(x) => u32::from_str_radix(x.trim_start_matches("0x").trim_start_matches("0X"), 16).ok()?,
        _ => return None,
    };
    let n = |k: &str| y[k].as_i64().unwrap_or(0).max(0) as u64;
    let (util_md, detail_md) = (s(&y["util"]).unwrap_or_default(), content(&y["detail"]).unwrap_or_default());
    let (util, detail) = (plain(&util_md), plain(&detail_md));
    let md = (util != util_md || detail != detail_md).then_some((util_md, detail_md));
    Some(Cleaning {
        crc,
        util,
        detail,
        md,
        itm: n("itm"),
        udr: n("udr"),
        nav: n("nav"),
        condition: s(&y["condition"]),
    })
}

impl Metadata {
    /// Parses one metadata file; `prelude` replaces its `prelude:` block.
    pub fn parse(text: &str, prelude: Option<&str>) -> Result<Metadata, String> {
        let text = match prelude {
            Some(p) => substitute_prelude(text, p),
            None => text.to_owned(),
        };
        let mut docs = YamlLoader::load_from_str(&text).map_err(|e| format!("masterlist: {e}"))?;
        let mut root = docs.pop().unwrap_or(Yaml::Null);
        resolve_merges(&mut root);
        let mut m = Metadata::default();
        m.add_yaml(&root, false);
        Ok(m)
    }

    fn add_yaml(&mut self, root: &Yaml, user: bool) {
        if user && self.user_from.is_none() {
            self.user_from = Some(self.plugins.len());
        }
        for g in root["groups"].as_vec().into_iter().flatten() {
            let Some(name) = s(&g["name"]) else { continue };
            let after: Vec<String> = g["after"].as_vec().map(|v| v.iter().filter_map(s).collect()).unwrap_or_default();
            let description = s(&g["description"]).unwrap_or_default();
            self.add_group(GroupDef { name, description, after });
        }
        self.globals.extend(messages(&root["globals"]));
        for p in root["plugins"].as_vec().into_iter().flatten() {
            let Some(name) = s(&p["name"]) else { continue };
            let regex = if super::condition::is_regex(&name) {
                match regex::RegexBuilder::new(&format!("^(?:{name})$")).case_insensitive(true).build() {
                    Ok(r) => Some(r),
                    Err(_) => continue, // a regex Rust cannot read: skip it
                }
            } else {
                None
            };
            let pm = PluginMeta {
                name: name.clone(),
                regex,
                group: s(&p["group"]),
                after: files(&p["after"]),
                req: files(&p["req"]),
                inc: files(&p["inc"]),
                msg: messages(&p["msg"]),
                dirty: p["dirty"].as_vec().map(|v| v.iter().filter_map(cleaning).collect()).unwrap_or_default(),
                tags: p["tag"].as_vec().map(|v| v.iter().filter_map(tag).collect()).unwrap_or_default(),
                clean: p["clean"].as_vec().map(|v| v.iter().filter_map(cleaning).collect()).unwrap_or_default(),
                urls: p["url"]
                    .as_vec()
                    .map(|v| v.iter().filter_map(|u| s(u).map(|l| (l, String::new())).or_else(|| Some((s(&u["link"])?, s(&u["name"]).unwrap_or_default())))).collect())
                    .unwrap_or_default(),
            };
            self.add_plugin(pm);
        }
    }

    fn add_group(&mut self, g: GroupDef) {
        match self.groups.iter_mut().find(|x| x.name == g.name) {
            Some(x) => {
                if !g.description.is_empty() {
                    x.description = g.description;
                }
                for a in g.after {
                    if !x.after.contains(&a) {
                        x.after.push(a);
                    }
                }
            }
            None => self.groups.push(g),
        }
    }

    fn add_plugin(&mut self, p: PluginMeta) {
        if p.regex.is_none()
            && let Some(&i) = self.exact.get(&p.name.to_lowercase())
        {
            let user = self.user_from.is_some_and(|u| self.plugins.len() >= u);
            self.plugins[i].merge(&p, user);
            return;
        }
        if p.regex.is_none() {
            self.exact.insert(p.name.to_lowercase(), self.plugins.len());
        }
        self.plugins.push(p);
    }

    /// Adds another file's metadata on top (the user's rules: their group
    /// choice wins).
    pub fn add_user(&mut self, other: &Metadata) {
        if self.user_from.is_none() {
            self.user_from = Some(self.plugins.len());
        }
        for g in &other.groups {
            self.add_group(g.clone());
        }
        self.globals.extend(other.globals.iter().cloned());
        for p in &other.plugins {
            match (p.regex.is_none()).then(|| self.exact.get(&p.name.to_lowercase()).copied()).flatten() {
                Some(i) => self.plugins[i].merge(p, true),
                None => {
                    if p.regex.is_none() {
                        self.exact.insert(p.name.to_lowercase(), self.plugins.len());
                    }
                    self.plugins.push(p.clone());
                }
            }
        }
    }

    /// All metadata that applies to `plugin`, merged in file order.
    pub fn for_plugin(&self, plugin: &str) -> PluginMeta {
        let mut out = PluginMeta::new(plugin);
        for (i, p) in self.plugins.iter().enumerate() {
            if p.matches(plugin) {
                let user = self.user_from.is_some_and(|u| i >= u);
                out.merge(p, user);
            }
        }
        out
    }

    /// Group names and what each loads after, with `default` always there.
    pub fn group_graph(&self) -> HashMap<String, Vec<String>> {
        let mut g: HashMap<String, Vec<String>> = self.groups.iter().map(|x| (x.name.clone(), x.after.clone())).collect();
        g.entry("default".into()).or_default();
        g
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRELUDE: &str = "common:\n  - &dirtyMsg\n    type: warn\n    content: 'Clean with {0}.'\n  - &quickClean\n    util: '[SSEEdit](https://example.org/sseedit)'\n    detail: 'See **the guide**.'\n";
    const ML: &str = r#"prelude:
  common: []

groups:
  - name: 'Early'
  - name: 'default'
    after: [ 'Early' ]
  - name: 'Late'
    after: [ 'default' ]

globals:
  - type: say
    content:
      - lang: de
        text: 'Hallo'
      - lang: en
        text: 'Hello'

plugins:
  - name: 'Alpha.esp'
    group: 'Late'
    after: [ 'Beta.esp' ]
    req:
      - name: 'SkyUI_SE.esp'
        display: '[SkyUI](https://example.org/skyui)'
    msg:
      - <<: *dirtyMsg
        subs: [ 'SSEEdit' ]
    dirty:
      - <<: *quickClean
        crc: 0x17AB5E20
        itm: 3
    clean:
      - crc: 0x01020304
        util: 'SSEEdit'
    url:
      - 'https://www.nexusmods.com/skyrimspecialedition/mods/1'
      - link: 'https://example.org/alpha'
        name: 'Alpha home' 
  - name: 'Alpha\.esp'
    inc: [ 'Gamma.esp' ]
  - name: 'alpha.esp'
    after: [ 'Delta.esp' ]
"#;

    #[test]
    fn messages_in_the_users_language() {
        let ml = "globals:\n  - type: say\n    content:\n      - lang: en\n        text: 'Hello'\n      - lang: de\n        text: 'Hallo'\n      - lang: pt_BR\n        text: 'Olá'\n";
        for (lang, want) in [("de_DE", "Hallo"), ("pt", "Olá"), ("pt_PT", "Hello"), ("fr", "Hello"), ("de", "Hallo")] {
            set_language(lang);
            assert_eq!(Metadata::parse(ml, None).unwrap().globals[0].text, want, "{lang}");
        }
        set_language("en");
    }

    #[test]
    fn reads_masterlist_with_prelude_anchors_and_merging() {
        set_language("en");
        let m = Metadata::parse(ML, Some(PRELUDE)).unwrap();
        assert_eq!(m.globals[0].text, "Hello");
        let g = m.group_graph();
        assert_eq!(g["default"], vec!["Early"]);
        let a = m.for_plugin("ALPHA.ESP");
        assert_eq!(a.group.as_deref(), Some("Late"));
        assert_eq!(a.after.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Beta.esp", "Delta.esp"]);
        assert_eq!(a.inc[0].name, "Gamma.esp");
        assert_eq!(a.req[0].shown(), "SkyUI (https://example.org/skyui)");
        assert_eq!(a.msg[0].text, "Clean with SSEEdit.");
        assert_eq!(a.msg[0].level, Level::Warn);
        assert_eq!(a.dirty[0].crc, 0x17AB5E20);
        assert_eq!(a.dirty[0].util, "SSEEdit (https://example.org/sseedit)");
        assert_eq!(a.dirty[0].detail, "See the guide.");
        assert_eq!(a.clean[0].crc, 0x01020304);
        assert_eq!(a.urls, vec![("https://www.nexusmods.com/skyrimspecialedition/mods/1".to_string(), String::new()), ("https://example.org/alpha".to_string(), "Alpha home".to_string())]);
        // The user's rules override the group and add rules.
        let user = Metadata::parse("plugins:\n  - name: 'Alpha.esp'\n    group: 'Early'\n    after: [ 'Zeta.esp' ]\n", None).unwrap();
        let mut both = m.clone();
        both.add_user(&user);
        let a = both.for_plugin("Alpha.esp");
        assert_eq!(a.group.as_deref(), Some("Early"));
        assert_eq!(a.after.len(), 3);
    }
}
