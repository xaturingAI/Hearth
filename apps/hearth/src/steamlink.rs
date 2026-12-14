//! Hearth's side of the live link to its steamclient inside a game.
//!
//! While a game runs on Hearth's client, the launching Hearth keeps the
//! account's one Steam connection and answers the game's client on a Unix
//! socket (see `hearth_steamclient::link`): `hello`, `stats`, `store`.
//! Only this game, only the signed-in account, only a peer of the same
//! user. Valve is told the account is playing the game while the link
//! lives (`CMsgClientGamesPlayed`).

use hearth_steamclient::userstats::{self, Ach, Kind, Stat, Table};
use std::ffi::CString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use steam_vent::Connection;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

/// Longest request line read.
const MAX_REQUEST: u64 = 64 * 1024;

/// What the link needs to answer for one game.
#[derive(Clone)]
pub struct Game {
    pub appid: u32,
    pub steam_id: u64,
    pub language: String,
    /// Valve's signed ownership ticket from this launch's check: the last
    /// part of every auth session ticket.
    pub app_ticket: Option<Vec<u8>>,
}

/// Where answers come from: Valve through the connection, or (tests) a
/// stand-in with the same shape.
pub trait Valve: Send + Sync + 'static {
    fn online(&self) -> bool;
    fn stats(&self, g: &Game) -> impl std::future::Future<Output = Option<hearth_steam::stats::UserStats>> + Send;
    fn store(&self, g: &Game, crc: u32, changes: &[(u32, u32)]) -> impl std::future::Future<Output = Option<hearth_steam::stats::Stored>> + Send;
    /// A new auth session ticket registered with Valve: (ticket, CRC, Valve
    /// listed it). With `web`, a web API ticket for that identity.
    fn auth_ticket(&self, g: &Game, ownership: &[u8], web: Option<&str>) -> impl std::future::Future<Output = Option<(Vec<u8>, u32, bool)>> + Send;
    fn cancel_ticket(&self, g: &Game, crc: u32) -> impl std::future::Future<Output = bool> + Send;
    /// Valve's encrypted app ticket for this game: (result, ticket).
    fn encrypted_ticket(&self, g: &Game, userdata: &[u8]) -> impl std::future::Future<Output = Option<(i32, Vec<u8>)>> + Send;
}

/// Valve through the account's connection. `online` is what the last
/// check said: Valve answered an ownership-ticket request for this game
/// within 10 s (checked when the link starts and every 30 s after).
pub struct Live {
    conn: Connection,
    online: Arc<std::sync::atomic::AtomicBool>,
    _probe: tokio::task::JoinHandle<()>,
    auth: tokio::sync::Mutex<hearth_steam::authticket::AuthTickets>,
}

impl Live {
    /// Starts the periodic check; `online` starts true (Valve just
    /// confirmed ownership on this connection).
    pub fn new(conn: Connection, appid: u32) -> Live {
        use std::sync::atomic::{AtomicBool, Ordering};
        let online = Arc::new(AtomicBool::new(true));
        let (c, o) = (conn.clone(), online.clone());
        let probe = tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                let ok = matches!(tokio::time::timeout(std::time::Duration::from_secs(10), hearth_steam::library::owns_now(&c, appid)).await, Ok(Ok(_)));
                if o.swap(ok, Ordering::Relaxed) != ok {
                    tracing::info!(appid, online = ok, "Steam connection for the running game");
                }
            }
        });
        // When a game's server checks one of our tickets, Valve says how
        // it went (logged: the evidence a ticket worked).
        hearth_steam::authticket::log_auth_results(conn.clone(), appid);
        Live { auth: tokio::sync::Mutex::new(hearth_steam::authticket::AuthTickets::new(conn.clone())), conn, online, _probe: probe }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self._probe.abort();
    }
}

impl Valve for Live {
    async fn auth_ticket(&self, g: &Game, ownership: &[u8], web: Option<&str>) -> Option<(Vec<u8>, u32, bool)> {
        let mut a = self.auth.lock().await;
        let made = match web {
            Some(identity) => a.create_web(g.appid, ownership, identity).await,
            None => a.create(g.appid, ownership).await,
        };
        match made {
            Ok((b, listed)) => {
                tracing::info!(appid = g.appid, listed, web = web.is_some(), tokens_left = a.tokens_left(), "auth ticket registered with Steam");
                Some((b.ticket.clone(), b.crc(), listed))
            }
            Err(e) => {
                tracing::warn!(appid = g.appid, "auth session ticket: {e}");
                None
            }
        }
    }
    async fn cancel_ticket(&self, g: &Game, crc: u32) -> bool {
        self.auth.lock().await.cancel(g.appid, crc).await.unwrap_or(false)
    }
    async fn encrypted_ticket(&self, g: &Game, userdata: &[u8]) -> Option<(i32, Vec<u8>)> {
        hearth_steam::authticket::encrypted_app_ticket(&self.conn, g.appid, userdata).await.map_err(|e| tracing::warn!(appid = g.appid, "encrypted app ticket: {e}")).ok()
    }
    fn online(&self) -> bool {
        self.online.load(std::sync::atomic::Ordering::Relaxed)
    }
    async fn stats(&self, g: &Game) -> Option<hearth_steam::stats::UserStats> {
        hearth_steam::stats::get_user_stats(&self.conn, g.appid, g.steam_id, &g.language).await.map_err(|e| tracing::warn!(appid = g.appid, "stats from Steam: {e}")).ok()
    }
    async fn store(&self, g: &Game, crc: u32, changes: &[(u32, u32)]) -> Option<hearth_steam::stats::Stored> {
        hearth_steam::stats::store_user_stats(&self.conn, g.appid, g.steam_id, crc, changes).await.map_err(|e| tracing::warn!(appid = g.appid, "storing stats at Steam: {e}")).ok()
    }
}

/// Valve's answer as the table the game's client reads. Entries a game
/// could not tell apart (a repeated stat or achievement name) keep the
/// first one.
pub fn table_from(u: &hearth_steam::stats::UserStats) -> Table {
    use hearth_steam::stats::StatKind as K;
    let mut t = Table { crc: u.crc, ..Table::default() };
    for d in &u.defs {
        let Ok(name) = CString::new(d.name.as_str()) else { continue };
        if !name.is_empty() && t.stats.iter().any(|s| s.name == name) {
            continue;
        }
        let kind = match d.kind {
            K::Int => Kind::Int,
            K::Float => Kind::Float,
            K::AvgRate => Kind::AvgRate,
            K::Achievements | K::GroupAchievements => Kind::Block,
        };
        let value = u.values.get(&d.id).copied().unwrap_or(0);
        t.stats.push(Stat { id: d.id, kind, name, value, stored: value });
        for a in &d.bits {
            let (Ok(n), Ok(display), Ok(desc)) = (CString::new(a.name.as_str()), CString::new(a.display_name.as_str()), CString::new(a.desc.as_str())) else { continue };
            if t.achs.iter().any(|x| x.name == n) {
                continue;
            }
            let unlocked = value & (1 << a.bit) != 0;
            let unlock_time = if unlocked { u.unlock_times.get(&(d.id, a.bit)).copied().unwrap_or(0) } else { 0 };
            t.achs.push(Ach { stat: d.id, bit: a.bit, name: n, unlock_time, hidden: a.hidden, display, desc });
        }
    }
    t
}

/// The answer to one request line.
pub async fn answer(valve: &impl Valve, g: &Game, line: &str) -> String {
    let req = line.strip_suffix('\n').unwrap_or(line);
    if req == "hello" {
        return format!("hello\t{}\nend\n", u8::from(valve.online()));
    }
    if req == "stats" {
        return match valve.stats(g).await {
            Some(u) if u.eresult == 1 => table_from(&u).encode(1),
            Some(u) => Table::default().encode(u.eresult),
            None => Table::default().encode(3),
        };
    }
    if req == "authticket" {
        // No ownership ticket from Valve this launch: no auth ticket.
        let Some(own) = g.app_ticket.as_deref() else { return "authticket\tfail\nend\n".into() };
        return match valve.auth_ticket(g, own, None).await {
            Some((t, crc, listed)) => format!("authticket\t{}\t{crc}\t{}\nend\n", hex(&t), u8::from(listed)),
            None => "authticket\tfail\nend\n".into(),
        };
    }
    if let Some(hexid) = req.strip_prefix("webticket\t") {
        // The identity the game's web service checks, hex so any text fits
        // one line.
        let Some(identity) = unhex(hexid).filter(|i| i.len() <= 1024).and_then(|i| String::from_utf8(i).ok()) else { return "error\tbad identity\nend\n".into() };
        let Some(own) = g.app_ticket.as_deref() else { return "webticket\tfail\nend\n".into() };
        return match valve.auth_ticket(g, own, Some(&identity)).await {
            Some((t, crc, listed)) => format!("webticket\t{}\t{crc}\t{}\nend\n", hex(&t), u8::from(listed)),
            None => "webticket\tfail\nend\n".into(),
        };
    }
    if let Some(hexdata) = req.strip_prefix("encticket\t") {
        let Some(userdata) = unhex(hexdata).filter(|u| u.len() <= hearth_steam::authticket::MAX_USERDATA) else { return "error\tbad user data\nend\n".into() };
        return match valve.encrypted_ticket(g, &userdata).await {
            Some((e, t)) => format!("encticket\t{e}\t{}\nend\n", hex(&t)),
            None => "encticket\t3\t\nend\n".into(),
        };
    }
    if let Some(crc) = req.strip_prefix("cancelticket\t").and_then(|c| c.parse::<u32>().ok()) {
        return format!("cancelled\t{}\nend\n", u8::from(valve.cancel_ticket(g, crc).await));
    }
    if let Some((crc, changes)) = userstats::parse_store(line) {
        return match valve.store(g, crc, &changes).await {
            Some(s) => userstats::encode_stored(s.eresult, s.crc, &s.reverted),
            None => userstats::encode_stored(3, crc, &[]),
        };
    }
    "error\tunknown request\nend\n".into()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// A peer may talk to the link only if it runs as this user.
fn same_user(s: &UnixStream) -> bool {
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    s.peer_cred().is_ok_and(|c| c.uid() == me)
}

async fn serve_one<V: Valve>(valve: Arc<V>, g: Arc<Game>, s: UnixStream) {
    if !same_user(&s) {
        tracing::warn!("refused a steamclient link peer of another user");
        return;
    }
    let (r, mut w) = s.into_split();
    let mut line = String::new();
    let mut r = BufReader::new(r).take(MAX_REQUEST);
    if r.read_line(&mut line).await.is_err() || !line.ends_with('\n') {
        return;
    }
    let a = answer(&*valve, &g, &line).await;
    let _ = w.write_all(a.as_bytes()).await;
}

/// The running link; dropping it stops answering and removes the socket.
pub struct Link {
    path: PathBuf,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.task.abort();
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Listens at `path` (replacing a stale socket; mode 0600).
pub fn start<V: Valve>(path: &Path, valve: Arc<V>, game: Game) -> std::io::Result<Link> {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::remove_file(path);
    let l = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    let g = Arc::new(game);
    let task = tokio::spawn(async move {
        loop {
            let Ok((s, _)) = l.accept().await else { return };
            tokio::spawn(serve_one(valve.clone(), g.clone(), s));
        }
    });
    Ok(Link { path: path.to_path_buf(), task })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hearth_steam::stats::{AchDef, StatDef, StatKind, Stored, UserStats};
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    /// (appid, steam id, crc, changes) of each store Valve was asked for.
    type StoreAsk = (u32, u64, u32, Vec<(u32, u32)>);

    struct Fake {
        online: bool,
        stats: Option<UserStats>,
        stored: Option<Stored>,
        seen: Mutex<Vec<StoreAsk>>,
    }

    impl Valve for Fake {
        fn online(&self) -> bool {
            self.online
        }
        async fn stats(&self, _g: &Game) -> Option<UserStats> {
            self.stats.clone()
        }
        async fn store(&self, g: &Game, crc: u32, changes: &[(u32, u32)]) -> Option<Stored> {
            self.seen.lock().unwrap().push((g.appid, g.steam_id, crc, changes.to_vec()));
            self.stored.clone()
        }
        async fn auth_ticket(&self, _g: &Game, own: &[u8], web: Option<&str>) -> Option<(Vec<u8>, u32, bool)> {
            let t: Vec<u8> = own.iter().rev().copied().collect();
            self.online.then(|| match web {
                Some(id) => ([b"web:".as_slice(), id.as_bytes(), &t].concat(), 0xBEEF, false),
                None => (t, 0xC0FFEE, true),
            })
        }
        async fn cancel_ticket(&self, _g: &Game, crc: u32) -> bool {
            crc == 0xC0FFEE
        }
        async fn encrypted_ticket(&self, _g: &Game, userdata: &[u8]) -> Option<(i32, Vec<u8>)> {
            self.online.then(|| (1, [b"enc:".as_slice(), userdata].concat()))
        }
    }

    fn ach(bit: u8, name: &str) -> AchDef {
        AchDef { bit, name: name.into(), display_name: format!("{name} shown"), desc: "d".into(), hidden: bit == 2 }
    }

    fn valve_stats() -> UserStats {
        UserStats {
            eresult: 1,
            crc: 42,
            defs: vec![
                StatDef { id: 1, kind: StatKind::Int, name: "DEATHS".into(), bits: vec![] },
                StatDef { id: 2, kind: StatKind::Float, name: "TIME".into(), bits: vec![] },
                StatDef { id: 3, kind: StatKind::Achievements, name: "".into(), bits: vec![ach(0, "A0"), ach(2, "A2"), ach(5, "A5")] },
                StatDef { id: 4, kind: StatKind::Int, name: "DEATHS".into(), bits: vec![] },
                StatDef { id: 5, kind: StatKind::GroupAchievements, name: "".into(), bits: vec![ach(0, "A0"), ach(1, "G1")] },
                StatDef { id: 6, kind: StatKind::AvgRate, name: "RATE".into(), bits: vec![] },
            ],
            values: BTreeMap::from([(1, 9), (2, 2.5f32.to_bits()), (3, 0b100001), (5, 0b10)]),
            unlock_times: BTreeMap::from([((3, 0), 100), ((3, 5), 0), ((3, 2), 555), ((5, 1), 200)]),
        }
    }

    fn game() -> Game {
        Game { appid: 2386250, steam_id: 76561198000000001, language: "english".into(), app_ticket: Some(vec![1, 2, 0xAB]) }
    }

    /// lk-table: Valve's stats become exactly the table the game reads:
    /// values, block bits, unlock times only for unlocked bits, first of
    /// any repeated name.
    #[test]
    fn table_matches_valve() {
        let t = table_from(&valve_stats());
        assert_eq!(t.crc, 42);
        assert_eq!(t.stats.iter().map(|s| (s.id, s.kind, s.value, s.stored)).collect::<Vec<_>>(), [(1, Kind::Int, 9, 9), (2, Kind::Float, 2.5f32.to_bits(), 2.5f32.to_bits()), (3, Kind::Block, 0b100001, 0b100001), (5, Kind::Block, 0b10, 0b10), (6, Kind::AvgRate, 0, 0)]);
        assert_eq!(
            t.achs.iter().map(|a| (a.stat, a.bit, a.name.to_str().unwrap(), a.unlock_time, a.hidden)).collect::<Vec<_>>(),
            [(3, 0, "A0", 100, false), (3, 2, "A2", 0, true), (3, 5, "A5", 0, false), (5, 1, "G1", 200, false)]
        );
        assert_eq!(t.achievement(c"A0"), Some((true, 100)));
        assert_eq!(t.achievement(c"A2"), Some((false, 0)));
        assert_eq!(t.display_attribute(c"A5", c"name"), Some(c"A5 shown"));
        // What the game's client decodes is the same table.
        assert_eq!(Table::decode(&t.encode(1)), Some((1, t)));
    }

    /// lk-answers: each request gets Valve's answer for this game and
    /// account; failures are Valve's result or "no connection", never data.
    #[test]
    fn answers_carry_valve_results_only() {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let g = game();
        let f = Fake { online: true, stats: Some(valve_stats()), stored: Some(Stored { eresult: 1, crc: 43, reverted: vec![(1, 9)] }), seen: Mutex::new(vec![]) };
        rt.block_on(async {
            assert_eq!(answer(&f, &g, "hello\n").await, "hello\t1\nend\n");
            assert_eq!(answer(&f, &g, "stats\n").await, table_from(&valve_stats()).encode(1));
            let st = answer(&f, &g, &userstats::store_line(42, &[(1, 10), (3, 0b100101)])).await;
            assert_eq!(userstats::decode_stored(&st), Some((1, 43, vec![(1, 9)])));
            assert_eq!(*f.seen.lock().unwrap(), vec![(2386250, 76561198000000001, 42, vec![(1, 10), (3, 0b100101)])]);
            assert_eq!(answer(&f, &g, "bogus\n").await, "error\tunknown request\nend\n");
            assert_eq!(answer(&f, &g, "authticket\n").await, format!("authticket\tab0201\t{}\t1\nend\n", 0xC0FFEE));
            assert_eq!(answer(&f, &g, &format!("cancelticket\t{}\n", 0xC0FFEE)).await, "cancelled\t1\nend\n");
            // Web API tickets: identity passed through (hex), Valve's listing kept.
            assert_eq!(answer(&f, &g, "webticket\t6964\n").await, format!("webticket\t{}\t{}\t0\nend\n", hex(b"web:id\xab\x02\x01"), 0xBEEF));
            assert_eq!(answer(&f, &g, "webticket\t\n").await, format!("webticket\t{}\t{}\t0\nend\n", hex(b"web:\xab\x02\x01"), 0xBEEF), "empty identity is allowed");
            assert_eq!(answer(&f, &g, "webticket\t69g4\n").await, "error\tbad identity\nend\n");
            assert_eq!(answer(&f, &g, "webticket\tff\n").await, "error\tbad identity\nend\n", "not UTF-8");
            assert_eq!(answer(&f, &g, &format!("webticket\t{}\n", "61".repeat(1025))).await, "error\tbad identity\nend\n");
            assert_eq!(answer(&f, &Game { app_ticket: None, ..g.clone() }, "webticket\t6964\n").await, "webticket\tfail\nend\n");
            assert_eq!(answer(&f, &g, "cancelticket\t5\n").await, "cancelled\t0\nend\n");
            assert_eq!(answer(&f, &g, "cancelticket\tx\n").await, "error\tunknown request\nend\n");
            assert_eq!(answer(&f, &g, "encticket\t0102\n").await, "encticket\t1\t656e633a0102\nend\n");
            assert_eq!(answer(&f, &g, "encticket\t\n").await, "encticket\t1\t656e633a\nend\n");
            assert_eq!(answer(&f, &g, "encticket\t012\n").await, "error\tbad user data\nend\n");
            assert_eq!(answer(&f, &g, &format!("encticket\t{}\n", "00".repeat(1025))).await, "error\tbad user data\nend\n");
            let offline = Fake { online: false, stats: None, stored: None, seen: Mutex::new(vec![]) };
            assert_eq!(answer(&offline, &g, "encticket\t\n").await, "encticket\t3\t\nend\n");
            let no_ticket = Game { app_ticket: None, ..g.clone() };
            assert_eq!(answer(&f, &no_ticket, "authticket\n").await, "authticket\tfail\nend\n", "no ownership ticket, no auth ticket");
            assert_eq!(answer(&f, &g, "store\tx\n").await, "error\tunknown request\nend\n");
            let off = Fake { online: false, stats: None, stored: None, seen: Mutex::new(vec![]) };
            assert_eq!(answer(&off, &g, "hello\n").await, "hello\t0\nend\n");
            assert_eq!(Table::decode(&answer(&off, &g, "stats\n").await), Some((3, Table::default())));
            assert_eq!(userstats::decode_stored(&answer(&off, &g, &userstats::store_line(42, &[(1, 1)])).await), Some((3, 42, vec![])));
            let mut refused = valve_stats();
            refused.eresult = 8;
            let r = Fake { online: true, stats: Some(refused), stored: None, seen: Mutex::new(vec![]) };
            assert_eq!(Table::decode(&answer(&r, &g, "stats\n").await), Some((8, Table::default())));
        });
    }

    /// lk-socket: the socket is private, answers a real client end to end,
    /// survives a broken peer, and is gone when the link is dropped.
    #[test]
    fn socket_end_to_end() {
        use std::io::{BufRead, Write};
        use std::os::unix::fs::PermissionsExt;
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("l.sock");
        std::fs::write(&p, "stale").unwrap();
        let f = Arc::new(Fake { online: true, stats: Some(valve_stats()), stored: None, seen: Mutex::new(vec![]) });
        let link = rt.block_on(async { start(&p, f, game()) }).unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        let ask = |req: &str| {
            let mut s = std::os::unix::net::UnixStream::connect(&p).unwrap();
            s.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
            s.write_all(req.as_bytes()).unwrap();
            s.shutdown(std::net::Shutdown::Write).unwrap();
            let mut out = String::new();
            for l in std::io::BufReader::new(s).lines() {
                out.push_str(&l.unwrap());
                out.push('\n');
            }
            out
        };
        // A peer that sends no full line gets nothing, and the link lives on.
        assert_eq!(ask("hel"), "");
        assert_eq!(ask("hello\n"), "hello\t1\nend\n");
        let (e, t) = Table::decode(&ask("stats\n")).unwrap();
        assert_eq!((e, t), (1, table_from(&valve_stats())));
        drop(link);
        assert!(!p.exists());
        assert!(std::os::unix::net::UnixStream::connect(&p).is_err());
    }
}
