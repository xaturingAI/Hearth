//! One game's stats and achievements as Valve sent them, the changes the
//! game made since, and the text both sides of the link speak.
//!
//! Wire format: one block of lines, tab-separated fields, each field
//! escaped (`\\`, `\t`, `\n`, `\r`, other control bytes as `\xHH`), ending
//! with a line `end`:
//!
//! ```text
//! stats <eresult> <crc>
//! stat <id> int|float|avgrate|ach <name> <value u32>
//! ach <block stat id> <bit> <name> <unlock time> <hidden 0|1> <display name> <description>
//! end
//! ```
//!
//! (fields shown space-separated; on the wire they are separated by tabs)
//!
//! A float stat's value is the `f32` bits; an achievement is unlocked when
//! its bit is set in its block stat's value.

use std::ffi::{CStr, CString};

// ------------------------------------------------------------ wire text

pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '\t' => o.push_str("\\t"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            c if (c as u32) < 0x20 || c == '\u{7f}' => o.push_str(&format!("\\x{:02x}", c as u32)),
            c => o.push(c),
        }
    }
    o
}

pub fn unesc(s: &str) -> Option<String> {
    let mut o = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if (c as u32) < 0x20 || c == '\u{7f}' {
            return None;
        }
        if c != '\\' {
            o.push(c);
            continue;
        }
        match it.next()? {
            '\\' => o.push('\\'),
            't' => o.push('\t'),
            'n' => o.push('\n'),
            'r' => o.push('\r'),
            'x' => {
                let h: String = [it.next()?, it.next()?].iter().collect();
                let v = u8::from_str_radix(&h, 16).ok().filter(|v| *v < 0x20 || *v == 0x7f)?;
                o.push(v as char);
            }
            _ => return None,
        }
    }
    Some(o)
}

/// One line: escaped fields joined by tabs, ending in `\n`.
pub fn line(fields: &[&str]) -> String {
    let mut s = fields.iter().map(|f| esc(f)).collect::<Vec<_>>().join("\t");
    s.push('\n');
    s
}

/// A line's fields (without its `\n`), or `None` if any field is badly escaped.
pub fn fields(line: &str) -> Option<Vec<String>> {
    line.strip_suffix('\n').unwrap_or(line).split('\t').map(unesc).collect()
}

// ------------------------------------------------------------ table

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Int,
    Float,
    AvgRate,
    /// An achievement block.
    Block,
}

impl Kind {
    fn word(self) -> &'static str {
        match self {
            Kind::Int => "int",
            Kind::Float => "float",
            Kind::AvgRate => "avgrate",
            Kind::Block => "ach",
        }
    }
    fn from_word(w: &str) -> Option<Kind> {
        Some(match w {
            "int" => Kind::Int,
            "float" => Kind::Float,
            "avgrate" => Kind::AvgRate,
            "ach" => Kind::Block,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stat {
    pub id: u32,
    pub kind: Kind,
    pub name: CString,
    /// What the game sees now.
    pub value: u32,
    /// What Valve has.
    pub stored: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ach {
    pub stat: u32,
    pub bit: u8,
    pub name: CString,
    pub unlock_time: u32,
    pub hidden: bool,
    pub display: CString,
    pub desc: CString,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Table {
    pub crc: u32,
    pub stats: Vec<Stat>,
    pub achs: Vec<Ach>,
}

fn cs(s: &str) -> Option<CString> {
    CString::new(s).ok()
}

impl Table {
    /// The wire block for this table and Valve's result.
    pub fn encode(&self, eresult: i32) -> String {
        let t = |c: &CString| c.to_string_lossy().into_owned();
        let mut o = line(&["stats", &eresult.to_string(), &self.crc.to_string()]);
        for s in &self.stats {
            o.push_str(&line(&["stat", &s.id.to_string(), s.kind.word(), &t(&s.name), &s.stored.to_string()]));
        }
        for a in &self.achs {
            o.push_str(&line(&["ach", &a.stat.to_string(), &a.bit.to_string(), &t(&a.name), &a.unlock_time.to_string(), if a.hidden { "1" } else { "0" }, &t(&a.display), &t(&a.desc)]));
        }
        o.push_str("end\n");
        o
    }

    /// Reads a wire block: Valve's result and the table. Strict: unknown
    /// lines, bad numbers, duplicate stat ids or names, an achievement whose
    /// block is missing or not an achievement block, a bit outside 0..32, a
    /// duplicate bit or achievement name, or no `end` → `None`.
    pub fn decode(text: &str) -> Option<(i32, Table)> {
        let mut lines = text.lines();
        let head = fields(lines.next()?)?;
        let ["stats", eresult, crc] = head.iter().map(String::as_str).collect::<Vec<_>>()[..] else { return None };
        let mut t = Table { crc: crc.parse().ok()?, ..Table::default() };
        let eresult: i32 = eresult.parse().ok()?;
        let mut ended = false;
        for l in lines {
            if ended {
                return None;
            }
            if l == "end" {
                ended = true;
                continue;
            }
            let f = fields(l)?;
            match f.iter().map(String::as_str).collect::<Vec<_>>()[..] {
                ["stat", id, kind, name, value] => {
                    let id: u32 = id.parse().ok()?;
                    let name = cs(name)?;
                    if t.stats.iter().any(|s| s.id == id || (!name.is_empty() && s.name == name)) {
                        return None;
                    }
                    let value: u32 = value.parse().ok()?;
                    t.stats.push(Stat { id, kind: Kind::from_word(kind)?, name, value, stored: value });
                }
                ["ach", stat, bit, name, unlock, hidden, display, desc] => {
                    let stat: u32 = stat.parse().ok()?;
                    let bit: u8 = bit.parse().ok().filter(|b| *b < 32)?;
                    let name = cs(name).filter(|n| !n.is_empty())?;
                    if !t.stats.iter().any(|s| s.id == stat && s.kind == Kind::Block) || t.achs.iter().any(|a| (a.stat == stat && a.bit == bit) || a.name == name) {
                        return None;
                    }
                    let hidden = match hidden {
                        "1" => true,
                        "0" => false,
                        _ => return None,
                    };
                    t.achs.push(Ach { stat, bit, name, unlock_time: unlock.parse().ok()?, hidden, display: cs(display)?, desc: cs(desc)? });
                }
                _ => return None,
            }
        }
        ended.then_some((eresult, t))
    }

    fn stat_mut(&mut self, name: &CStr, kinds: &[Kind]) -> Option<&mut Stat> {
        self.stats.iter_mut().find(|s| s.name.as_c_str() == name && kinds.contains(&s.kind))
    }

    fn stat(&self, name: &CStr, kinds: &[Kind]) -> Option<&Stat> {
        self.stats.iter().find(|s| s.name.as_c_str() == name && kinds.contains(&s.kind))
    }

    pub fn get_int(&self, name: &CStr) -> Option<i32> {
        self.stat(name, &[Kind::Int]).map(|s| s.value as i32)
    }

    pub fn get_float(&self, name: &CStr) -> Option<f32> {
        self.stat(name, &[Kind::Float, Kind::AvgRate]).map(|s| f32::from_bits(s.value))
    }

    /// Sets an int stat (not a float or an achievement block).
    pub fn set_int(&mut self, name: &CStr, v: i32) -> bool {
        self.stat_mut(name, &[Kind::Int]).map(|s| s.value = v as u32).is_some()
    }

    /// Sets a float stat. Average-rate stats change only through
    /// `UpdateAvgRateStat`, which Hearth does not compute; refused.
    pub fn set_float(&mut self, name: &CStr, v: f32) -> bool {
        if !v.is_finite() {
            return false;
        }
        self.stat_mut(name, &[Kind::Float]).map(|s| s.value = v.to_bits()).is_some()
    }

    fn ach_index(&self, name: &CStr) -> Option<usize> {
        self.achs.iter().position(|a| a.name.as_c_str() == name)
    }

    fn block_value(&self, stat: u32) -> u32 {
        self.stats.iter().find(|s| s.id == stat).map_or(0, |s| s.value)
    }

    /// (unlocked, unlock time) as the game sees it now.
    pub fn achievement(&self, name: &CStr) -> Option<(bool, u32)> {
        let a = &self.achs[self.ach_index(name)?];
        let on = self.block_value(a.stat) & (1 << a.bit) != 0;
        Some((on, if on { a.unlock_time } else { 0 }))
    }

    /// Unlocks an achievement now (`now` = Unix seconds) until stored.
    pub fn set_achievement(&mut self, name: &CStr, now: u32) -> bool {
        let Some(i) = self.ach_index(name) else { return false };
        let (stat, bit) = (self.achs[i].stat, self.achs[i].bit);
        let Some(s) = self.stats.iter_mut().find(|s| s.id == stat) else { return false };
        if s.value & (1 << bit) == 0 {
            s.value |= 1 << bit;
            self.achs[i].unlock_time = now;
        }
        true
    }

    pub fn clear_achievement(&mut self, name: &CStr) -> bool {
        let Some(i) = self.ach_index(name) else { return false };
        let (stat, bit) = (self.achs[i].stat, self.achs[i].bit);
        let Some(s) = self.stats.iter_mut().find(|s| s.id == stat) else { return false };
        s.value &= !(1 << bit);
        self.achs[i].unlock_time = 0;
        true
    }

    /// Stats whose value differs from Valve's, as (id, value).
    pub fn changes(&self) -> Vec<(u32, u32)> {
        self.stats.iter().filter(|s| s.value != s.stored).map(|s| (s.id, s.value)).collect()
    }

    /// Achievements unlocked by the game and not yet stored at Valve.
    pub fn new_unlocks(&self) -> Vec<CString> {
        self.achs
            .iter()
            .filter(|a| self.stats.iter().find(|s| s.id == a.stat).is_some_and(|s| s.value & !s.stored & (1 << a.bit) != 0))
            .map(|a| a.name.clone())
            .collect()
    }

    /// After Valve stored `sent`: those values are Valve's now, except the
    /// `reverted` ones, which take the value Valve kept. New crc.
    pub fn stored(&mut self, sent: &[(u32, u32)], crc: u32, reverted: &[(u32, u32)]) {
        for (id, v) in sent {
            if let Some(s) = self.stats.iter_mut().find(|s| s.id == *id) {
                s.stored = *v;
            }
        }
        for (id, v) in reverted {
            if let Some(s) = self.stats.iter_mut().find(|s| s.id == *id) {
                s.stored = *v;
                s.value = *v;
            }
        }
        self.crc = crc;
    }

    /// Keeps the local unlock times of achievements the game unlocked in
    /// `old` and that are still unlocked here.
    pub fn carry_unlock_times(&mut self, old: &Table) {
        for a in &old.achs {
            if a.unlock_time == 0 || old.achievement(&a.name).is_none_or(|(on, _)| !on) {
                continue;
            }
            let on_here = self.achievement(&a.name).is_some_and(|(on, _)| on);
            if let Some(b) = self.achs.iter_mut().find(|b| b.name == a.name)
                && on_here
                && b.unlock_time == 0
            {
                b.unlock_time = a.unlock_time;
            }
        }
    }

    pub fn num_achievements(&self) -> u32 {
        self.achs.len() as u32
    }

    pub fn achievement_name(&self, i: u32) -> Option<&CStr> {
        self.achs.get(i as usize).map(|a| a.name.as_c_str())
    }

    /// `GetAchievementDisplayAttribute`: "name", "desc" or "hidden" ("0"/"1").
    pub fn display_attribute(&self, name: &CStr, key: &CStr) -> Option<&CStr> {
        let a = &self.achs[self.ach_index(name)?];
        match key.to_bytes() {
            b"name" => Some(&a.display),
            b"desc" => Some(&a.desc),
            b"hidden" => Some(if a.hidden { c"1" } else { c"0" }),
            _ => None,
        }
    }
}

/// The store request line: `store <crc> <id>:<value>...`.
pub fn store_line(crc: u32, changes: &[(u32, u32)]) -> String {
    let mut f = vec!["store".to_owned(), crc.to_string()];
    f.extend(changes.iter().map(|(i, v)| format!("{i}:{v}")));
    line(&f.iter().map(String::as_str).collect::<Vec<_>>())
}

/// Reads a store request line.
pub fn parse_store(l: &str) -> Option<(u32, Vec<(u32, u32)>)> {
    let f = fields(l)?;
    if f.first()? != "store" {
        return None;
    }
    let crc = f.get(1)?.parse().ok()?;
    let mut ch = Vec::new();
    for p in &f[2..] {
        let (i, v) = p.split_once(':')?;
        let i: u32 = i.parse().ok()?;
        if ch.iter().any(|(j, _)| *j == i) {
            return None;
        }
        ch.push((i, v.parse().ok()?));
    }
    Some((crc, ch))
}

/// Valve's store answer block: `stored <eresult> <crc>`, `reverted <id> <value>`…, `end`.
pub fn encode_stored(eresult: i32, crc: u32, reverted: &[(u32, u32)]) -> String {
    let mut o = line(&["stored", &eresult.to_string(), &crc.to_string()]);
    for (i, v) in reverted {
        o.push_str(&line(&["reverted", &i.to_string(), &v.to_string()]));
    }
    o.push_str("end\n");
    o
}

/// Valve's store answer: result, new crc, reverted (id, value) pairs.
pub type StoredAnswer = (i32, u32, Vec<(u32, u32)>);

pub fn decode_stored(text: &str) -> Option<StoredAnswer> {
    let mut lines = text.lines();
    let h = fields(lines.next()?)?;
    let ["stored", e, crc] = h.iter().map(String::as_str).collect::<Vec<_>>()[..] else { return None };
    let (e, crc) = (e.parse().ok()?, crc.parse().ok()?);
    let mut rev = Vec::new();
    let mut ended = false;
    for l in lines {
        if ended {
            return None;
        }
        if l == "end" {
            ended = true;
            continue;
        }
        let f = fields(l)?;
        let ["reverted", i, v] = f.iter().map(String::as_str).collect::<Vec<_>>()[..] else { return None };
        rev.push((i.parse().ok()?, v.parse().ok()?));
    }
    ended.then_some((e, crc, rev))
}

#[cfg(test)]
pub(crate) fn sample() -> Table {
    let c = |s: &str| CString::new(s).unwrap();
    Table {
        crc: 77,
        stats: vec![
            Stat { id: 1, kind: Kind::Int, name: c("DEATHS"), value: 5, stored: 5 },
            Stat { id: 2, kind: Kind::Float, name: c("PLAYTIME"), value: 1.5f32.to_bits(), stored: 1.5f32.to_bits() },
            Stat { id: 3, kind: Kind::Block, name: c(""), value: 0b001, stored: 0b001 },
            Stat { id: 4, kind: Kind::AvgRate, name: c("RATE"), value: 2.0f32.to_bits(), stored: 2.0f32.to_bits() },
        ],
        achs: vec![
            Ach { stat: 3, bit: 0, name: c("ACH_START"), unlock_time: 1_700_000_000, hidden: false, display: c("Start\tit"), desc: c("Begin\n") },
            Ach { stat: 3, bit: 2, name: c("ACH_END"), unlock_time: 0, hidden: true, display: c("End \\ fin"), desc: c("Finish \u{1}it") },
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// us-wire: every table and store answer reads back exactly; any broken
    /// block is refused whole.
    #[test]
    fn wire_round_trips_and_is_strict() {
        for s in ["", "a", "\\", "\t\n\r", "\u{1}\u{7f}x", "é ü", "\\x41", "-"] {
            assert_eq!(unesc(&esc(s)).as_deref(), Some(s), "{s:?}");
            assert!(!esc(s).chars().any(|c| (c as u32) < 0x20 || c == '\u{7f}'));
        }
        for bad in ["\\q", "\\", "\\x4", "\\x41", "\\xzz", "a\tb", "\u{1}"] {
            assert_eq!(unesc(bad), None, "{bad:?}");
        }
        let t = sample();
        let (e, back) = Table::decode(&t.encode(1)).unwrap();
        assert_eq!((e, &back), (1, &t));
        let good = t.encode(1);
        let bad = [
            good.replace("end\n", ""),
            format!("{good}stat\t9\tint\tX\t1\n"),
            good.replace("stat\t1\tint", "stat\t1\tnumber"),
            good.replace("stat\t2\tfloat", "stat\t1\tfloat"),
            good.replace("PLAYTIME", "DEATHS"),
            good.replace("ach\t3\t2", "ach\t3\t0"),
            good.replace("ach\t3\t2", "ach\t3\t32"),
            good.replace("ach\t3\t2", "ach\t1\t2"),
            good.replace("ach\t3\t2", "ach\t8\t2"),
            good.replace("ACH_END", "ACH_START"),
            good.replace("ACH_END", ""),
            good.replace("\t1\tEnd", "\t2\tEnd"),
            good.replace("stats\t1\t77", "stats\t1"),
            good.replace("stats\t1\t77", "stats\tx\t77"),
            good.replace("stat\t1\tint\tDEATHS\t5", "stat\t1\tint\tDEATHS\t-5"),
            good.replace("stat\t1\t", "bogus\t1\t"),
            "".into(),
        ];
        for b in &bad {
            assert_eq!(Table::decode(b), None, "{b:?}");
        }
        let st = encode_stored(1, 88, &[(1, 4), (3, 1)]);
        assert_eq!(decode_stored(&st), Some((1, 88, vec![(1, 4), (3, 1)])));
        assert_eq!(decode_stored(&st.replace("end\n", "")), None);
        assert_eq!(decode_stored(&st.replace("reverted\t1", "kept\t1")), None);
        assert_eq!(decode_stored(&format!("{st}x\n")), None);
        let sl = store_line(77, &[(1, 6), (3, 5)]);
        assert_eq!(parse_store(&sl), Some((77, vec![(1, 6), (3, 5)])));
        assert_eq!(parse_store(&store_line(77, &[])), Some((77, vec![])));
        for b in ["store\tx\n", "store\t1\t1:2\t1:3\n", "store\t1\t12\n", "stats\t1\n", "store\t1\t1:x\n"] {
            assert_eq!(parse_store(b), None, "{b:?}");
        }
    }

    /// us-semantics: gets read the game's current view; sets touch only
    /// their own kind; achievements are their block bit; changes list only
    /// what differs from Valve; a store makes the sent values Valve's and
    /// takes back what Valve reverted.
    #[test]
    fn table_semantics() {
        let mut t = sample();
        assert_eq!(t.get_int(c"DEATHS"), Some(5));
        assert_eq!(t.get_float(c"PLAYTIME"), Some(1.5));
        assert_eq!(t.get_float(c"RATE"), Some(2.0));
        assert_eq!((t.get_int(c"PLAYTIME"), t.get_float(c"DEATHS"), t.get_int(c"NOPE"), t.get_int(c"")), (None, None, None, None));
        assert!(!t.set_int(c"PLAYTIME", 3) && !t.set_float(c"DEATHS", 3.0) && !t.set_float(c"RATE", 3.0) && !t.set_int(c"", 3));
        assert!(!t.set_float(c"PLAYTIME", f32::NAN) && !t.set_float(c"PLAYTIME", f32::INFINITY));
        assert_eq!(t.changes(), vec![]);
        assert_eq!(t.achievement(c"ACH_START"), Some((true, 1_700_000_000)));
        assert_eq!(t.achievement(c"ACH_END"), Some((false, 0)));
        assert_eq!(t.achievement(c"NOPE"), None);
        assert!(t.set_int(c"DEATHS", -1));
        assert_eq!(t.get_int(c"DEATHS"), Some(-1));
        assert!(t.set_achievement(c"ACH_END", 1_800_000_000));
        assert!(t.set_achievement(c"ACH_START", 1_900_000_000));
        assert_eq!(t.achievement(c"ACH_START"), Some((true, 1_700_000_000)), "already unlocked keeps its time");
        assert_eq!(t.achievement(c"ACH_END"), Some((true, 1_800_000_000)));
        assert!(!t.set_achievement(c"NOPE", 1) && !t.clear_achievement(c"NOPE"));
        assert_eq!(t.new_unlocks(), vec![CString::new("ACH_END").unwrap()]);
        let ch = t.changes();
        assert_eq!(ch, vec![(1, u32::MAX), (3, 0b101)]);
        t.stored(&ch, 99, &[]);
        assert_eq!((t.crc, t.changes(), t.new_unlocks()), (99, vec![], vec![]));
        assert!(t.set_int(c"DEATHS", 10) && t.set_float(c"PLAYTIME", 2.5));
        let ch = t.changes();
        t.stored(&ch, 100, &[(1, 7)]);
        assert_eq!(t.get_int(c"DEATHS"), Some(7));
        assert_eq!(t.get_float(c"PLAYTIME"), Some(2.5));
        assert_eq!(t.changes(), vec![]);
        assert!(t.clear_achievement(c"ACH_END"));
        assert_eq!(t.achievement(c"ACH_END"), Some((false, 0)));
        assert_eq!(t.changes(), vec![(3, 0b001)]);
        assert_eq!(t.num_achievements(), 2);
        assert_eq!((t.achievement_name(0), t.achievement_name(1), t.achievement_name(2)), (Some(c"ACH_START"), Some(c"ACH_END"), None));
        assert_eq!(t.display_attribute(c"ACH_END", c"name"), Some(c"End \\ fin"));
        assert_eq!(t.display_attribute(c"ACH_END", c"desc"), Some(c"Finish \u{1}it"));
        assert_eq!(t.display_attribute(c"ACH_END", c"hidden"), Some(c"1"));
        assert_eq!(t.display_attribute(c"ACH_START", c"hidden"), Some(c"0"));
        assert_eq!((t.display_attribute(c"ACH_END", c"icon"), t.display_attribute(c"NOPE", c"name")), (None, None));
    }
}
