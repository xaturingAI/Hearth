//! Per-game Steam launch options (`LaunchOptions` in
//! `userdata/<account id>/config/localconfig.vdf`, under
//! `UserLocalConfigStore/Software/Valve/Steam/apps/<appid>`).
//!
//! Steam keeps this file in memory and writes it back when it exits, so it
//! may only be edited while Steam is not running (the caller checks).
//! Edits are surgical: only the one value changes, the rest of the file
//! stays byte for byte (so nothing else of Steam's config is reformatted).

use std::path::{Path, PathBuf};

/// SteamID64 of account id 0 (SteamID64 = this + account id).
const STEAMID64_BASE: u64 = 76_561_197_960_265_728;

/// The account whose `localconfig.vdf` is used: the most recent login in
/// `config/loginusers.vdf`, or the only one.
pub fn account_id(steam_home: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(steam_home.join("config/loginusers.vdf")).ok()?;
    let vdf = keyvalues_parser::parse(&text).map(keyvalues_parser::Vdf::from).ok()?;
    let users = vdf.value.get_obj()?;
    let mut ids: Vec<(u64, bool)> = Vec::new();
    for (id, vals) in users.iter() {
        let Ok(id) = id.parse::<u64>() else { continue };
        let recent = vals.first().and_then(|v| v.get_obj()).and_then(|o| o.get("MostRecent")).and_then(|v| v.first()).and_then(|v| v.get_str()).is_some_and(|s| s == "1");
        ids.push((id, recent));
    }
    let pick = ids.iter().find(|(_, r)| *r).or(if ids.len() == 1 { ids.first() } else { None })?;
    u32::try_from(pick.0.checked_sub(STEAMID64_BASE)?).ok()
}

pub fn localconfig_path(steam_home: &Path, account: u32) -> PathBuf {
    steam_home.join("userdata").join(account.to_string()).join("config/localconfig.vdf")
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    /// A quoted string: its content span (without quotes) and value.
    Str(usize, usize, String),
    Open(usize),
    Close(usize),
}

fn tokens(text: &str) -> Result<Vec<Tok>, String> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'"' => {
                let start = i + 1;
                let mut j = start;
                let mut v = Vec::new();
                while j < b.len() && b[j] != b'"' {
                    if b[j] == b'\\' && j + 1 < b.len() {
                        v.push(match b[j + 1] {
                            b'n' => b'\n',
                            b't' => b'\t',
                            c => c,
                        });
                        j += 2;
                        continue;
                    }
                    v.push(b[j]);
                    j += 1;
                }
                if j >= b.len() {
                    return Err("unterminated string".into());
                }
                out.push(Tok::Str(start, j, String::from_utf8_lossy(&v).into_owned()));
                i = j + 1;
            }
            b'{' => {
                out.push(Tok::Open(i));
                i += 1;
            }
            b'}' => {
                out.push(Tok::Close(i));
                i += 1;
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    Ok(out)
}

fn escape(v: &str) -> String {
    v.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Where an app's object is: index of its `{` token and of its `}`.
fn find_object(toks: &[Tok], path: &[&str]) -> Option<(usize, usize)> {
    // Walk the tree, tracking the key path.
    let mut stack: Vec<String> = Vec::new();
    let mut opens: Vec<usize> = Vec::new();
    let mut pending: Option<String> = None;
    let mut i = 0;
    while i < toks.len() {
        match &toks[i] {
            Tok::Str(_, _, s) => {
                if let Some(k) = pending.take() {
                    // key + string value: a leaf; `s` was the value.
                    let _ = k;
                } else {
                    pending = Some(s.clone());
                }
            }
            Tok::Open(_) => {
                stack.push(pending.take().unwrap_or_default());
                opens.push(i);
                if stack.len() == path.len() && stack.iter().zip(path).all(|(a, b)| a.eq_ignore_ascii_case(b)) {
                    // Find the matching close.
                    let mut depth = 0usize;
                    for (j, t) in toks.iter().enumerate().skip(i) {
                        match t {
                            Tok::Open(_) => depth += 1,
                            Tok::Close(_) => {
                                depth -= 1;
                                if depth == 0 {
                                    return Some((i, j));
                                }
                            }
                            Tok::Str(..) => {}
                        }
                    }
                    return None;
                }
            }
            Tok::Close(_) => {
                stack.pop();
                opens.pop();
                pending = None;
            }
        }
        i += 1;
    }
    None
}

/// The app's current launch options ("" when none are set).
pub fn get(text: &str, appid: u32) -> Result<Option<String>, String> {
    let toks = tokens(text)?;
    let id = appid.to_string();
    let Some((open, close)) = find_object(&toks, &["UserLocalConfigStore", "Software", "Valve", "Steam", "apps", &id]) else { return Ok(None) };
    Ok(Some(direct_value(&toks, open, close, "LaunchOptions").map(|(_, _, v)| v).unwrap_or_default()))
}

/// A direct `"key" "value"` child of the object between `open` and `close`.
fn direct_value(toks: &[Tok], open: usize, close: usize, key: &str) -> Option<(usize, usize, String)> {
    let mut depth = 0usize;
    let mut i = open + 1;
    while i < close {
        match &toks[i] {
            Tok::Open(_) => depth += 1,
            Tok::Close(_) => depth -= 1,
            Tok::Str(_, _, k) if depth == 0 => {
                if let Some(Tok::Str(s, e, v)) = toks.get(i + 1) {
                    if k.eq_ignore_ascii_case(key) {
                        return Some((*s, *e, v.clone()));
                    }
                    i += 2;
                    continue;
                }
            }
            Tok::Str(..) => {}
        }
        i += 1;
    }
    None
}

/// Sets the app's launch options. Fails when the app has no entry yet
/// (Steam writes one the first time it starts the game).
pub fn set(text: &str, appid: u32, value: &str) -> Result<String, String> {
    let toks = tokens(text)?;
    let id = appid.to_string();
    let (open, close) = find_object(&toks, &["UserLocalConfigStore", "Software", "Valve", "Steam", "apps", &id]).ok_or_else(|| format!("Steam has no settings for app {appid} yet; start the game once through Steam"))?;
    let out = match direct_value(&toks, open, close, "LaunchOptions") {
        Some((s, e, _)) => format!("{}{}{}", &text[..s], escape(value), &text[e..]),
        None => {
            let Tok::Open(at) = toks[open] else { unreachable!() };
            // Indent like the app's other keys (the line of its `{` + 1 tab).
            let line_start = text[..at].rfind('\n').map_or(0, |n| n + 1);
            let indent: String = text[line_start..at].chars().take_while(|c| c.is_whitespace()).collect();
            format!("{}\n{indent}\t\"LaunchOptions\"\t\t\"{}\"{}", &text[..=at], escape(value), &text[at + 1..])
        }
    };
    keyvalues_parser::parse(&out).map(keyvalues_parser::Vdf::from).map_err(|e| format!("edited file does not parse: {e}"))?;
    Ok(out)
}

/// Launch options with `hook` run before the game: `PROTON_LOG=1 %command%`
/// becomes `PROTON_LOG=1 <hook> %command%`; empty becomes `<hook> %command%`.
/// Already hooked: unchanged.
pub fn with_hook(current: &str, hook: &str) -> String {
    if current.contains(hook) {
        return current.to_owned();
    }
    match current.find("%command%") {
        Some(i) => format!("{}{hook} {}", &current[..i], &current[i..]),
        None if current.trim().is_empty() => format!("{hook} %command%"),
        // Options without %command% are arguments for the game.
        None => format!("{hook} %command% {}", current.trim()),
    }
}

/// The options without the hook (to undo [`with_hook`]).
pub fn without_hook(current: &str, hook: &str) -> String {
    let out = current.replace(&format!("{hook} "), "").replace(hook, "");
    if out.trim() == "%command%" { String::new() } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LC: &str = "\"UserLocalConfigStore\"\n{\n\t\"Software\"\n\t{\n\t\t\"Valve\"\n\t\t{\n\t\t\t\"Steam\"\n\t\t\t{\n\t\t\t\t\"apps\"\n\t\t\t\t{\n\t\t\t\t\t\"489830\"\n\t\t\t\t\t{\n\t\t\t\t\t\t\"LastPlayed\"\t\t\"1795116669\"\n\t\t\t\t\t\t\"cloud\"\n\t\t\t\t\t\t{\n\t\t\t\t\t\t\t\"last_sync_state\"\t\t\"synchronized\"\n\t\t\t\t\t\t}\n\t\t\t\t\t}\n\t\t\t\t\t\"377160\"\n\t\t\t\t\t{\n\t\t\t\t\t\t\"LaunchOptions\"\t\t\"PROTON_LOG=1 %command%\"\n\t\t\t\t\t}\n\t\t\t\t}\n\t\t\t}\n\t\t}\n\t}\n}\n";

    #[test]
    fn reads_and_sets_launch_options_surgically() {
        assert_eq!(get(LC, 489830).unwrap(), Some(String::new()));
        assert_eq!(get(LC, 377160).unwrap(), Some("PROTON_LOG=1 %command%".into()));
        assert_eq!(get(LC, 1).unwrap(), None);
        let hook = "sh '/h/.local/share/hearth/steam-hook.sh' 489830";
        let out = set(LC, 489830, &with_hook("", hook)).unwrap();
        assert_eq!(get(&out, 489830).unwrap().unwrap(), format!("{hook} %command%"));
        // Only one line was added; everything else is untouched.
        assert_eq!(out.lines().count(), LC.lines().count() + 1);
        assert!(out.contains("\t\t\t\t\t{\n\t\t\t\t\t\t\"LaunchOptions\"\t\t\"sh '/h/.local/share/hearth/steam-hook.sh' 489830 %command%\"\n\t\t\t\t\t\t\"LastPlayed\""));
        // Existing options keep their place; replacing changes only the value.
        let fo = with_hook("PROTON_LOG=1 %command%", "HOOK");
        assert_eq!(fo, "PROTON_LOG=1 HOOK %command%");
        let out2 = set(LC, 377160, &fo).unwrap();
        assert_eq!(out2.len(), LC.len() + 5);
        assert_eq!(without_hook(&fo, "HOOK"), "PROTON_LOG=1 %command%");
        assert_eq!(without_hook("HOOK %command%", "HOOK"), "");
        assert_eq!(with_hook(&fo, "HOOK"), fo);
        assert!(set(LC, 1, "x").is_err());
        // Quotes are escaped.
        let q = set(LC, 489830, "A=\"b c\" %command%").unwrap();
        assert_eq!(get(&q, 489830).unwrap().unwrap(), "A=\"b c\" %command%");
    }

    #[test]
    fn account_from_loginusers() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(t.path().join("config")).unwrap();
        std::fs::write(t.path().join("config/loginusers.vdf"), "\"users\"\n{\n\t\"76561197960265829\"\n\t{\n\t\t\"AccountName\"\t\t\"x\"\n\t\t\"MostRecent\"\t\t\"1\"\n\t}\n}\n").unwrap();
        assert_eq!(account_id(t.path()), Some(101));
    }
}
