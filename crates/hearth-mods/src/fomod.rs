//! FOMOD installers: `fomod/ModuleConfig.xml` inside a mod archive asks
//! the player to choose options (steps → groups → options), and the
//! choices decide which files are installed where.
//!
//! Sources (read 2026-12-10):
//! - Schema: `ModuleConfig.xsd` v5.0, github.com/GandaG/fomod-schema
//!   (elements, attributes, group types, `order` = Ascending by default,
//!   `destination` defaults to `source`, higher `priority` installs later).
//! - Saved choices, as Vortex stores them (`installerChoices`) and
//!   collections carry them: `{type:"fomod", options:[{name, groups:[{name,
//!   choices:[{name, idx}]}]}]}`, Vortex
//!   `src/renderer/src/extensions/installer_fomod_shared/types/interface.ts`
//!   (`IChoices`) and `.../utils/helpers.ts` (`getChoicesFromState`).
//!
//! Not supported: C# script installers (`script.cs`, rare); game/FOMM
//! version dependencies count as met (Hearth cannot read the game's
//! version), which matches how most mods use them.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GroupKind {
    AtLeastOne,
    AtMostOne,
    ExactlyOne,
    All,
    Any,
}

impl GroupKind {
    /// Short hint for the UI.
    pub fn hint(&self) -> &'static str {
        match self {
            GroupKind::AtLeastOne => "choose at least one",
            GroupKind::AtMostOne => "choose one or none",
            GroupKind::ExactlyOne => "choose one",
            GroupKind::All => "all are installed",
            GroupKind::Any => "choose any",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OptType {
    Required,
    Optional,
    Recommended,
    NotUsable,
    CouldBeUsable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileState {
    Missing,
    Inactive,
    Active,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Cond {
    All(Vec<Cond>),
    Any(Vec<Cond>),
    Flag(String, String),
    File(String, FileState),
    /// gameDependency / fommDependency: counted as met.
    Version,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Item {
    source: String,
    destination: Option<String>,
    folder: bool,
    always: bool,
    if_usable: bool,
    priority: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TypeDesc {
    Fixed(OptType),
    Depends { default: OptType, patterns: Vec<(Cond, OptType)> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opt {
    pub name: String,
    pub description: String,
    /// Image path inside the archive (relative to the FOMOD root).
    pub image: Option<String>,
    files: Vec<Item>,
    flags: Vec<(String, String)>,
    kind: TypeDesc,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    pub kind: GroupKind,
    pub options: Vec<Opt>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub name: String,
    visible: Option<Cond>,
    pub groups: Vec<Group>,
}

/// A parsed `ModuleConfig.xml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installer {
    pub name: String,
    pub image: Option<String>,
    module_deps: Option<Cond>,
    required: Vec<Item>,
    pub steps: Vec<Step>,
    conditional: Vec<(Cond, Vec<Item>)>,
}

/// What the installer may ask about the game: which plugins exist and
/// which are active.
#[derive(Debug, Clone, Default)]
pub struct Context {
    /// Lower-case plugin names (and other files) in the game's target folder.
    pub present: std::collections::HashSet<String>,
    /// Lower-case names of active plugins.
    pub active: std::collections::HashSet<String>,
}

impl Context {
    fn state(&self, file: &str) -> FileState {
        let f = file.replace('\\', "/").to_ascii_lowercase();
        if self.active.contains(&f) {
            FileState::Active
        } else if self.present.contains(&f) {
            FileState::Inactive
        } else {
            FileState::Missing
        }
    }
}

/// The player's choice: `[step][group][option]` selected.
pub type Selection = Vec<Vec<Vec<bool>>>;

#[derive(Debug, thiserror::Error)]
pub enum FomodError {
    #[error("ModuleConfig.xml: {0}")]
    Xml(String),
    #[error("ModuleConfig.xml: {0}")]
    Invalid(String),
}

/// Text of an XML file that may be UTF-8 (with or without BOM) or UTF-16
/// with a BOM (many FOMODs are saved as UTF-16 by Windows tools).
pub fn decode(bytes: &[u8]) -> String {
    let utf16 = |le: bool, b: &[u8]| {
        let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| if le { u16::from_le_bytes(*c) } else { u16::from_be_bytes(*c) }).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(true, rest),
        [0xFE, 0xFF, rest @ ..] => utf16(false, rest),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        // UTF-16 LE without BOM: "<\0?\0"
        [b'<', 0, ..] => utf16(true, bytes),
        [0, b'<', ..] => utf16(false, bytes),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn kids<'a, 'i>(n: roxmltree::Node<'a, 'i>, name: &'a str) -> impl Iterator<Item = roxmltree::Node<'a, 'i>> + 'a {
    n.children().filter(move |c| c.is_element() && c.tag_name().name() == name)
}

fn kid<'a, 'i>(n: roxmltree::Node<'a, 'i>, name: &'a str) -> Option<roxmltree::Node<'a, 'i>> {
    kids(n, name).next()
}

fn text(n: Option<roxmltree::Node>) -> String {
    n.map(|n| n.descendants().filter(|d| d.is_text()).map(|d| d.text().unwrap_or("")).collect::<String>()).unwrap_or_default().trim().to_owned()
}

fn bool_attr(n: roxmltree::Node, name: &str) -> bool {
    matches!(n.attribute(name), Some("true") | Some("1"))
}

/// Sorts by `order` (Ascending is the schema default).
fn ordered<T>(mut v: Vec<T>, order: Option<&str>, name: impl Fn(&T) -> &str) -> Vec<T> {
    match order.unwrap_or("Ascending") {
        "Explicit" => v,
        "Descending" => {
            v.sort_by_key(|x| std::cmp::Reverse(name(x).to_lowercase()));
            v
        }
        _ => {
            v.sort_by_key(|x| name(x).to_lowercase());
            v
        }
    }
}

fn parse_cond(n: roxmltree::Node) -> Result<Cond, FomodError> {
    let mut parts = Vec::new();
    for c in n.children().filter(|c| c.is_element()) {
        parts.push(match c.tag_name().name() {
            "flagDependency" => Cond::Flag(c.attribute("flag").unwrap_or("").to_owned(), c.attribute("value").unwrap_or("").to_owned()),
            "fileDependency" => Cond::File(
                c.attribute("file").unwrap_or("").to_owned(),
                match c.attribute("state") {
                    Some("Active") => FileState::Active,
                    Some("Inactive") => FileState::Inactive,
                    _ => FileState::Missing,
                },
            ),
            "gameDependency" | "fommDependency" | "foseDependency" | "fommDependancy" => Cond::Version,
            "dependencies" => parse_cond(c)?,
            other => return Err(FomodError::Invalid(format!("unknown condition <{other}>"))),
        });
    }
    Ok(if n.attribute("operator") == Some("Or") { Cond::Any(parts) } else { Cond::All(parts) })
}

fn parse_items(n: Option<roxmltree::Node>) -> Vec<Item> {
    let Some(n) = n else { return Vec::new() };
    n.children()
        .filter(|c| c.is_element() && matches!(c.tag_name().name(), "file" | "folder"))
        .map(|c| Item {
            source: c.attribute("source").unwrap_or("").to_owned(),
            destination: c.attribute("destination").map(str::to_owned),
            folder: c.tag_name().name() == "folder",
            always: bool_attr(c, "alwaysInstall"),
            if_usable: bool_attr(c, "installIfUsable"),
            priority: c.attribute("priority").and_then(|p| p.trim().parse().ok()).unwrap_or(0),
        })
        .collect()
}

fn opt_type(n: Option<roxmltree::Node>) -> OptType {
    match n.and_then(|n| n.attribute("name")) {
        Some("Required") => OptType::Required,
        Some("Recommended") => OptType::Recommended,
        Some("NotUsable") => OptType::NotUsable,
        Some("CouldBeUsable") => OptType::CouldBeUsable,
        _ => OptType::Optional,
    }
}

impl Installer {
    pub fn parse(bytes: &[u8]) -> Result<Installer, FomodError> {
        let src = decode(bytes);
        let opts = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
        let doc = roxmltree::Document::parse_with_options(&src, opts).map_err(|e| FomodError::Xml(e.to_string()))?;
        let root = doc.root_element();
        if root.tag_name().name() != "config" {
            return Err(FomodError::Invalid(format!("root element is <{}>, expected <config>", root.tag_name().name())));
        }
        let mut steps = Vec::new();
        let steps_node = kid(root, "installSteps");
        for s in steps_node.iter().flat_map(|n| kids(*n, "installStep")) {
            let mut groups = Vec::new();
            let ofg = kid(s, "optionalFileGroups");
            for g in ofg.iter().flat_map(|n| kids(*n, "group")) {
                let kind = match g.attribute("type") {
                    Some("SelectAtLeastOne") => GroupKind::AtLeastOne,
                    Some("SelectAtMostOne") => GroupKind::AtMostOne,
                    Some("SelectExactlyOne") => GroupKind::ExactlyOne,
                    Some("SelectAll") => GroupKind::All,
                    _ => GroupKind::Any,
                };
                let plugins = kid(g, "plugins");
                let mut options = Vec::new();
                for p in plugins.iter().flat_map(|n| kids(*n, "plugin")) {
                    let td = kid(p, "typeDescriptor");
                    let kind = match td.and_then(|t| kid(t, "dependencyType")) {
                        Some(dt) => {
                            let mut patterns = Vec::new();
                            for pat in kid(dt, "patterns").iter().flat_map(|n| kids(*n, "pattern")) {
                                let cond = match kid(pat, "dependencies") {
                                    Some(d) => parse_cond(d)?,
                                    None => Cond::All(Vec::new()),
                                };
                                patterns.push((cond, opt_type(kid(pat, "type"))));
                            }
                            TypeDesc::Depends { default: opt_type(kid(dt, "defaultType")), patterns }
                        }
                        None => TypeDesc::Fixed(opt_type(td.and_then(|t| kid(t, "type")))),
                    };
                    options.push(Opt {
                        name: p.attribute("name").unwrap_or("").to_owned(),
                        description: text(kid(p, "description")),
                        image: kid(p, "image").and_then(|i| i.attribute("path")).filter(|s| !s.is_empty()).map(str::to_owned),
                        files: parse_items(kid(p, "files")),
                        flags: kid(p, "conditionFlags")
                            .iter()
                            .flat_map(|n| kids(*n, "flag"))
                            .map(|f| (f.attribute("name").unwrap_or("").to_owned(), text(Some(f))))
                            .collect(),
                        kind,
                    });
                }
                let options = ordered(options, plugins.and_then(|n| n.attribute("order")), |o| &o.name);
                groups.push(Group { name: g.attribute("name").unwrap_or("").to_owned(), kind, options });
            }
            let groups = ordered(groups, ofg.and_then(|n| n.attribute("order")), |g| &g.name);
            steps.push(Step {
                name: s.attribute("name").unwrap_or("").to_owned(),
                visible: kid(s, "visible").map(parse_cond).transpose()?,
                groups,
            });
        }
        let steps = ordered(steps, steps_node.and_then(|n| n.attribute("order")), |s| &s.name);
        let mut conditional = Vec::new();
        for pat in kid(root, "conditionalFileInstalls").and_then(|c| kid(c, "patterns")).iter().flat_map(|n| kids(*n, "pattern")) {
            let cond = match kid(pat, "dependencies") {
                Some(d) => parse_cond(d)?,
                None => Cond::All(Vec::new()),
            };
            conditional.push((cond, parse_items(kid(pat, "files"))));
        }
        Ok(Installer {
            name: text(kid(root, "moduleName")),
            image: kid(root, "moduleImage").and_then(|i| i.attribute("path")).filter(|s| !s.is_empty()).map(str::to_owned),
            module_deps: kid(root, "moduleDependencies").map(parse_cond).transpose()?,
            required: parse_items(kid(root, "requiredInstallFiles")),
            steps,
            conditional,
        })
    }

    /// The type an option has right now (it may depend on flags/files).
    pub fn opt_type(&self, o: &Opt, flags: &HashMap<String, String>, ctx: &Context) -> OptType {
        match &o.kind {
            TypeDesc::Fixed(t) => *t,
            TypeDesc::Depends { default, patterns } => patterns.iter().find(|(c, _)| eval(c, flags, ctx)).map_or(*default, |(_, t)| *t),
        }
    }

    /// The mod says it needs something the game lacks (moduleDependencies).
    pub fn unmet_dependencies(&self, ctx: &Context) -> bool {
        self.module_deps.as_ref().is_some_and(|c| !eval(c, &HashMap::new(), ctx))
    }

    /// Flags set by selected options of the visible steps before `upto`.
    pub fn flags(&self, sel: &Selection, ctx: &Context, upto: usize) -> HashMap<String, String> {
        let mut flags = HashMap::new();
        for (si, s) in self.steps.iter().enumerate().take(upto) {
            if !s.visible.as_ref().is_none_or(|c| eval(c, &flags, ctx)) {
                continue;
            }
            for (gi, g) in s.groups.iter().enumerate() {
                for (oi, o) in g.options.iter().enumerate() {
                    if picked(sel, si, gi, oi) {
                        for (k, v) in &o.flags {
                            flags.insert(k.clone(), v.clone());
                        }
                    }
                }
            }
        }
        flags
    }

    /// Is step `i` shown, given the choices on the steps before it?
    pub fn step_visible(&self, sel: &Selection, ctx: &Context, i: usize) -> bool {
        self.steps[i].visible.as_ref().is_none_or(|c| eval(c, &self.flags(sel, ctx, i), ctx))
    }

    /// Indices of the steps shown with this selection.
    pub fn visible_steps(&self, sel: &Selection, ctx: &Context) -> Vec<usize> {
        (0..self.steps.len()).filter(|&i| self.step_visible(sel, ctx, i)).collect()
    }

    /// Default selection: Required and Recommended options on; groups
    /// that need one get their first usable option.
    pub fn defaults(&self, ctx: &Context) -> Selection {
        let mut sel: Selection = self.steps.iter().map(|s| s.groups.iter().map(|g| vec![false; g.options.len()]).collect()).collect();
        for si in 0..self.steps.len() {
            self.default_step(&mut sel, ctx, si);
        }
        sel
    }

    /// (Re)sets the defaults of one step from the flags before it.
    pub fn default_step(&self, sel: &mut Selection, ctx: &Context, si: usize) {
        let flags = self.flags(sel, ctx, si);
        for (gi, g) in self.steps[si].groups.iter().enumerate() {
            let types: Vec<OptType> = g.options.iter().map(|o| self.opt_type(o, &flags, ctx)).collect();
            let row = &mut sel[si][gi];
            for (oi, t) in types.iter().enumerate() {
                row[oi] = match g.kind {
                    GroupKind::All => true,
                    _ => matches!(t, OptType::Required | OptType::Recommended),
                };
            }
            if matches!(g.kind, GroupKind::ExactlyOne | GroupKind::AtMostOne) {
                // Keep only the first chosen one.
                let first = row.iter().position(|b| *b);
                for (oi, b) in row.iter_mut().enumerate() {
                    *b = Some(oi) == first;
                }
            }
            if matches!(g.kind, GroupKind::ExactlyOne | GroupKind::AtLeastOne)
                && !row.iter().any(|b| *b)
                && let Some(oi) = types.iter().position(|t| *t != OptType::NotUsable)
            {
                row[oi] = true;
            }
        }
    }

    /// Toggles an option following the group's rules; returns false if
    /// the rules do not allow it (Required, NotUsable, last of a group
    /// that needs one, SelectAll).
    pub fn toggle(&self, sel: &mut Selection, ctx: &Context, si: usize, gi: usize, oi: usize) -> bool {
        let g = &self.steps[si].groups[gi];
        let flags = self.flags(sel, ctx, si);
        let t = self.opt_type(&g.options[oi], &flags, ctx);
        let row = &mut sel[si][gi];
        let on = row[oi];
        match (g.kind.clone(), on) {
            (GroupKind::All, _) => return false,
            (_, false) if t == OptType::NotUsable => return false,
            (_, true) if t == OptType::Required => return false,
            (GroupKind::ExactlyOne, true) => return false,
            (GroupKind::AtLeastOne, true) if row.iter().filter(|b| **b).count() == 1 => return false,
            (GroupKind::ExactlyOne | GroupKind::AtMostOne, false) => {
                row.iter_mut().for_each(|b| *b = false);
                row[oi] = true;
            }
            _ => row[oi] = !on,
        }
        // Later steps may depend on flags this changed: give groups that
        // need a choice and have none their defaults again.
        for sj in si + 1..self.steps.len() {
            let empty = self.steps[sj].groups.iter().enumerate().any(|(gj, g)| {
                matches!(g.kind, GroupKind::ExactlyOne | GroupKind::AtLeastOne | GroupKind::All) && !sel[sj][gj].iter().any(|b| *b)
            });
            if empty {
                self.default_step(sel, ctx, sj);
            }
        }
        true
    }

    /// Files to install: (source relative to the FOMOD root, destination
    /// relative to the mod root). Later entries win (priority order).
    pub fn files(&self, sel: &Selection, ctx: &Context) -> Vec<(String, String, bool)> {
        let mut chosen: Vec<&Item> = self.required.iter().collect();
        for (si, s) in self.steps.iter().enumerate() {
            let visible = self.step_visible(sel, ctx, si);
            let flags = self.flags(sel, ctx, si);
            for (gi, g) in s.groups.iter().enumerate() {
                for (oi, o) in g.options.iter().enumerate() {
                    let on = visible && picked(sel, si, gi, oi);
                    let usable = self.opt_type(o, &flags, ctx) != OptType::NotUsable;
                    chosen.extend(o.files.iter().filter(|it| on || it.always || (it.if_usable && usable)));
                }
            }
        }
        let all_flags = self.flags(sel, ctx, self.steps.len());
        for (cond, files) in &self.conditional {
            if eval(cond, &all_flags, ctx) {
                chosen.extend(files.iter());
            }
        }
        // Stable sort: equal priorities keep document order.
        chosen.sort_by_key(|it| it.priority);
        chosen
            .into_iter()
            .map(|it| (norm(&it.source), norm(it.destination.as_deref().unwrap_or(&it.source)), it.folder))
            .collect()
    }

    /// The selection as Vortex saves it (`installerChoices.options`).
    pub fn to_choices(&self, sel: &Selection, ctx: &Context) -> serde_json::Value {
        let steps: Vec<serde_json::Value> = self
            .visible_steps(sel, ctx)
            .into_iter()
            .map(|si| {
                let s = &self.steps[si];
                serde_json::json!({
                    "name": s.name,
                    "groups": s.groups.iter().enumerate().map(|(gi, g)| serde_json::json!({
                        "name": g.name,
                        "choices": g.options.iter().enumerate().filter(|(oi, _)| picked(sel, si, gi, *oi))
                            .map(|(oi, o)| serde_json::json!({"name": o.name, "idx": oi})).collect::<Vec<_>>(),
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();
        serde_json::json!({ "type": "fomod", "options": steps })
    }

    /// Applies saved choices (Vortex `installerChoices`, or its `options`
    /// array) over the defaults. Matched by step/group/option name; groups
    /// the choices name are set exactly. Returns how many groups matched.
    pub fn apply_choices(&self, sel: &mut Selection, ctx: &Context, choices: &serde_json::Value) -> usize {
        let options = choices.get("options").unwrap_or(choices);
        let Some(steps) = options.as_array() else { return 0 };
        let mut matched = 0;
        for s in steps {
            let sname = s.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let Some(si) = self.steps.iter().position(|x| x.name == sname) else { continue };
            for g in s.get("groups").and_then(|v| v.as_array()).into_iter().flatten() {
                let gname = g.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let Some(gi) = self.steps[si].groups.iter().position(|x| x.name == gname) else { continue };
                let opts = &self.steps[si].groups[gi].options;
                let mut row = vec![false; opts.len()];
                for c in g.get("choices").and_then(|v| v.as_array()).into_iter().flatten() {
                    let by_name = c.get("name").and_then(|v| v.as_str()).and_then(|n| opts.iter().position(|o| o.name == n));
                    let by_idx = c.get("idx").and_then(|v| v.as_u64()).map(|i| i as usize).filter(|i| *i < opts.len());
                    if let Some(oi) = by_name.or(by_idx) {
                        row[oi] = true;
                    }
                }
                sel[si][gi] = row;
                matched += 1;
            }
        }
        let _ = ctx;
        matched
    }
}

fn picked(sel: &Selection, si: usize, gi: usize, oi: usize) -> bool {
    sel.get(si).and_then(|s| s.get(gi)).and_then(|g| g.get(oi)).copied().unwrap_or(false)
}

fn eval(c: &Cond, flags: &HashMap<String, String>, ctx: &Context) -> bool {
    match c {
        Cond::All(v) => v.iter().all(|c| eval(c, flags, ctx)),
        Cond::Any(v) => v.is_empty() || v.iter().any(|c| eval(c, flags, ctx)),
        // An unset flag equals "" (FOMM behaviour, used as "not chosen").
        Cond::Flag(k, v) => flags.get(k).map_or("", String::as_str) == v,
        Cond::File(f, s) => ctx.state(f) == *s,
        Cond::Version => true,
    }
}

/// FOMOD paths: backslashes, maybe leading/trailing separators.
fn norm(p: &str) -> String {
    p.replace('\\', "/").split('/').filter(|s| !s.is_empty() && *s != ".").collect::<Vec<_>>().join("/")
}

/// Finds `rel` under `base` ignoring case, like Windows does.
pub fn resolve_ci(base: &Path, rel: &str) -> Option<PathBuf> {
    let mut cur = base.to_path_buf();
    for part in rel.split('/').filter(|s| !s.is_empty()) {
        let exact = cur.join(part);
        if exact.symlink_metadata().is_ok() {
            cur = exact;
            continue;
        }
        let found = std::fs::read_dir(&cur).ok()?.flatten().find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(part))?;
        cur = found.path();
    }
    Some(cur)
}

/// (source file, destination relative path) for every file the chosen
/// items install, folders expanded; a later item wins a destination.
pub fn plan(fomod_root: &Path, files: &[(String, String, bool)]) -> Result<BTreeMap<String, PathBuf>, String> {
    let mut out: BTreeMap<String, PathBuf> = BTreeMap::new();
    // Destinations compare case-insensitively (Windows); keep the first
    // spelling seen so two cases of one folder do not split.
    let mut spelled: HashMap<String, String> = HashMap::new();
    let mut put = |out: &mut BTreeMap<String, PathBuf>, dst: String, src: PathBuf| {
        // Every prefix ("textures", "textures/sky") keeps its first spelling.
        let mut name = String::new();
        for part in dst.split('/') {
            let cand = if name.is_empty() { part.to_owned() } else { format!("{name}/{part}") };
            name = spelled.entry(cand.to_ascii_lowercase()).or_insert(cand).clone();
        }
        out.insert(name, src);
    };
    for (src, dst, folder) in files {
        if dst.split('/').any(|p| p == "..") || src.split('/').any(|p| p == "..") {
            return Err(format!("unsafe path in installer: {src} → {dst}"));
        }
        let Some(from) = resolve_ci(fomod_root, src) else {
            // FOMM skips missing files; so do we (and say so in the log).
            continue;
        };
        if *folder || from.is_dir() {
            for rel in crate::walk(&from) {
                let d = if dst.is_empty() { rel.clone() } else { format!("{dst}/{rel}") };
                put(&mut out, d, from.join(&rel));
            }
        } else if !dst.is_empty() {
            put(&mut out, dst.clone(), from);
        } else {
            // A file with an empty destination goes to the root.
            let name = from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            put(&mut out, name, from);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0" encoding="UTF-16"?>
<config xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://qconsulting.ca/fo3/ModConfig5.0.xsd">
  <moduleName>Better Sky</moduleName>
  <requiredInstallFiles><file source="Core\BetterSky.esp" destination="BetterSky.esp"/></requiredInstallFiles>
  <installSteps order="Explicit">
    <installStep name="Resolution">
      <optionalFileGroups order="Explicit">
        <group name="Textures" type="SelectExactlyOne">
          <plugins order="Explicit">
            <plugin name="2K"><description>Sharp</description><image path="fomod\2k.png"/>
              <files><folder source="2K" destination="textures"/></files>
              <conditionFlags><flag name="res">2k</flag></conditionFlags>
              <typeDescriptor><type name="Recommended"/></typeDescriptor></plugin>
            <plugin name="1K"><description>Light</description>
              <files><folder source="1K" destination="textures"/></files>
              <conditionFlags><flag name="res">1k</flag></conditionFlags>
              <typeDescriptor><type name="Optional"/></typeDescriptor></plugin>
          </plugins>
        </group>
        <group name="Extras" type="SelectAny">
          <plugins>
            <plugin name="Stars"><description/><files><file source="extra/stars.dds" destination="textures/stars.dds"/></files>
              <typeDescriptor><type name="Optional"/></typeDescriptor></plugin>
            <plugin name="Aurora"><description/><files><file source="extra/aurora.dds" destination="textures/aurora.dds"/></files>
              <typeDescriptor><dependencyType><defaultType name="Optional"/>
                <patterns><pattern><dependencies><fileDependency file="Dawnguard.esm" state="Missing"/></dependencies><type name="NotUsable"/></pattern></patterns>
              </dependencyType></typeDescriptor></plugin>
          </plugins>
        </group>
      </optionalFileGroups>
    </installStep>
    <installStep name="2K patches">
      <visible><flagDependency flag="res" value="2k"/></visible>
      <optionalFileGroups><group name="Patch" type="SelectAll"><plugins>
        <plugin name="Clouds 2K"><description/><files><file source="patch/clouds.dds" destination="textures/clouds.dds" priority="5"/></files>
          <typeDescriptor><type name="Required"/></typeDescriptor></plugin>
      </plugins></group></optionalFileGroups>
    </installStep>
  </installSteps>
  <conditionalFileInstalls><patterns>
    <pattern><dependencies operator="Or"><flagDependency flag="res" value="1k"/></dependencies>
      <files><file source="lite.ini" destination="BetterSky.ini"/></files></pattern>
  </patterns></conditionalFileInstalls>
</config>"#;

    fn utf16le(s: &str) -> Vec<u8> {
        let mut v = vec![0xFF, 0xFE];
        for u in s.encode_utf16() {
            v.extend(u.to_le_bytes());
        }
        v
    }

    #[test]
    fn parses_utf16_and_follows_choices_flags_and_priorities() {
        let inst = Installer::parse(&utf16le(XML)).unwrap();
        assert_eq!(inst.name, "Better Sky");
        assert_eq!(inst.steps.len(), 2);
        // Ascending (default) order sorts "Extras" group options by name.
        assert_eq!(inst.steps[0].groups[1].options.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["Aurora", "Stars"]);
        let ctx = Context::default();
        let mut sel = inst.defaults(&ctx);
        // Recommended 2K is preselected; the 2K step is visible.
        assert_eq!(sel[0][0], vec![true, false]);
        assert_eq!(inst.visible_steps(&sel, &ctx), vec![0, 1]);
        // Aurora needs Dawnguard: NotUsable without it.
        assert!(!inst.toggle(&mut sel, &ctx, 0, 1, 0));
        let mut ctx2 = Context::default();
        ctx2.active.insert("dawnguard.esm".into());
        assert!(inst.toggle(&mut sel, &ctx2, 0, 1, 0));
        // Exactly-one: picking 1K drops 2K and hides the 2K step.
        assert!(inst.toggle(&mut sel, &ctx, 0, 0, 1));
        assert_eq!(sel[0][0], vec![false, true]);
        assert!(!inst.toggle(&mut sel, &ctx, 0, 0, 1), "cannot empty an exactly-one group");
        assert_eq!(inst.visible_steps(&sel, &ctx), vec![0]);
        let files = inst.files(&sel, &ctx);
        let dsts: Vec<&str> = files.iter().map(|f| f.1.as_str()).collect();
        assert!(dsts.contains(&"BetterSky.esp") && dsts.contains(&"BetterSky.ini") && dsts.contains(&"textures"));
        assert!(!dsts.contains(&"textures/clouds.dds"), "hidden step installs nothing");
        // Back to 2K: the patch (priority 5) comes last.
        inst.toggle(&mut sel, &ctx, 0, 0, 0);
        let files = inst.files(&sel, &ctx);
        assert_eq!(files.last().unwrap().1, "textures/clouds.dds");
        assert_eq!(files[0].0, "Core/BetterSky.esp");
        // Choices round-trip in Vortex's format.
        let saved = inst.to_choices(&sel, &ctx);
        assert_eq!(saved["type"], "fomod");
        assert_eq!(saved["options"][0]["groups"][0]["choices"][0]["name"], "2K");
        let mut again = inst.defaults(&ctx);
        inst.toggle(&mut again, &ctx, 0, 0, 1);
        assert_eq!(inst.apply_choices(&mut again, &ctx, &saved), 3);
        assert_eq!(again, sel);
    }

    #[test]
    fn plan_expands_folders_case_insensitively() {
        let t = tempfile::tempdir().unwrap();
        let r = t.path();
        for f in ["2K/Sky.dds", "2K/sub/Moon.dds", "Core/BetterSky.esp"] {
            std::fs::create_dir_all(r.join(f).parent().unwrap()).unwrap();
            std::fs::write(r.join(f), f).unwrap();
        }
        let files = vec![
            ("core/bettersky.esp".to_string(), "BetterSky.esp".to_string(), false),
            ("2k".to_string(), "textures".to_string(), true),
            ("missing.txt".to_string(), "x.txt".to_string(), false),
            ("2K/Sky.dds".to_string(), "Textures/sky.dds".to_string(), false),
        ];
        let p = plan(r, &files).unwrap();
        assert_eq!(p.keys().collect::<Vec<_>>(), ["BetterSky.esp", "textures/Sky.dds", "textures/sub/Moon.dds"]);
        assert!(plan(r, &[("a".into(), "../x".into(), false)]).is_err());
    }
}
