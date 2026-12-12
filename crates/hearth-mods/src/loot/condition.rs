//! LOOT condition strings (`file("x.esp") and not active("y.esp")`).
//!
//! Written from LOOT's documentation (libloot `docs/metadata/conditions.rst`,
//! read 2026-12-10): grammar `expression = compound {or compound}`,
//! `compound = condition {and condition}`, `condition = [not] function |
//! [not] "(" expression ")"`; the functions and the version comparison
//! rules listed there. No LOOT code was used.
//!
//! Evaluation is three-valued: `None` = Hearth cannot tell (e.g. a version
//! it cannot read). A whole condition that ends up `None` counts as false,
//! so unknowns never show a message or add a rule by accident.

use regex::Regex;
use std::cmp::Ordering;

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Or(Vec<Expr>),
    And(Vec<Expr>),
    Not(Box<Expr>),
    Call(Func),
}

#[derive(Debug, Clone, PartialEq, Eq, Copy)]
pub enum Cmp {
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Func {
    File(String),
    Readable(String),
    Active(String),
    Many(String),
    ManyActive(String),
    IsMaster(String),
    IsExecutable(String),
    FileSize(String, u64),
    Checksum(String, u32),
    Version(String, Cmp, String),
    ProductVersion(String, Cmp, String),
    FilenameVersion(String, Cmp, String),
    DescriptionContains(String, String),
}

/// What conditions may ask about the game. Paths are relative to the
/// folder plugins live in (`Data/`); `../` reaches the game folder.
pub trait Env {
    fn exists(&self, path: &str) -> bool;
    fn readable(&self, path: &str) -> bool;
    /// File names in `dir` matching `re` (whole name, case-insensitive).
    fn matching(&self, dir: &str, re: &Regex) -> Vec<String>;
    fn is_active(&self, plugin: &str) -> bool;
    fn active_plugins(&self) -> Vec<String>;
    fn is_master(&self, plugin: &str) -> bool;
    fn size(&self, path: &str) -> Option<u64>;
    fn crc32(&self, path: &str) -> Option<u32>;
    /// Plugin: version from its description; executable: file version.
    fn version(&self, path: &str) -> Option<String>;
    fn product_version(&self, path: &str) -> Option<String>;
    fn description(&self, path: &str) -> Option<String>;
    fn is_executable(&self, path: &str) -> bool;
    /// Starfield blueprint master (loads after every other plugin).
    fn is_blueprint_master(&self, _plugin: &str) -> bool {
        false
    }
    /// A light (small) plugin, by the game's own rules.
    fn is_light(&self, _plugin: &str) -> bool {
        false
    }
}

/// A path is a regex if it has any of `:\*?|` (LOOT docs).
pub fn is_regex(s: &str) -> bool {
    s.contains([':', '\\', '*', '?', '|'])
}

/// Splits a regex path into its literal folder and filename regex.
fn split_regex_path(p: &str) -> (String, String) {
    match p.rfind('/') {
        Some(i) => (p[..i].to_owned(), p[i + 1..].to_owned()),
        None => (String::new(), p.to_owned()),
    }
}

fn whole(re: &str) -> Option<Regex> {
    regex::RegexBuilder::new(&format!("^(?:{re})$")).case_insensitive(true).build().ok()
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Word(String),
    Str(String),
    Open,
    Close,
    Comma,
    Cmp(Cmp),
}

/// Tokens, each with whether whitespace came right before it (LOOT allows
/// whitespace only around and/or/not, around brackets of expressions and
/// around commas, not just inside a function's brackets).
fn lex_spaced(s: &str) -> Result<Vec<(Tok, bool)>, String> {
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out: Vec<(Tok, bool)> = Vec::new();
    let mut space = false;
    while i < c.len() {
        let ch = c[i];
        let n_before = out.len();
        match ch {
            ' ' | '\t' | '\r' | '\n' => {
                i += 1;
                space = true;
                continue;
            }
            '(' => {
                out.push((Tok::Open, space));
                i += 1
            }
            ')' => {
                out.push((Tok::Close, space));
                i += 1
            }
            ',' => {
                out.push((Tok::Comma, space));
                i += 1
            }
            '"' => {
                let start = i + 1;
                let end = (start..c.len()).find(|&j| c[j] == '"').ok_or("unclosed string")?;
                out.push((Tok::Str(c[start..end].iter().collect()), space));
                i = end + 1;
            }
            '=' | '!' | '<' | '>' => {
                let two: String = c[i..(i + 2).min(c.len())].iter().collect();
                let (op, n) = match two.as_str() {
                    "==" => (Cmp::Eq, 2),
                    "!=" => (Cmp::Ne, 2),
                    "<=" => (Cmp::Le, 2),
                    ">=" => (Cmp::Ge, 2),
                    _ if ch == '<' => (Cmp::Lt, 1),
                    _ if ch == '>' => (Cmp::Gt, 1),
                    _ => return Err(format!("unexpected '{ch}'")),
                };
                out.push((Tok::Cmp(op), space));
                i += n;
            }
            _ if ch.is_ascii_alphanumeric() || ch == '_' => {
                let start = i;
                while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_') {
                    i += 1;
                }
                // "notfile", "andfile", "oror": a keyword glued to what
                // follows is still a keyword (as libloot reads it).
                let mut w: String = c[start..i].iter().collect();
                let mut sp = space;
                loop {
                    let kw = ["not", "and", "or"].into_iter().find(|k| w.len() > k.len() && w.starts_with(k));
                    match kw {
                        Some(k) => {
                            out.push((Tok::Word(k.to_owned()), sp));
                            w = w[k.len()..].to_owned();
                            sp = false;
                        }
                        None => break,
                    }
                }
                out.push((Tok::Word(w), sp));
            }
            _ => return Err(format!("unexpected '{ch}'")),
        }
        if out.len() > n_before {
            space = false;
        }
    }
    Ok(out)
}

struct Parser {
    t: Vec<Tok>,
    /// Whitespace right before each token.
    sp: Vec<bool>,
    i: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.t.get(self.i).cloned();
        self.i += 1;
        t
    }
    fn word(&self, w: &str) -> bool {
        matches!(self.peek(), Some(Tok::Word(x)) if x == w)
    }
    /// An empty side of an "or" (at the end, before another "or", before
    /// a ")" or at the start) is an empty condition, which holds: libloot's
    /// behaviour.
    fn or_side(&mut self) -> Result<Expr, String> {
        if self.peek().is_none() || self.word("or") || self.peek() == Some(&Tok::Close) {
            return Ok(Expr::And(Vec::new()));
        }
        self.compound()
    }
    fn expr(&mut self) -> Result<Expr, String> {
        let mut v = vec![self.or_side()?];
        while self.word("or") {
            self.i += 1;
            v.push(self.or_side()?);
        }
        Ok(if v.len() == 1 { v.remove(0) } else { Expr::Or(v) })
    }
    fn compound(&mut self) -> Result<Expr, String> {
        let mut v = vec![self.cond()?];
        while self.word("and") {
            self.i += 1;
            v.push(self.cond()?);
        }
        Ok(if v.len() == 1 { v.remove(0) } else { Expr::And(v) })
    }
    fn cond(&mut self) -> Result<Expr, String> {
        if self.word("not") {
            self.i += 1;
            // One "not" per condition (LOOT's grammar).
            if self.word("not") {
                return Err("\"not not\" is not allowed".into());
            }
            return Ok(Expr::Not(Box::new(self.cond()?)));
        }
        if self.peek() == Some(&Tok::Open) {
            self.i += 1;
            let e = self.expr()?;
            if self.next() != Some(Tok::Close) {
                return Err("missing ')'".into());
            }
            return Ok(e);
        }
        let Some(Tok::Word(name)) = self.next() else { return Err("expected a function".into()) };
        let open_at = self.i;
        if self.next() != Some(Tok::Open) || self.sp[open_at] {
            return Err(format!("{name}: expected '(' right after the name"));
        }
        if self.sp.get(self.i).copied().unwrap_or(false) {
            return Err(format!("{name}: no space allowed after '('"));
        }
        let mut args = Vec::new();
        let mut last_comma = false;
        loop {
            let at = self.i;
            match self.next() {
                Some(Tok::Close) => {
                    if self.sp[at] && !last_comma {
                        return Err(format!("{name}: no space allowed before ')'"));
                    }
                    break;
                }
                Some(Tok::Comma) => {
                    last_comma = true;
                    continue;
                }
                Some(t) => args.push(t),
                None => return Err(format!("{name}: missing ')'")),
            }
            last_comma = false;
        }
        func(&name, args).map(Expr::Call)
    }
}

fn func(name: &str, a: Vec<Tok>) -> Result<Func, String> {
    // Empty paths and regexes are errors in libloot.
    let s = |i: usize| match a.get(i) {
        Some(Tok::Str(x)) if x.is_empty() => Err(format!("{name}: argument {} is empty", i + 1)),
        Some(Tok::Str(x)) => Ok(x.clone()),
        _ => Err(format!("{name}: argument {} must be a quoted string", i + 1)),
    };
    let w = |i: usize| match a.get(i) {
        Some(Tok::Word(x)) => Ok(x.clone()),
        _ => Err(format!("{name}: argument {} must be a number", i + 1)),
    };
    // version(path, cmp, "v") and the deprecated version(path, "v", cmp).
    let versioned = || -> Result<(String, Cmp, String), String> {
        match (a.get(1), a.get(2)) {
            (Some(Tok::Cmp(c)), Some(Tok::Str(v))) | (Some(Tok::Str(v)), Some(Tok::Cmp(c))) => Ok((s(0)?, *c, v.clone())),
            _ => Err(format!("{name}: expected (path, comparator, version)")),
        }
    };
    Ok(match name {
        "file" => Func::File(s(0)?),
        "readable" => Func::Readable(s(0)?),
        "active" => Func::Active(s(0)?),
        "many" => Func::Many(s(0)?),
        "many_active" => Func::ManyActive(s(0)?),
        "is_master" => Func::IsMaster(s(0)?),
        "is_executable" => Func::IsExecutable(s(0)?),
        "file_size" => Func::FileSize(s(0)?, w(1)?.parse().map_err(|_| "file_size: bad size")?),
        "checksum" => Func::Checksum(s(0)?, u32::from_str_radix(w(1)?.trim_start_matches("0x"), 16).map_err(|_| "checksum: bad CRC")?),
        "version" => {
            let (p, c, v) = versioned()?;
            Func::Version(p, c, v)
        }
        "product_version" => {
            let (p, c, v) = versioned()?;
            Func::ProductVersion(p, c, v)
        }
        "filename_version" => {
            let (p, c, v) = versioned()?;
            // Its filename regex must have exactly one capturing group.
            let groups = regex::Regex::new(&split_regex_path(&p).1).map(|r| r.captures_len() - 1).map_err(|e| format!("{name}: {e}"))?;
            if groups != 1 {
                return Err(format!("{name}: the regex needs exactly one capturing group"));
            }
            Func::FilenameVersion(p, c, v)
        }
        "description_contains" => Func::DescriptionContains(s(0)?, s(1)?),
        other => return Err(format!("unknown function {other}")),
    })
}

pub fn parse(s: &str) -> Result<Expr, String> {
    // An empty condition always holds (as in libloot).
    if s.trim().is_empty() {
        return Ok(Expr::And(Vec::new()));
    }
    // No whitespace before the condition or after it (except right after a
    // trailing "or", see `expr`).
    if s.starts_with(char::is_whitespace) {
        return Err("whitespace before the condition".into());
    }
    let toks = lex_spaced(s)?;
    let trailing_space = s.ends_with(char::is_whitespace);
    let ends_with_or = matches!(toks.last(), Some((Tok::Word(w), _)) if w == "or");
    if trailing_space && !ends_with_or {
        return Err("whitespace after the condition".into());
    }
    let mut p = Parser { sp: toks.iter().map(|x| x.1).collect(), t: toks.into_iter().map(|x| x.0).collect(), i: 0 };
    let e = p.expr()?;
    if p.i != p.t.len() {
        return Err("unexpected text after the condition".into());
    }
    Ok(e)
}

/// Evaluates; `None` = cannot tell.
pub fn eval(e: &Expr, env: &dyn Env) -> Option<bool> {
    match e {
        // Kleene logic: true wins an "or", false wins an "and".
        Expr::Or(v) => {
            let r: Vec<Option<bool>> = v.iter().map(|x| eval(x, env)).collect();
            if r.contains(&Some(true)) {
                Some(true)
            } else if r.contains(&None) {
                None
            } else {
                Some(false)
            }
        }
        Expr::And(v) => {
            let r: Vec<Option<bool>> = v.iter().map(|x| eval(x, env)).collect();
            if r.contains(&Some(false)) {
                Some(false)
            } else if r.contains(&None) {
                None
            } else {
                Some(true)
            }
        }
        Expr::Not(x) => eval(x, env).map(|b| !b),
        Expr::Call(f) => call(f, env),
    }
}

/// Parses and evaluates; anything unknown or unparsable is false.
pub fn holds(condition: Option<&str>, env: &dyn Env) -> bool {
    match condition {
        None => true,
        Some(c) => parse(c).ok().and_then(|e| eval(&e, env)).unwrap_or(false),
    }
}

fn call(f: &Func, env: &dyn Env) -> Option<bool> {
    let regex_files = |p: &str| {
        let (dir, re) = split_regex_path(p);
        whole(&re).map(|re| env.matching(&dir, &re))
    };
    Some(match f {
        Func::File(p) if is_regex(p) => !regex_files(p)?.is_empty(),
        Func::File(p) => env.exists(p),
        Func::Readable(p) => env.readable(p),
        // Active plugins live in the plugin folder: a regex with a folder
        // never matches one (as in libloot).
        Func::Active(p) if is_regex(p) && !split_regex_path(p).0.is_empty() => false,
        Func::ManyActive(p) if !split_regex_path(p).0.is_empty() => false,
        Func::Active(p) if is_regex(p) => {
            let re = whole(&split_regex_path(p).1)?;
            env.active_plugins().iter().any(|a| re.is_match(a))
        }
        Func::Active(p) => env.is_active(p),
        Func::Many(p) => regex_files(p)?.len() > 1,
        Func::ManyActive(p) => {
            let re = whole(&split_regex_path(p).1)?;
            env.active_plugins().iter().filter(|a| re.is_match(a)).count() > 1
        }
        Func::IsMaster(p) => env.is_master(p),
        Func::IsExecutable(p) => env.is_executable(p),
        Func::FileSize(p, n) => env.size(p) == Some(*n),
        Func::Checksum(p, c) => env.crc32(p) == Some(*c),
        Func::Version(p, c, v) => {
            if !env.exists(p) {
                return Some(false);
            }
            match env.version(p) {
                Some(got) => cmp(&got, *c, v),
                // A plugin without a version: false (LOOT docs).
                None if is_plugin_file(p) => false,
                None => return None,
            }
        }
        Func::ProductVersion(p, c, v) => {
            if !env.exists(p) {
                return Some(false);
            }
            cmp(&env.product_version(p)?, *c, v)
        }
        Func::FilenameVersion(p, c, v) => {
            let (dir, re) = split_regex_path(p);
            let re = whole(&re)?;
            env.matching(&dir, &re).iter().filter_map(|n| re.captures(n).and_then(|m| m.get(1)).map(|m| m.as_str().to_owned())).any(|got| cmp(&got, *c, v))
        }
        Func::DescriptionContains(p, re) => {
            let re = regex::RegexBuilder::new(re).case_insensitive(true).build().ok()?;
            env.description(p).is_some_and(|d| re.is_match(&d))
        }
    })
}

fn is_plugin_file(p: &str) -> bool {
    let l = p.to_ascii_lowercase();
    [".esp", ".esm", ".esl", ".omwaddon", ".omwgame"].iter().any(|e| l.ends_with(e))
}

fn cmp(actual: &str, c: Cmp, given: &str) -> bool {
    let o = compare_versions(actual, given);
    match c {
        Cmp::Eq => o == Ordering::Equal,
        Cmp::Ne => o != Ordering::Equal,
        Cmp::Lt => o == Ordering::Less,
        Cmp::Gt => o == Ordering::Greater,
        Cmp::Le => o != Ordering::Greater,
        Cmp::Ge => o != Ordering::Less,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Id {
    Num(u64),
    Text(String),
}

fn ids(s: &str, seps: &[char]) -> Vec<Id> {
    s.split(|c| seps.contains(&c)).map(|p| p.parse::<u64>().map(Id::Num).unwrap_or_else(|_| Id::Text(p.to_lowercase()))).collect()
}

/// Release IDs (numbers or text) then pre-release IDs; build metadata
/// (`+...`) is ignored.
fn split_version(v: &str) -> (Vec<Id>, Vec<Id>) {
    let v = v.trim();
    // "0, 2, 0, 12" means 0.2.0.12.
    let v = if v.split(", ").count() == 4 && v.split(", ").all(|p| p.chars().all(|c| c.is_ascii_digit())) { v.replace(", ", ".") } else { v.to_owned() };
    let v = v.split('+').next().unwrap_or("");
    let cut = v.find(['-', ' ', ':', '_']);
    let (rel, pre) = match cut {
        Some(i) => (&v[..i], &v[i + 1..]),
        None => (v, ""),
    };
    let pre = if pre.is_empty() { Vec::new() } else { ids(pre, &['.', '-', ' ', ':', '_']) };
    (ids(rel, &['.', ',']), pre)
}

fn leading_num(s: &str) -> Option<u64> {
    let d: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    d.parse().ok()
}

fn cmp_release(a: &Id, b: &Id) -> Ordering {
    match (a, b) {
        (Id::Num(x), Id::Num(y)) => x.cmp(y),
        (Id::Text(x), Id::Text(y)) => x.cmp(y),
        (Id::Text(t), Id::Num(n)) => match leading_num(t) {
            None => Ordering::Greater,
            Some(m) if m == *n => Ordering::Greater,
            Some(m) => m.cmp(n),
        },
        (Id::Num(_), Id::Text(_)) => cmp_release(b, a).reverse(),
    }
}

fn cmp_pre(a: &Id, b: &Id) -> Ordering {
    match (a, b) {
        (Id::Num(x), Id::Num(y)) => x.cmp(y),
        (Id::Num(_), Id::Text(_)) => Ordering::Less,
        (Id::Text(_), Id::Num(_)) => Ordering::Greater,
        (Id::Text(x), Id::Text(y)) => x.cmp(y),
    }
}

/// Compares versions as LOOT's docs describe (SemVer-like, any number of
/// release numbers padded with zeros, text IDs case-insensitive).
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let (mut ra, pa) = split_version(a);
    let (mut rb, pb) = split_version(b);
    let n = ra.len().max(rb.len());
    ra.resize(n, Id::Num(0));
    rb.resize(n, Id::Num(0));
    for (x, y) in ra.iter().zip(&rb) {
        let o = cmp_release(x, y);
        if o != Ordering::Equal {
            return o;
        }
    }
    // A pre-release is lower than the release itself (SemVer).
    match (pa.is_empty(), pb.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        _ => {}
    }
    for (x, y) in pa.iter().zip(&pb) {
        let o = cmp_pre(x, y);
        if o != Ordering::Equal {
            return o;
        }
    }
    pa.len().cmp(&pb.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake;
    impl Env for Fake {
        fn exists(&self, p: &str) -> bool {
            ["a.esp", "b.esm", "../SkyrimSE.exe"].contains(&p)
        }
        fn readable(&self, p: &str) -> bool {
            self.exists(p)
        }
        fn matching(&self, dir: &str, re: &Regex) -> Vec<String> {
            if dir.is_empty() { ["a.esp", "b.esm", "c.esp"].iter().filter(|n| re.is_match(n)).map(|s| s.to_string()).collect() } else { Vec::new() }
        }
        fn is_active(&self, p: &str) -> bool {
            p == "a.esp"
        }
        fn active_plugins(&self) -> Vec<String> {
            vec!["a.esp".into(), "c.esp".into()]
        }
        fn is_master(&self, p: &str) -> bool {
            p == "b.esm"
        }
        fn size(&self, _: &str) -> Option<u64> {
            Some(10)
        }
        fn crc32(&self, p: &str) -> Option<u32> {
            (p == "a.esp").then_some(0x17AB5E20)
        }
        fn version(&self, p: &str) -> Option<String> {
            (p == "a.esp").then(|| "5.0.24".into())
        }
        fn product_version(&self, _: &str) -> Option<String> {
            Some("1.6.1170.0".into())
        }
        fn description(&self, _: &str) -> Option<String> {
            Some("Version: 5.0.24 by someone".into())
        }
        fn is_executable(&self, p: &str) -> bool {
            p.ends_with(".exe")
        }
    }

    #[test]
    fn grammar_and_functions() {
        let t = |s: &str| eval(&parse(s).unwrap(), &Fake);
        assert_eq!(t(r#"file("a.esp") and not active("b.esm")"#), Some(true));
        // and binds tighter than or.
        assert_eq!(t(r#"file("x.esp") and file("a.esp") or not file("x.esp")"#), Some(true));
        assert_eq!(t(r#"file("x.esp") and (file("a.esp") or not file("x.esp"))"#), Some(false));
        assert_eq!(t(r#"checksum("a.esp", 17AB5E20)"#), Some(true));
        assert_eq!(t(r#"version("a.esp", >=, "5.0.24")"#), Some(true));
        assert_eq!(t(r#"version("a.esp", "5.1", <)"#), Some(true), "deprecated argument order");
        assert_eq!(t(r#"version("b.esm", ==, "1")"#), Some(false), "a plugin without a version: false (LOOT docs, libloot)");
        // libloot's syntax rules (differential tests, 2026-12-11).
        assert!(parse(r#"file( "a.esp" )"#).is_err() && parse(r#"not not file("a.esp")"#).is_err() && parse(r#" file("a.esp")"#).is_err());
        assert!(parse(r#"file("")"#).is_err() && parse(r#"filename_version("x_.+\.dll", ==, "1")"#).is_err());
        assert_eq!(t(""), Some(true));
        assert_eq!(t(r#"notfile("x.esp")"#), Some(true));
        assert_eq!(t(r#"file("x.esp") or"#), Some(true), "an empty side of \"or\" holds");
        assert!(parse(r#"file("a.esp") and"#).is_err());
        assert_eq!(t(r#"version("zz.esp", ==, "1")"#), Some(false), "missing file: false");
        assert_eq!(t(r#"readable("../SkyrimSE.exe") and product_version("../SkyrimSE.exe", <, "1.6.1179.0")"#), Some(true));
        assert_eq!(t(r#"many("[ac]\.esp")"#), Some(true));
        assert_eq!(t(r#"many_active("b\.esm")"#), Some(false));
        assert_eq!(t(r#"active("c\.esp") and is_master("b.esm")"#), Some(true));
        assert_eq!(t(r#"description_contains("a.esp", "by some")"#), Some(true));
        assert!(!holds(Some(r#"version("b.esm", ==, "1") or file("x")"#), &Fake), "unknown counts as false");
        assert!(holds(Some(r#"version("b.esm", ==, "1") or file("a.esp")"#), &Fake), "true wins an or");
        assert!(parse("file(\"a\") and").is_err() && parse("nope(\"a\")").is_err());
    }

    #[test]
    fn versions_compare_like_the_docs() {
        use Ordering::*;
        let c = compare_versions;
        assert_eq!(c("01.02.03", "1.2.3"), Equal);
        assert_eq!(c("1.2.3.4", "1,2,3,4"), Equal);
        assert_eq!(c("1.0.1-beta", "1-beta"), Greater);
        assert_eq!(c("1.2.3-alpha.1", "1.2.3_alpha-1"), Equal);
        assert_eq!(c("1.A", "1.1"), Greater);
        assert_eq!(c("1.1A", "1.1"), Greater);
        assert_eq!(c("1.2", "1.1A"), Greater);
        assert_eq!(c("1.0.0-alpha", "1.0.0-Beta"), Less);
        assert_eq!(c("0, 2, 0, 12", "0.2.0.12"), Equal);
        assert_eq!(c("1.6.1170.0", "1.6.1179.0"), Less);
        assert_eq!(c("1.0.0-rc", "1.0.0"), Less);
    }
}
