//! `ISteamUserStats` (every version: same names and signatures) and the
//! `ISteamUtils` API-call methods, answered from Valve's data through the
//! live link.
//!
//! - `RequestCurrentStats` (011/012) or the first `ISteamUserStats013+`
//!   object asks Hearth for this game's stats; the answer becomes the table
//!   and `UserStatsReceived_t` is queued (Valve's result; no link →
//!   `k_EResultNoConnection`, nothing invented).
//! - Gets read the table; sets change it locally; `StoreStats` sends only
//!   the changed stats, then queues `UserStatsStored_t` and one
//!   `UserAchievementStored_t` per achievement it newly unlocked.
//! - `RequestUserStats` answers for the signed-in account only; any other
//!   user's request completes with `k_EResultFail`.
//!
//! Strings handed to the game (`GetAchievementName`, …) point into tables
//! that are never freed (an old table is kept when a new one arrives).

use crate::callbacks;
use crate::link;
use crate::stubs::Slot;
use crate::userstats::{Table, decode_stored, store_line};
use std::ffi::{CStr, c_char, c_void};
use std::sync::Mutex;
use std::time::Duration;

pub const RESULT_OK: u32 = 1;
pub const RESULT_FAIL: u32 = 2;
pub const RESULT_NO_CONNECTION: u32 = 3;

/// How long a Valve round trip through Hearth may take.
const VALVE_TIMEOUT: Duration = Duration::from_secs(20);

struct Tables {
    current: Option<Table>,
    old: Vec<Table>,
}

static TABLES: Mutex<Tables> = Mutex::new(Tables { current: None, old: Vec::new() });

fn tables() -> std::sync::MutexGuard<'static, Tables> {
    TABLES.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
pub(crate) fn reset() {
    let mut t = tables();
    t.current = None;
    t.old.clear();
}

#[cfg(test)]
pub(crate) fn set_table(t: Table) {
    tables().current = Some(t);
}

#[cfg(test)]
pub(crate) fn table() -> Option<Table> {
    tables().current.clone()
}

/// Logs a real answer once per distinct text.
fn answer(what: &str) {
    crate::record("Answer", Some(what));
}

fn session() -> Option<(u32, u64)> {
    crate::session::current().map(|s| (s.appid, s.steam_id))
}

fn game_id(appid: u32) -> u64 {
    u64::from(appid)
}

/// Asks Hearth for this game's stats and installs the answer.
/// Returns Valve's result (or no connection) for the callback.
fn fetch() -> u32 {
    let Some(ans) = link::request("stats\n", VALVE_TIMEOUT) else { return RESULT_NO_CONNECTION };
    let Some((eresult, mut table)) = Table::decode(&ans) else { return RESULT_FAIL };
    if eresult != 1 {
        return eresult as u32;
    }
    let mut t = tables();
    if let Some(old) = &t.current {
        // Changes the game made and has not stored yet stay (Steam keeps
        // them until StoreStats).
        for (id, v) in old.changes() {
            if let Some(s) = table.stats.iter_mut().find(|s| s.id == id) {
                s.value = v;
            }
        }
        table.carry_unlock_times(old);
    }
    if let Some(old) = t.current.replace(table) {
        t.old.push(old);
    }
    RESULT_OK
}

/// Queues a fetch; its answer arrives as `UserStatsReceived_t`.
pub fn request_current() -> bool {
    let Some((appid, steam_id)) = session() else { return false };
    link::spawn(move || {
        let r = fetch();
        answer(&format!("ISteamUserStats::RequestCurrentStats result={r}"));
        callbacks::post(callbacks::USER_STATS_RECEIVED, callbacks::user_stats_received(game_id(appid), r, steam_id));
    });
    true
}

/// ISteamUserStats013+: Steam fetches the running game's stats by itself.
pub fn auto_fetch_once() {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        request_current();
    });
}

fn with_table<T>(f: impl FnOnce(&mut Table) -> Option<T>) -> Option<T> {
    f(tables().current.as_mut()?)
}

/// # Safety
/// `p` is null or a NUL-terminated string.
unsafe fn name<'a>(p: *const c_char) -> Option<&'a CStr> {
    if p.is_null() {
        None
    } else {
        // SAFETY: caller's string.
        Some(unsafe { CStr::from_ptr(p) })
    }
}

/// Writes `v` through `out` if both are there; true when written.
///
/// # Safety
/// `out` is null or writable.
unsafe fn put<T>(out: *mut T, v: Option<T>) -> bool {
    match v {
        Some(v) if !out.is_null() => {
            // SAFETY: caller's pointer.
            unsafe { out.write(v) };
            true
        }
        _ => false,
    }
}

fn now() -> u32 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as u32)
}

fn own(steam_id: u64) -> bool {
    session().is_some_and(|(_, me)| me == steam_id)
}

// ---------------------------------------------------------------- methods

extern "C" fn request_current_stats(_this: *mut c_void) -> i8 {
    crate::guard(0, || i8::from(request_current()))
}

unsafe extern "C" fn get_stat_i(_this: *mut c_void, n: *const c_char, out: *mut i32) -> i8 {
    answer("ISteamUserStats::GetStat(int)");
    // SAFETY: game's arguments.
    crate::guard(0, || i8::from(unsafe { put(out, name(n).and_then(|n| with_table(|t| t.get_int(n)))) }))
}

unsafe extern "C" fn get_stat_f(_this: *mut c_void, n: *const c_char, out: *mut f32) -> i8 {
    answer("ISteamUserStats::GetStat(float)");
    // SAFETY: game's arguments.
    crate::guard(0, || i8::from(unsafe { put(out, name(n).and_then(|n| with_table(|t| t.get_float(n)))) }))
}

unsafe extern "C" fn set_stat_i(_this: *mut c_void, n: *const c_char, v: i32) -> i8 {
    answer("ISteamUserStats::SetStat(int)");
    // SAFETY: game's argument.
    crate::guard(0, || i8::from(unsafe { name(n) }.and_then(|n| with_table(|t| Some(t.set_int(n, v)))).unwrap_or(false)))
}

unsafe extern "C" fn set_stat_f(_this: *mut c_void, n: *const c_char, v: f32) -> i8 {
    answer("ISteamUserStats::SetStat(float)");
    // SAFETY: game's argument.
    crate::guard(0, || i8::from(unsafe { name(n) }.and_then(|n| with_table(|t| Some(t.set_float(n, v)))).unwrap_or(false)))
}

unsafe extern "C" fn get_achievement(_this: *mut c_void, n: *const c_char, out: *mut i8) -> i8 {
    answer("ISteamUserStats::GetAchievement");
    // SAFETY: game's arguments.
    crate::guard(0, || i8::from(unsafe { put(out, name(n).and_then(|n| with_table(|t| t.achievement(n))).map(|(on, _)| i8::from(on))) }))
}

unsafe extern "C" fn get_achievement_and_time(_this: *mut c_void, n: *const c_char, out: *mut i8, time: *mut u32) -> i8 {
    answer("ISteamUserStats::GetAchievementAndUnlockTime");
    crate::guard(0, || {
        // SAFETY: game's arguments.
        let Some((on, t)) = unsafe { name(n) }.and_then(|n| with_table(|tb| tb.achievement(n))) else { return 0 };
        if out.is_null() || time.is_null() {
            return 0;
        }
        // SAFETY: checked non-null.
        unsafe {
            out.write(i8::from(on));
            time.write(t);
        }
        1
    })
}

unsafe extern "C" fn set_achievement(_this: *mut c_void, n: *const c_char) -> i8 {
    answer("ISteamUserStats::SetAchievement");
    // SAFETY: game's argument.
    crate::guard(0, || i8::from(unsafe { name(n) }.and_then(|n| with_table(|t| Some(t.set_achievement(n, now())))).unwrap_or(false)))
}

unsafe extern "C" fn clear_achievement(_this: *mut c_void, n: *const c_char) -> i8 {
    answer("ISteamUserStats::ClearAchievement");
    // SAFETY: game's argument.
    crate::guard(0, || i8::from(unsafe { name(n) }.and_then(|n| with_table(|t| Some(t.clear_achievement(n)))).unwrap_or(false)))
}

/// Sends the changed stats; answers arrive as callbacks. False without
/// stats (never received) or without a session. What is sent is read in
/// the worker, after earlier stores finished, so a quick second store
/// carries Valve's new crc and only what is still unsaved.
pub fn store() -> bool {
    let Some((appid, _)) = session() else { return false };
    if with_table(|_| Some(())).is_none() {
        return false;
    }
    link::spawn(move || {
        let gid = game_id(appid);
        let Some((crc, changes, unlocks)) = with_table(|t| Some((t.crc, t.changes(), t.new_unlocks()))) else { return };
        let result = if changes.is_empty() {
            RESULT_OK
        } else {
            match link::request(&store_line(crc, &changes), VALVE_TIMEOUT).and_then(|a| decode_stored(&a)) {
                Some((e, new_crc, reverted)) => {
                    if e == 1 {
                        with_table(|t| {
                            t.stored(&changes, new_crc, &reverted);
                            Some(())
                        });
                    }
                    e as u32
                }
                None => RESULT_NO_CONNECTION,
            }
        };
        answer(&format!("ISteamUserStats::StoreStats changed={} result={result}", changes.len()));
        callbacks::post(callbacks::USER_STATS_STORED, callbacks::user_stats_stored(gid, result));
        if result == RESULT_OK {
            for u in unlocks {
                // Only what Valve kept (a reverted block clears the bit).
                if with_table(|t| t.achievement(&u)).is_some_and(|(on, _)| on) {
                    callbacks::post(callbacks::USER_ACHIEVEMENT_STORED, callbacks::user_achievement_stored(gid, u.as_bytes(), 0, 0));
                }
            }
        }
    });
    true
}

extern "C" fn store_stats(_this: *mut c_void) -> i8 {
    crate::guard(0, || i8::from(store()))
}

extern "C" fn get_num_achievements(_this: *mut c_void) -> u32 {
    answer("ISteamUserStats::GetNumAchievements");
    crate::guard(0, || with_table(|t| Some(t.num_achievements())).unwrap_or(0))
}

extern "C" fn get_achievement_name(_this: *mut c_void, i: u32) -> *const c_char {
    answer("ISteamUserStats::GetAchievementName");
    // The pointer stays valid: tables are never freed.
    crate::guard(std::ptr::null(), || with_table(|t| t.achievement_name(i).map(CStr::as_ptr)).unwrap_or(std::ptr::null()))
}

unsafe extern "C" fn get_display_attribute(_this: *mut c_void, n: *const c_char, key: *const c_char) -> *const c_char {
    crate::guard(c"".as_ptr(), || {
        // SAFETY: game's arguments.
        let (Some(n), Some(k)) = (unsafe { name(n) }, unsafe { name(key) }) else { return c"".as_ptr() };
        with_table(|t| t.display_attribute(n, k).map(CStr::as_ptr)).unwrap_or(c"".as_ptr())
    })
}

extern "C" fn request_user_stats(_this: *mut c_void, user: u64) -> u64 {
    crate::guard(0, || {
        let Some((appid, _)) = session() else { return 0 };
        let call = callbacks::new_call();
        let mine = own(user);
        link::spawn(move || {
            let r = if mine { fetch() } else { RESULT_FAIL };
            callbacks::complete(call, callbacks::USER_STATS_RECEIVED, callbacks::user_stats_received(game_id(appid), r, user), r != RESULT_OK);
        });
        call
    })
}

unsafe extern "C" fn get_user_stat_i(this: *mut c_void, user: u64, n: *const c_char, out: *mut i32) -> i8 {
    // SAFETY: forwarded.
    if own(user) { unsafe { get_stat_i(this, n, out) } } else { 0 }
}

unsafe extern "C" fn get_user_stat_f(this: *mut c_void, user: u64, n: *const c_char, out: *mut f32) -> i8 {
    // SAFETY: forwarded.
    if own(user) { unsafe { get_stat_f(this, n, out) } } else { 0 }
}

unsafe extern "C" fn get_user_achievement(this: *mut c_void, user: u64, n: *const c_char, out: *mut i8) -> i8 {
    // SAFETY: forwarded.
    if own(user) { unsafe { get_achievement(this, n, out) } } else { 0 }
}

unsafe extern "C" fn get_user_achievement_and_time(this: *mut c_void, user: u64, n: *const c_char, out: *mut i8, time: *mut u32) -> i8 {
    // SAFETY: forwarded.
    if own(user) { unsafe { get_achievement_and_time(this, n, out, time) } } else { 0 }
}

// ISteamUtils API calls

unsafe extern "C" fn is_api_call_completed(_this: *mut c_void, call: u64, failed: *mut i8) -> i8 {
    crate::guard(0, || match callbacks::is_completed(call) {
        Some(f) => {
            if !failed.is_null() {
                // SAFETY: caller's byte.
                unsafe { failed.write(i8::from(f)) };
            }
            1
        }
        None => 0,
    })
}

/// `ESteamAPICallFailure`: none (-1) when finished without failure,
/// invalid handle (2) otherwise.
extern "C" fn get_api_call_failure_reason(_this: *mut c_void, call: u64) -> u32 {
    crate::guard(2, || match callbacks::is_completed(call) {
        Some(false) => u32::MAX,
        _ => 2,
    })
}

unsafe extern "C" fn utils_get_api_call_result(_this: *mut c_void, call: u64, buf: *mut c_void, size: i32, expected: i32, failed: *mut u8) -> i8 {
    // SAFETY: game's buffer and byte.
    crate::guard(0, || i8::from(unsafe { callbacks::result(call, buf, size, expected, failed) }))
}

macro_rules! slot {
    ($f:expr, $t:ty) => {
        // SAFETY: called with signature `$t`, which matches the checked
        // method signature.
        Slot(unsafe { std::mem::transmute::<$t, unsafe extern "C" fn()>($f) })
    };
}

/// Real methods for these families, by exact name and signature.
pub fn implemented(family: &str, name: &str, sig: &str) -> Option<Slot> {
    type I8 = extern "C" fn(*mut c_void) -> i8;
    type SI = unsafe extern "C" fn(*mut c_void, *const c_char, *mut i32) -> i8;
    type SF = unsafe extern "C" fn(*mut c_void, *const c_char, *mut f32) -> i8;
    type SB = unsafe extern "C" fn(*mut c_void, *const c_char, *mut i8) -> i8;
    type BoolTime = unsafe extern "C" fn(*mut c_void, *const c_char, *mut i8, *mut u32) -> i8;
    type N = unsafe extern "C" fn(*mut c_void, *const c_char) -> i8;
    type UserInt = unsafe extern "C" fn(*mut c_void, u64, *const c_char, *mut i32) -> i8;
    type UserFloat = unsafe extern "C" fn(*mut c_void, u64, *const c_char, *mut f32) -> i8;
    type UserBool = unsafe extern "C" fn(*mut c_void, u64, *const c_char, *mut i8) -> i8;
    type UserBoolTime = unsafe extern "C" fn(*mut c_void, u64, *const c_char, *mut i8, *mut u32) -> i8;
    Some(match (family, name, sig) {
        ("ISteamUserStats", "RequestCurrentStats", "int8_t()") => slot!(request_current_stats as I8, I8),
        ("ISteamUserStats", "GetStat", "int8_t(const char *, int32_t *)") => slot!(get_stat_i as SI, SI),
        ("ISteamUserStats", "GetStat", "int8_t(const char *, float *)") => slot!(get_stat_f as SF, SF),
        ("ISteamUserStats", "SetStat", "int8_t(const char *, int32_t)") => {
            slot!(set_stat_i as unsafe extern "C" fn(*mut c_void, *const c_char, i32) -> i8, unsafe extern "C" fn(*mut c_void, *const c_char, i32) -> i8)
        }
        ("ISteamUserStats", "SetStat", "int8_t(const char *, float)") => {
            slot!(set_stat_f as unsafe extern "C" fn(*mut c_void, *const c_char, f32) -> i8, unsafe extern "C" fn(*mut c_void, *const c_char, f32) -> i8)
        }
        ("ISteamUserStats", "GetAchievement", "int8_t(const char *, int8_t *)") => slot!(get_achievement as SB, SB),
        ("ISteamUserStats", "GetAchievementAndUnlockTime", "int8_t(const char *, int8_t *, uint32_t *)") => slot!(get_achievement_and_time as BoolTime, BoolTime),
        ("ISteamUserStats", "SetAchievement", "int8_t(const char *)") => slot!(set_achievement as N, N),
        ("ISteamUserStats", "ClearAchievement", "int8_t(const char *)") => slot!(clear_achievement as N, N),
        ("ISteamUserStats", "StoreStats", "int8_t()") => slot!(store_stats as I8, I8),
        ("ISteamUserStats", "GetNumAchievements", "uint32_t()") => slot!(get_num_achievements as extern "C" fn(*mut c_void) -> u32, extern "C" fn(*mut c_void) -> u32),
        ("ISteamUserStats", "GetAchievementName", "const char *(uint32_t)") => {
            slot!(get_achievement_name as extern "C" fn(*mut c_void, u32) -> *const c_char, extern "C" fn(*mut c_void, u32) -> *const c_char)
        }
        ("ISteamUserStats", "GetAchievementDisplayAttribute", "const char *(const char *, const char *)") => slot!(
            get_display_attribute as unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> *const c_char,
            unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> *const c_char
        ),
        ("ISteamUserStats", "RequestUserStats", "uint64_t(CSteamID)") => {
            slot!(request_user_stats as extern "C" fn(*mut c_void, u64) -> u64, extern "C" fn(*mut c_void, u64) -> u64)
        }
        ("ISteamUserStats", "GetUserStat", "int8_t(CSteamID, const char *, int32_t *)") => slot!(get_user_stat_i as UserInt, UserInt),
        ("ISteamUserStats", "GetUserStat", "int8_t(CSteamID, const char *, float *)") => slot!(get_user_stat_f as UserFloat, UserFloat),
        ("ISteamUserStats", "GetUserAchievement", "int8_t(CSteamID, const char *, int8_t *)") => slot!(get_user_achievement as UserBool, UserBool),
        ("ISteamUserStats", "GetUserAchievementAndUnlockTime", "int8_t(CSteamID, const char *, int8_t *, uint32_t *)") => slot!(get_user_achievement_and_time as UserBoolTime, UserBoolTime),
        ("ISteamUtils", "IsAPICallCompleted", "int8_t(uint64_t, int8_t *)") => {
            slot!(is_api_call_completed as unsafe extern "C" fn(*mut c_void, u64, *mut i8) -> i8, unsafe extern "C" fn(*mut c_void, u64, *mut i8) -> i8)
        }
        ("ISteamUtils", "GetAPICallFailureReason", "uint32_t(uint64_t)") => {
            slot!(get_api_call_failure_reason as extern "C" fn(*mut c_void, u64) -> u32, extern "C" fn(*mut c_void, u64) -> u32)
        }
        ("ISteamUtils", "GetAPICallResult", "int8_t(uint64_t, void *, int32_t, int32_t, int8_t *)") => slot!(
            utils_get_api_call_result as unsafe extern "C" fn(*mut c_void, u64, *mut c_void, i32, i32, *mut u8) -> i8,
            unsafe extern "C" fn(*mut c_void, u64, *mut c_void, i32, i32, *mut u8) -> i8
        ),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::callbacks::CallbackMsg;
    use crate::userstats::{encode_stored, sample};
    use std::sync::Arc;

    const APP: u32 = 2386250;
    const ME: u64 = 76561198000000001;

    fn this() -> *mut c_void {
        std::ptr::null_mut()
    }

    /// Collects `n` callbacks (id, bytes), waiting for the worker.
    fn take(n: usize) -> Vec<(i32, Vec<u8>)> {
        let mut out = Vec::new();
        let until = std::time::Instant::now() + Duration::from_secs(10);
        while out.len() < n && std::time::Instant::now() < until {
            let mut m = CallbackMsg { h_steam_user: 0, i_callback: 0, pub_param: std::ptr::null_mut(), cub_param: 0, pad: [0; 4] };
            // SAFETY: valid struct; bytes read while the entry is queued.
            if unsafe { callbacks::get(&mut m) } {
                out.push((m.i_callback, unsafe { std::slice::from_raw_parts(m.pub_param, m.cub_param as usize) }.to_vec()));
                callbacks::free_last();
            } else {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        out
    }

    /// No callback is queued after the worker ran everything so far.
    fn none_left() -> bool {
        drain_worker();
        let mut m = CallbackMsg { h_steam_user: 0, i_callback: 0, pub_param: std::ptr::null_mut(), cub_param: 0, pad: [0; 4] };
        // SAFETY: valid struct.
        !unsafe { callbacks::get(&mut m) }
    }

    /// Waits until the worker has run everything queued so far.
    fn drain_worker() {
        let (tx, rx) = std::sync::mpsc::channel();
        link::spawn(move || tx.send(()).unwrap());
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
    }

    struct Setup {
        _one: std::sync::MutexGuard<'static, ()>,
        _dir: tempfile::TempDir,
        seen: Arc<Mutex<Vec<String>>>,
    }

    fn setup(session: bool, answer: impl Fn(&str) -> Option<String> + Send + 'static) -> Setup {
        let one = crate::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        callbacks::reset();
        *crate::session::TEST_SESSION.lock().unwrap() = session.then(crate::session::test_sample);
        let dir = tempfile::tempdir().unwrap();
        let seen = link::test_server(dir.path(), answer);
        Setup { _one: one, _dir: dir, seen }
    }

    fn teardown() {
        *crate::session::TEST_SESSION.lock().unwrap() = None;
        *link::TEST_LINK.lock().unwrap() = None;
        reset();
        callbacks::reset();
    }

    /// sm-receive: stats come only from the link's answer; the callback
    /// carries Valve's result, this game and this account; no session → no
    /// request; no link or a refusal → that result and no table.
    #[test]
    fn current_stats_come_from_the_link() {
        let s = setup(false, |_| Some(sample().encode(1)));
        assert_eq!(request_current_stats(this()), 0);
        assert!(none_left());
        assert!(s.seen.lock().unwrap().is_empty());
        *crate::session::TEST_SESSION.lock().unwrap() = Some(crate::session::test_sample());
        assert_eq!(request_current_stats(this()), 1);
        let cb = take(1);
        assert_eq!(cb, vec![(callbacks::USER_STATS_RECEIVED, callbacks::user_stats_received(u64::from(APP), RESULT_OK, ME))]);
        assert_eq!(s.seen.lock().unwrap().as_slice(), ["stats\n"]);
        assert_eq!(table(), Some(sample()));
        let mut v = 0i32;
        let mut f = 0f32;
        let mut b = 9i8;
        let mut t = 9u32;
        unsafe {
            assert_eq!(get_stat_i(this(), c"DEATHS".as_ptr(), &mut v), 1);
            assert_eq!(get_stat_f(this(), c"PLAYTIME".as_ptr(), &mut f), 1);
            assert_eq!(get_achievement_and_time(this(), c"ACH_START".as_ptr(), &mut b, &mut t), 1);
            assert_eq!((v, f, b, t), (5, 1.5, 1, 1_700_000_000));
            assert_eq!(get_achievement(this(), c"ACH_END".as_ptr(), &mut b), 1);
            assert_eq!(b, 0);
            assert_eq!(get_stat_i(this(), c"NOPE".as_ptr(), &mut v), 0);
            assert_eq!(get_stat_i(this(), std::ptr::null(), &mut v), 0);
            assert_eq!(get_stat_i(this(), c"DEATHS".as_ptr(), std::ptr::null_mut()), 0);
            assert_eq!(get_achievement_and_time(this(), c"ACH_START".as_ptr(), &mut b, std::ptr::null_mut()), 0);
        }
        assert_eq!(get_num_achievements(this()), 2);
        teardown();
        drop(s);

        // No link at all.
        let _s = setup(true, |_| None);
        *link::TEST_LINK.lock().unwrap() = None;
        assert_eq!(request_current_stats(this()), 1);
        assert_eq!(take(1), vec![(callbacks::USER_STATS_RECEIVED, callbacks::user_stats_received(u64::from(APP), RESULT_NO_CONNECTION, ME))]);
        assert_eq!(table(), None);
        let mut v = 0i32;
        assert_eq!(unsafe { get_stat_i(this(), c"DEATHS".as_ptr(), &mut v) }, 0);
        assert_eq!(get_num_achievements(this()), 0);
        assert!(get_achievement_name(this(), 0).is_null());
        teardown();
        drop(_s);

        // Valve refused; a broken answer.
        for (ans, want) in [(crate::userstats::Table::default().encode(8), 8), ("stats\t1\t0\nbogus\nend\n".to_owned(), RESULT_FAIL)] {
            let _s = setup(true, move |_| Some(ans.clone()));
            assert_eq!(request_current_stats(this()), 1);
            assert_eq!(take(1), vec![(callbacks::USER_STATS_RECEIVED, callbacks::user_stats_received(u64::from(APP), want, ME))]);
            assert_eq!(table(), None);
            teardown();
        }
    }

    /// sm-store: StoreStats sends exactly the changed stats with Valve's
    /// crc, then reports Valve's result and each new unlock Valve kept;
    /// nothing changed → no Valve round trip; no table → false.
    #[test]
    fn store_sends_changes_and_reports_valve() {
        let s = setup(true, |req| {
            if req.starts_with("store") {
                // Valve reverts DEATHS to 4, keeps the rest.
                Some(encode_stored(1, 78, &[(1, 4)]))
            } else {
                None
            }
        });
        assert_eq!(store_stats(this()), 0, "no stats yet");
        set_table(sample());
        assert_eq!(store_stats(this()), 1);
        assert_eq!(take(1), vec![(callbacks::USER_STATS_STORED, callbacks::user_stats_stored(u64::from(APP), RESULT_OK))]);
        assert!(s.seen.lock().unwrap().is_empty(), "nothing changed: Valve not asked");
        unsafe {
            assert_eq!(set_stat_i(this(), c"DEATHS".as_ptr(), 6), 1);
            assert_eq!(set_stat_f(this(), c"PLAYTIME".as_ptr(), 3.0), 1);
            assert_eq!(set_stat_f(this(), c"RATE".as_ptr(), 3.0), 0);
            assert_eq!(set_stat_i(this(), c"NOPE".as_ptr(), 1), 0);
            assert_eq!(set_achievement(this(), c"ACH_END".as_ptr()), 1);
            assert_eq!(set_achievement(this(), c"ACH_START".as_ptr()), 1);
            assert_eq!(set_achievement(this(), c"NOPE".as_ptr()), 0);
        }
        assert_eq!(store_stats(this()), 1);
        let cb = take(2);
        assert_eq!(s.seen.lock().unwrap().as_slice(), [crate::userstats::store_line(77, &[(1, 6), (2, 3.0f32.to_bits()), (3, 0b101)])]);
        assert_eq!(cb[0], (callbacks::USER_STATS_STORED, callbacks::user_stats_stored(u64::from(APP), RESULT_OK)));
        assert_eq!(cb[1], (callbacks::USER_ACHIEVEMENT_STORED, callbacks::user_achievement_stored(u64::from(APP), b"ACH_END", 0, 0)));
        assert!(none_left(), "ACH_START was already unlocked");
        let t = table().unwrap();
        assert_eq!((t.crc, t.changes()), (78, vec![]));
        assert_eq!(t.get_int(c"DEATHS"), Some(4), "Valve's reverted value");
        teardown();
        drop(s);

        // Valve refuses the store: result passed on, no unlock reported, nothing marked stored.
        let _s = setup(true, |_| Some(encode_stored(8, 0, &[])));
        set_table(sample());
        unsafe { set_achievement(this(), c"ACH_END".as_ptr()) };
        assert_eq!(store_stats(this()), 1);
        assert_eq!(take(1), vec![(callbacks::USER_STATS_STORED, callbacks::user_stats_stored(u64::from(APP), 8))]);
        assert!(none_left());
        assert_eq!(table().unwrap().changes(), vec![(3, 0b101)]);
        teardown();
        drop(_s);

        // A reverted block: the unlock is not reported.
        let _s = setup(true, |_| Some(encode_stored(1, 79, &[(3, 0b001)])));
        set_table(sample());
        unsafe { set_achievement(this(), c"ACH_END".as_ptr()) };
        assert_eq!(store_stats(this()), 1);
        assert_eq!(take(1).len(), 1);
        assert!(none_left());
        let mut b = 9i8;
        assert_eq!(unsafe { get_achievement(this(), c"ACH_END".as_ptr(), &mut b) }, 1);
        assert_eq!(b, 0);
        teardown();
        drop(_s);

        // No session.
        let _s = setup(false, |_| None);
        set_table(sample());
        assert_eq!(store_stats(this()), 0);
        teardown();
    }

    /// sm-user: RequestUserStats answers through a call result for the own
    /// account only; GetUser* read only the own account.
    #[test]
    fn user_stats_only_for_own_account() {
        let _s = setup(true, |_| Some(sample().encode(1)));
        let call = request_user_stats(this(), ME);
        assert_ne!(call, 0);
        let cb = take(1);
        assert_eq!(cb, vec![(callbacks::API_CALL_COMPLETED, callbacks::api_call_completed(call, callbacks::USER_STATS_RECEIVED, 24))]);
        let mut failed = 9i8;
        assert_eq!(unsafe { is_api_call_completed(this(), call, &mut failed) }, 1);
        assert_eq!(failed, 0);
        assert_eq!(get_api_call_failure_reason(this(), call), u32::MAX);
        let mut buf = [0u8; 24];
        let mut f = 9u8;
        assert_eq!(unsafe { utils_get_api_call_result(this(), call, buf.as_mut_ptr().cast(), 24, callbacks::USER_STATS_RECEIVED, &mut f) }, 1);
        assert_eq!((buf.as_slice(), f), (callbacks::user_stats_received(u64::from(APP), RESULT_OK, ME).as_slice(), 0));
        assert_eq!(get_api_call_failure_reason(this(), call), 2);
        let other = request_user_stats(this(), ME + 1);
        assert_eq!(take(1).len(), 1);
        assert_eq!(unsafe { is_api_call_completed(this(), other, &mut failed) }, 1);
        assert_eq!(failed, 1);
        assert_eq!(unsafe { utils_get_api_call_result(this(), other, buf.as_mut_ptr().cast(), 24, callbacks::USER_STATS_RECEIVED, &mut f) }, 1);
        assert_eq!((buf.as_slice(), f), (callbacks::user_stats_received(u64::from(APP), RESULT_FAIL, ME + 1).as_slice(), 1));
        let mut v = 0i32;
        let mut b = 0i8;
        let mut t = 0u32;
        unsafe {
            assert_eq!(get_user_stat_i(this(), ME, c"DEATHS".as_ptr(), &mut v), 1);
            assert_eq!(get_user_stat_i(this(), ME + 1, c"DEATHS".as_ptr(), &mut v), 0);
            let mut fl = 0f32;
            assert_eq!(get_user_stat_f(this(), ME + 1, c"PLAYTIME".as_ptr(), &mut fl), 0);
            assert_eq!(get_user_achievement(this(), ME + 1, c"ACH_START".as_ptr(), &mut b), 0);
            assert_eq!(get_user_achievement_and_time(this(), ME, c"ACH_START".as_ptr(), &mut b, &mut t), 1);
            assert_eq!((b, t), (1, 1_700_000_000));
        }
        teardown();
        drop(_s);
        let _s = setup(false, |_| None);
        assert_eq!(request_user_stats(this(), ME), 0);
        teardown();
    }

    /// sm-strings: names and attributes handed to the game stay valid after
    /// a new table arrives.
    #[test]
    fn returned_strings_outlive_a_refetch() {
        let _s = setup(true, |_| Some(sample().encode(1)));
        assert_eq!(request_current_stats(this()), 1);
        assert_eq!(take(1).len(), 1);
        let n = get_achievement_name(this(), 1);
        let d = unsafe { get_display_attribute(this(), c"ACH_END".as_ptr(), c"name".as_ptr()) };
        let h = unsafe { get_display_attribute(this(), c"ACH_END".as_ptr(), c"hidden".as_ptr()) };
        let none = unsafe { get_display_attribute(this(), c"NOPE".as_ptr(), c"name".as_ptr()) };
        assert_eq!(request_current_stats(this()), 1);
        assert_eq!(take(1).len(), 1);
        // SAFETY: the old table is kept, so these still point at live strings.
        unsafe {
            assert_eq!(CStr::from_ptr(n), c"ACH_END");
            assert_eq!(CStr::from_ptr(d), c"End \\ fin");
            assert_eq!(CStr::from_ptr(h), c"1");
            assert_eq!(CStr::from_ptr(none), c"");
        }
        assert!(get_achievement_name(this(), 2).is_null());
        teardown();
    }

    /// sm-store-twice: two quick stores: the second carries Valve's new crc
    /// and only what is still unsaved; each unlock is reported once.
    #[test]
    fn quick_second_store_uses_new_crc() {
        let n = Arc::new(std::sync::atomic::AtomicU32::new(78));
        let n2 = n.clone();
        let s = setup(true, move |req| req.starts_with("store").then(|| encode_stored(1, n2.fetch_add(1, std::sync::atomic::Ordering::SeqCst), &[])));
        set_table(sample());
        unsafe { set_achievement(this(), c"ACH_END".as_ptr()) };
        assert_eq!(store_stats(this()), 1);
        unsafe { set_stat_i(this(), c"DEATHS".as_ptr(), 9) };
        assert_eq!(store_stats(this()), 1);
        let cb = take(3);
        drain_worker();
        // Depending on timing the worker sends one store with both changes
        // or two; either way each change goes once, each store carries the
        // crc Valve gave last, and each StoreStats gets its callback.
        let seen: Vec<_> = s.seen.lock().unwrap().iter().map(|l| crate::userstats::parse_store(l).unwrap()).collect();
        let mut crc = 77;
        let mut sent = Vec::new();
        for (c, ch) in &seen {
            assert_eq!(*c, crc, "{seen:?}");
            crc += 1;
            sent.extend(ch.iter().copied());
        }
        sent.sort();
        assert_eq!(sent, vec![(1, 9), (3, 0b101)], "{seen:?}");
        let cb = if cb.len() < 3 { [cb, take(3)].concat() } else { cb };
        assert_eq!(cb.iter().filter(|(id, _)| *id == callbacks::USER_ACHIEVEMENT_STORED).count(), 1);
        assert_eq!(cb.iter().filter(|(id, _)| *id == callbacks::USER_STATS_STORED).count(), 2);
        assert!(none_left());
        let t = table().unwrap();
        assert_eq!((t.crc, t.changes()), (crc, vec![]));
        teardown();
    }

    /// sm-refetch: a new fetch keeps the game's unsaved changes and its
    /// local unlock time; an unknown call is not completed.
    #[test]
    fn refetch_keeps_unsaved_changes() {
        let _s = setup(true, |_| Some(sample().encode(1)));
        assert_eq!(request_current_stats(this()), 1);
        assert_eq!(take(1).len(), 1);
        unsafe {
            set_stat_i(this(), c"DEATHS".as_ptr(), 11);
            set_achievement(this(), c"ACH_END".as_ptr());
        }
        let (_, when) = table().unwrap().achievement(c"ACH_END").unwrap();
        assert_ne!(when, 0);
        assert_ne!(request_user_stats(this(), ME), 0);
        assert_eq!(take(1).len(), 1);
        let t = table().unwrap();
        assert_eq!(t.get_int(c"DEATHS"), Some(11));
        assert_eq!(t.achievement(c"ACH_END"), Some((true, when)));
        assert_eq!(t.changes(), vec![(1, 11), (3, 0b101)]);
        let mut failed = 7i8;
        assert_eq!(unsafe { is_api_call_completed(this(), 999_999, &mut failed) }, 0);
        assert_eq!(failed, 7);
        assert_eq!(get_api_call_failure_reason(this(), 999_999), 2);
        teardown();
    }
}
