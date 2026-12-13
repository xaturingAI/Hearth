//! A game's stats and achievements for the signed-in account, from Valve.
//!
//! `CMsgClientGetUserStats` (818) → `CMsgClientGetUserStatsResponse` (819)
//! carries the schema (binary KeyValues), every stat's value (`u32`; float
//! stats are the `f32` bits) and, per achievement block, the unlock time of
//! each bit. `CMsgClientStoreUserStats2` (5466) → `CMsgClientStoreUserStatsResponse`
//! (821) stores changed values. Achievements are bits of their block stat
//! (type 4 or 5): bit set = unlocked.
//!
//! Schema shape (Valve's `UserGameStatsSchema_<appid>.bin`):
//!
//! ```text
//! "<appid>" { "stats" { "<id>" { "type" "1" "name" "KILLS" ... }
//!                       "<id>" { "type" "4" "bits" { "<n>" { "name" "ACH_WIN"
//!                                "bit" "<n>" "display" { "name" {"english" ".."}
//!                                "desc" {"english" ".."} "hidden" "0" } } } } } }
//! ```

use crate::Result;
use std::collections::BTreeMap;
use steam_vent::{Connection, ConnectionTrait};
use steam_vent_proto_steam::steammessages_clientserver_userstats::{
    CMsgClientGetUserStats, CMsgClientGetUserStatsResponse, CMsgClientStoreUserStats2, CMsgClientStoreUserStatsResponse,
    cmsg_client_store_user_stats2,
};

// ------------------------------------------------------------ KeyValues

/// A binary KeyValues value.
#[derive(Debug, Clone, PartialEq)]
pub enum Kv {
    Obj(Vec<(String, Kv)>),
    Str(String),
    Int(i64),
    Float(f32),
}

impl Kv {
    pub fn get(&self, key: &str) -> Option<&Kv> {
        match self {
            Kv::Obj(items) => items.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn items(&self) -> &[(String, Kv)] {
        match self {
            Kv::Obj(items) => items,
            _ => &[],
        }
    }

    /// A number written as a number or as a decimal string.
    pub fn int(&self) -> Option<i64> {
        match self {
            Kv::Int(i) => Some(*i),
            Kv::Str(s) => s.trim().parse().ok(),
            _ => None,
        }
    }

    /// Text: a string, or a localized object (`language`, then `english`,
    /// then the first entry that is not `token`).
    pub fn text(&self, language: &str) -> Option<String> {
        match self {
            Kv::Str(s) => Some(s.clone()),
            Kv::Int(i) => Some(i.to_string()),
            Kv::Obj(items) => self
                .get(language)
                .or_else(|| self.get("english"))
                .or_else(|| items.iter().find(|(k, _)| !k.eq_ignore_ascii_case("token")).map(|(_, v)| v))
                .and_then(|v| v.text(language)),
            Kv::Float(_) => None,
        }
    }
}

/// Deepest nesting accepted (Valve's schemas use about five levels).
const MAX_DEPTH: usize = 32;

/// Parses binary KeyValues: one root entry (type byte, name, value).
/// Types: 0 object, 1 string, 2 int32, 3 float32, 4 pointer (int32),
/// 5 wide string (refused), 6 colour (int32), 7 uint64, 8/11 end,
/// 10 int64. Anything else, a cut-off buffer or too deep nesting → `None`.
pub fn parse_kv(buf: &[u8]) -> Option<(String, Kv)> {
    let mut pos = 0;
    let t = *buf.first()?;
    pos += 1;
    let name = cstr(buf, &mut pos)?;
    let v = value(buf, &mut pos, t, 0)?;
    Some((name, v))
}

fn cstr(buf: &[u8], pos: &mut usize) -> Option<String> {
    let rest = buf.get(*pos..)?;
    let end = rest.iter().position(|b| *b == 0)?;
    let s = String::from_utf8_lossy(&rest[..end]).into_owned();
    *pos += end + 1;
    Some(s)
}

fn take<const N: usize>(buf: &[u8], pos: &mut usize) -> Option<[u8; N]> {
    let b: [u8; N] = buf.get(*pos..*pos + N)?.try_into().ok()?;
    *pos += N;
    Some(b)
}

fn value(buf: &[u8], pos: &mut usize, t: u8, depth: usize) -> Option<Kv> {
    Some(match t {
        0 => {
            if depth >= MAX_DEPTH {
                return None;
            }
            let mut items = Vec::new();
            loop {
                let t = *buf.get(*pos)?;
                *pos += 1;
                if t == 8 || t == 11 {
                    break Kv::Obj(items);
                }
                let k = cstr(buf, pos)?;
                items.push((k, value(buf, pos, t, depth + 1)?));
            }
        }
        1 => Kv::Str(cstr(buf, pos)?),
        2 | 4 | 6 => Kv::Int(i32::from_le_bytes(take::<4>(buf, pos)?) as i64),
        3 => Kv::Float(f32::from_le_bytes(take::<4>(buf, pos)?)),
        7 => Kv::Int(i64::try_from(u64::from_le_bytes(take::<8>(buf, pos)?)).ok()?),
        10 => Kv::Int(i64::from_le_bytes(take::<8>(buf, pos)?)),
        _ => return None,
    })
}

// ------------------------------------------------------------ Schema

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatKind {
    Int,
    Float,
    AvgRate,
    /// An achievement block: each bit is one achievement.
    Achievements,
    GroupAchievements,
}

impl StatKind {
    fn from_kv(v: &Kv) -> Option<StatKind> {
        if let Some(n) = v.int() {
            return match n {
                1 => Some(StatKind::Int),
                2 => Some(StatKind::Float),
                3 => Some(StatKind::AvgRate),
                4 => Some(StatKind::Achievements),
                5 => Some(StatKind::GroupAchievements),
                _ => None,
            };
        }
        match v.text("english")?.to_ascii_lowercase().as_str() {
            "int" => Some(StatKind::Int),
            "float" => Some(StatKind::Float),
            "avgrate" => Some(StatKind::AvgRate),
            "achievements" | "bits" => Some(StatKind::Achievements),
            "groupachievements" => Some(StatKind::GroupAchievements),
            _ => None,
        }
    }

    pub fn is_block(self) -> bool {
        matches!(self, StatKind::Achievements | StatKind::GroupAchievements)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AchDef {
    pub bit: u8,
    pub name: String,
    pub display_name: String,
    pub desc: String,
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatDef {
    pub id: u32,
    pub kind: StatKind,
    pub name: String,
    /// Achievement blocks only, in bit order.
    pub bits: Vec<AchDef>,
}

/// The stats in a schema, by id. Entries with an unknown type, a bad id or
/// no name are left out (a game cannot use what it cannot name); an
/// achievement bit outside 0..32 or a duplicate bit is left out.
pub fn parse_schema(buf: &[u8], language: &str) -> Option<Vec<StatDef>> {
    let (_, root) = parse_kv(buf)?;
    let mut out: Vec<StatDef> = Vec::new();
    for (id, s) in root.get("stats")?.items() {
        let Ok(id) = id.parse::<u32>() else { continue };
        let Some(kind) = s.get("type").and_then(StatKind::from_kv).or_else(|| s.get("type_int").and_then(StatKind::from_kv)) else { continue };
        let name = s.get("name").and_then(|n| n.text(language)).unwrap_or_default();
        let mut bits: Vec<AchDef> = Vec::new();
        if kind.is_block() {
            for (key, b) in s.get("bits").map(Kv::items).unwrap_or_default() {
                let bit = b.get("bit").and_then(Kv::int).or_else(|| key.parse().ok());
                let Some(bit) = bit.and_then(|n| u8::try_from(n).ok()).filter(|n| *n < 32) else { continue };
                let Some(aname) = b.get("name").and_then(|n| n.text(language)).filter(|n| !n.is_empty()) else { continue };
                if bits.iter().any(|a| a.bit == bit || a.name == aname) {
                    continue;
                }
                let display = b.get("display");
                let field = |k: &str| display.and_then(|d| d.get(k)).and_then(|v| v.text(language)).unwrap_or_default();
                let hidden = display.and_then(|d| d.get("hidden")).and_then(Kv::int).unwrap_or(0) != 0;
                bits.push(AchDef { bit, name: aname, display_name: field("name"), desc: field("desc"), hidden });
            }
            bits.sort_by_key(|a| a.bit);
        } else if name.is_empty() {
            continue;
        }
        if out.iter().any(|d| d.id == id) {
            continue;
        }
        out.push(StatDef { id, kind, name, bits });
    }
    out.sort_by_key(|d| d.id);
    Some(out)
}

// ------------------------------------------------------------ Valve

/// What Valve answered for one game.
#[derive(Debug, Clone, PartialEq)]
pub struct UserStats {
    /// Valve's `EResult` (1 = OK).
    pub eresult: i32,
    /// Valve's checksum of the stored values; a store must send it back.
    pub crc: u32,
    pub defs: Vec<StatDef>,
    /// Stored values by stat id (stats never set are 0, as in Steam).
    pub values: BTreeMap<u32, u32>,
    /// Unlock time (Unix seconds, 0 = locked) by (block stat id, bit).
    pub unlock_times: BTreeMap<(u32, u8), u32>,
}

/// Valve's game id for an app (`CGameID`, type app: just the app id).
pub fn game_id(appid: u32) -> u64 {
    u64::from(appid)
}

/// Builds the request Steam's client sends: own account, schema wanted.
pub fn get_request(appid: u32, steam_id: u64) -> CMsgClientGetUserStats {
    let mut req = CMsgClientGetUserStats::new();
    req.set_game_id(game_id(appid));
    req.set_crc_stats(0);
    req.set_schema_local_version(-1);
    req.set_steam_id_for_user(steam_id);
    req
}

/// Reads Valve's answer. An answer for another game, or with a schema that
/// does not parse, is refused (`None`).
pub fn from_response(appid: u32, resp: &CMsgClientGetUserStatsResponse, language: &str) -> Option<UserStats> {
    if resp.game_id() != game_id(appid) {
        return None;
    }
    if resp.eresult() != 1 {
        return Some(UserStats {
            eresult: resp.eresult(),
            crc: 0,
            defs: Vec::new(),
            values: BTreeMap::new(),
            unlock_times: BTreeMap::new(),
        });
    }
    let defs = match resp.schema.as_deref() {
        Some(s) if !s.is_empty() => parse_schema(s, language)?,
        _ => Vec::new(),
    };
    let values = resp.stats.iter().map(|s| (s.stat_id(), s.stat_value())).collect();
    let mut unlock_times = BTreeMap::new();
    for b in &resp.achievement_blocks {
        for (bit, t) in b.unlock_time.iter().enumerate().take(32) {
            if *t != 0 {
                unlock_times.insert((b.achievement_id(), bit as u8), *t);
            }
        }
    }
    Some(UserStats { eresult: 1, crc: resp.crc_stats(), defs, values, unlock_times })
}

pub async fn get_user_stats(conn: &Connection, appid: u32, steam_id: u64, language: &str) -> Result<UserStats> {
    let resp: CMsgClientGetUserStatsResponse = conn.job(get_request(appid, steam_id)).await?;
    from_response(appid, &resp, language).ok_or_else(|| crate::SteamError::Content(format!("Steam's stats answer for app {appid} could not be read")))
}

/// Valve's answer to a store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    pub eresult: i32,
    pub crc: u32,
    /// Stats Valve refused, with the value it kept.
    pub reverted: Vec<(u32, u32)>,
}

/// Builds the store Steam's client sends: own account only, changed stats.
pub fn store_request(appid: u32, steam_id: u64, crc: u32, changes: &[(u32, u32)]) -> CMsgClientStoreUserStats2 {
    let mut req = CMsgClientStoreUserStats2::new();
    req.set_game_id(game_id(appid));
    req.set_settor_steam_id(steam_id);
    req.set_settee_steam_id(steam_id);
    req.set_crc_stats(crc);
    req.set_explicit_reset(false);
    for (id, v) in changes {
        let mut s = cmsg_client_store_user_stats2::Stats::new();
        s.set_stat_id(*id);
        s.set_stat_value(*v);
        req.stats.push(s);
    }
    req
}

pub async fn store_user_stats(conn: &Connection, appid: u32, steam_id: u64, crc: u32, changes: &[(u32, u32)]) -> Result<Stored> {
    let resp: CMsgClientStoreUserStatsResponse = conn.job(store_request(appid, steam_id, crc, changes)).await?;
    if resp.game_id() != game_id(appid) {
        return Err(crate::SteamError::Content(format!("Steam answered a stats store for another game ({})", resp.game_id())));
    }
    Ok(Stored {
        eresult: resp.eresult(),
        crc: resp.crc_stats(),
        reverted: resp.stats_failed_validation.iter().map(|f| (f.stat_id(), f.reverted_stat_value())).collect(),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Builds binary KeyValues for tests.
    pub fn obj(name: &str, items: &[Vec<u8>]) -> Vec<u8> {
        let mut b = vec![0u8];
        b.extend(name.as_bytes());
        b.push(0);
        for i in items {
            b.extend(i);
        }
        b.push(8);
        b
    }
    pub fn s(name: &str, v: &str) -> Vec<u8> {
        let mut b = vec![1u8];
        b.extend(name.as_bytes());
        b.push(0);
        b.extend(v.as_bytes());
        b.push(0);
        b
    }
    pub fn i(name: &str, v: i32) -> Vec<u8> {
        let mut b = vec![2u8];
        b.extend(name.as_bytes());
        b.push(0);
        b.extend(v.to_le_bytes());
        b
    }

    pub fn ach(bit: &str, name: &str, en: &str, desc: &str, hidden: &str) -> Vec<u8> {
        obj(bit, &[s("name", name), i("bit", bit.parse().unwrap()), obj("display", &[obj("name", &[s("english", en), s("french", &format!("fr {en}")), s("token", "#T")]), obj("desc", &[s("english", desc)]), s("hidden", hidden)])])
    }

    pub fn sample_schema() -> Vec<u8> {
        obj(
            "2386250",
            &[
                s("gamename", "It gets so lonely here"),
                obj(
                    "stats",
                    &[
                        obj("1", &[s("type", "1"), s("name", "DEATHS")]),
                        obj("2", &[i("type", 2), s("name", "PLAYTIME")]),
                        obj("3", &[s("type", "4"), s("id", "3"), obj("bits", &[ach("0", "ACH_START", "Start", "Begin", "0"), ach("2", "ACH_END", "End", "Finish it", "1")])]),
                        obj("4", &[s("type", "9"), s("name", "WEIRD")]),
                        obj("x", &[s("type", "1"), s("name", "BADID")]),
                        obj("5", &[s("type", "1")]),
                    ],
                ),
            ],
        )
    }

    /// st-kv: the schema parser reads every Valve field it needs, picks the
    /// language, skips entries it cannot use and refuses broken buffers.
    #[test]
    fn schema_parses_and_skips_unusable_entries() {
        let defs = parse_schema(&sample_schema(), "french").unwrap();
        assert_eq!(defs.iter().map(|d| d.id).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!((defs[0].kind, defs[0].name.as_str()), (StatKind::Int, "DEATHS"));
        assert_eq!((defs[1].kind, defs[1].name.as_str()), (StatKind::Float, "PLAYTIME"));
        assert_eq!(defs[2].kind, StatKind::Achievements);
        let b = &defs[2].bits;
        assert_eq!(b.len(), 2);
        assert_eq!((b[0].bit, b[0].name.as_str(), b[0].display_name.as_str(), b[0].desc.as_str(), b[0].hidden), (0, "ACH_START", "fr Start", "Begin", false));
        assert_eq!((b[1].bit, b[1].name.as_str(), b[1].hidden), (2, "ACH_END", true));
        let en = parse_schema(&sample_schema(), "german").unwrap();
        assert_eq!(en[2].bits[0].display_name, "Start");
        // Broken buffers: cut anywhere, unknown type byte, too deep.
        let full = sample_schema();
        for cut in 0..full.len() {
            assert!(parse_kv(&full[..cut]).is_none(), "cut at {cut}");
        }
        assert!(parse_kv(&[9, b'a', 0]).is_none());
        // Signed int32, uint64 and int64 values; an object closed by the
        // alternate end byte (11).
        assert_eq!(parse_kv(&i("n", -5)), Some(("n".into(), Kv::Int(-5))));
        let mut alt = obj("o", &[s("k", "v")]);
        *alt.last_mut().unwrap() = 11;
        assert_eq!(parse_kv(&alt), Some(("o".into(), Kv::Obj(vec![("k".into(), Kv::Str("v".into()))]))));
        let mut u = vec![7u8, b'u', 0];
        u.extend(7u64.to_le_bytes());
        assert_eq!(parse_kv(&u), Some(("u".into(), Kv::Int(7))));
        let mut big = vec![7u8, b'u', 0];
        big.extend(u64::MAX.to_le_bytes());
        assert_eq!(parse_kv(&big), None, "uint64 beyond int64");
        let mut l = vec![10u8, b'l', 0];
        l.extend((-9i64).to_le_bytes());
        assert_eq!(parse_kv(&l), Some(("l".into(), Kv::Int(-9))));
        let mut deep = Vec::new();
        for _ in 0..(MAX_DEPTH + 2) {
            deep.extend([0u8, b'a', 0]);
        }
        deep.extend(std::iter::repeat_n(8u8, MAX_DEPTH + 2));
        assert!(parse_kv(&deep).is_none());
    }

    /// st-bits: bits outside 0..32, duplicate bits or names, and bits with
    /// no name are left out.
    #[test]
    fn bad_achievement_bits_are_left_out() {
        let schema = obj(
            "1",
            &[obj(
                "stats",
                &[obj(
                    "7",
                    &[s("type", "4"), obj("bits", &[ach("0", "A", "a", "", "0"), ach("32", "B", "b", "", "0"), ach("0", "C", "c", "", "0"), ach("1", "A", "a2", "", "0"), obj("3", &[i("bit", 3)]), ach("31", "Z", "z", "", "0")])],
                )],
            )],
        );
        let defs = parse_schema(&schema, "english").unwrap();
        assert_eq!(defs[0].bits.iter().map(|a| (a.bit, a.name.as_str())).collect::<Vec<_>>(), [(0, "A"), (31, "Z")]);
    }

    /// st-response: values, unlock times and crc come from Valve's answer
    /// for this game only; a failed answer carries Valve's result and no data.
    #[test]
    fn response_is_read_for_this_game_only() {
        use steam_vent_proto_steam::steammessages_clientserver_userstats::cmsg_client_get_user_stats_response::{Achievement_Blocks, Stats};
        let mut r = CMsgClientGetUserStatsResponse::new();
        r.set_game_id(2386250);
        r.set_eresult(1);
        r.set_crc_stats(0xdead_beef);
        r.set_schema(sample_schema());
        let mut st = Stats::new();
        st.set_stat_id(1);
        st.set_stat_value(7);
        r.stats.push(st);
        let mut st = Stats::new();
        st.set_stat_id(3);
        st.set_stat_value(0b1);
        r.stats.push(st);
        let mut b = Achievement_Blocks::new();
        b.set_achievement_id(3);
        b.unlock_time = vec![1_700_000_000, 0, 0];
        r.achievement_blocks.push(b);
        let u = from_response(2386250, &r, "english").unwrap();
        assert_eq!((u.eresult, u.crc), (1, 0xdead_beef));
        assert_eq!(u.values, BTreeMap::from([(1, 7), (3, 1)]));
        assert_eq!(u.unlock_times, BTreeMap::from([((3, 0), 1_700_000_000)]));
        assert_eq!(u.defs.len(), 3);
        assert!(from_response(1, &r, "english").is_none());
        r.set_schema(vec![0, b'x']);
        assert!(from_response(2386250, &r, "english").is_none());
        r.set_eresult(2);
        let f = from_response(2386250, &r, "english").unwrap();
        assert_eq!((f.eresult, f.crc, f.defs.len(), f.values.len()), (2, 0, 0, 0));
    }

    /// st-requests: requests name the launched app and the own account only.
    #[test]
    fn requests_are_for_own_account_and_this_app() {
        let g = get_request(2386250, 76561198000000001);
        assert_eq!((g.game_id(), g.steam_id_for_user(), g.schema_local_version(), g.crc_stats()), (2386250, 76561198000000001, -1, 0));
        let s = store_request(2386250, 76561198000000001, 99, &[(1, 8), (3, 0b101)]);
        assert_eq!((s.game_id(), s.settor_steam_id(), s.settee_steam_id(), s.crc_stats(), s.explicit_reset()), (2386250, 76561198000000001, 76561198000000001, 99, false));
        assert_eq!(s.stats.iter().map(|x| (x.stat_id(), x.stat_value())).collect::<Vec<_>>(), [(1, 8), (3, 0b101)]);
    }
}
