//! OpenMW (the open-source Morrowind engine, `games/openmw` on FreeBSD):
//! its `openmw.cfg` holds the data folders (`data="..."`, later folders
//! win for files with the same path) and the load order (`content=Name`,
//! one line per active plugin, in order).
//!
//! Sources (read 2026-12-10): OpenMW docs "How To Install and Use Mods"
//! (`data=` lines, quotes required, `content=` enables plugins) and
//! "Paths" (`$XDG_CONFIG_HOME/openmw` or `$HOME/.config/openmw` on
//! Linux/BSD). LOOT's condition docs: OpenMW does not force master plugins
//! to load before others. Values may be quoted with `&` as escape
//! character (`&"` = quote, `&&` = ampersand), as OpenMW writes them.

use std::path::{Path, PathBuf};

pub fn config_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_default();
    base.join("openmw").join("openmw.cfg")
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cfg {
    pub data: Vec<PathBuf>,
    pub content: Vec<String>,
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    let Some(inner) = v.strip_prefix('"').and_then(|x| x.strip_suffix('"')) else { return v.to_owned() };
    let mut out = String::new();
    let mut it = inner.chars();
    while let Some(c) = it.next() {
        if c == '&' {
            if let Some(n) = it.next() {
                out.push(n);
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn parse(text: &str) -> Cfg {
    let mut c = Cfg::default();
    for l in text.lines().map(str::trim).filter(|l| !l.starts_with('#')) {
        let Some((k, v)) = l.split_once('=') else { continue };
        match k.trim() {
            "data" => c.data.push(PathBuf::from(unquote(v))),
            "content" if !v.trim().is_empty() => c.content.push(v.trim().to_owned()),
            _ => {}
        }
    }
    c
}

pub fn read(path: &Path) -> Cfg {
    std::fs::read_to_string(path).map(|t| parse(&t)).unwrap_or_default()
}

/// The config with its `content=` lines replaced by `content` (put where
/// the first old one was, else at the end); everything else is kept.
pub fn with_content(text: &str, content: &[String]) -> String {
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let block: String = content.iter().map(|c| format!("content={c}{nl}")).collect();
    let mut out = String::new();
    let mut placed = false;
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("content=") {
            if !placed {
                out.push_str(&block);
                placed = true;
            }
            continue;
        }
        out.push_str(line);
    }
    if !placed {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(nl);
        }
        out.push_str(&block);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_rewrites_openmw_cfg() {
        let t = "fallback-archive=Morrowind.bsa\ndata=\"/games/Morrowind/Data Files\"\ndata=\"/mods/Tom &\"Big&\" &&Co\"\ncontent=Morrowind.esm\ncontent=Tribunal.esm\nencoding=win1252\n";
        let c = parse(t);
        assert_eq!(c.data, [PathBuf::from("/games/Morrowind/Data Files"), PathBuf::from("/mods/Tom \"Big\" &Co")]);
        assert_eq!(c.content, ["Morrowind.esm", "Tribunal.esm"]);
        let n = with_content(t, &["Morrowind.esm".into(), "Mod.esp".into(), "scripts.omwscripts".into()]);
        assert_eq!(n, "fallback-archive=Morrowind.bsa\ndata=\"/games/Morrowind/Data Files\"\ndata=\"/mods/Tom &\"Big&\" &&Co\"\ncontent=Morrowind.esm\ncontent=Mod.esp\ncontent=scripts.omwscripts\nencoding=win1252\n");
        assert_eq!(with_content("data=\"/x\"", &["A.esp".into()]), "data=\"/x\"\ncontent=A.esp\n");
    }
}
