//! Callbacks and API call results, as Steam's client hands them out.
//!
//! - A FIFO of callbacks. `Steam_BGetCallback` shows the front entry
//!   (`CallbackMsg_t` with a pointer into the entry's own bytes, valid until
//!   `Steam_FreeLastCallback` removes it); showing again without freeing
//!   shows the same entry.
//! - API calls: [`new_call`] gives the handle a method returns at once;
//!   [`complete`] later stores the result bytes and queues
//!   `SteamAPICallCompleted_t` (703). `Steam_GetAPICallResult` hands the
//!   bytes out once, only for the expected callback id and a big enough
//!   buffer.
//!
//! Every struct is in the Linux x86-64 layout (Proton's
//! `steamclient_structs_generated.h`); Proton's bridge converts it for the
//! Windows game by callback id and size.

use std::collections::{BTreeMap, VecDeque};
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

pub const API_CALL_COMPLETED: i32 = 703;
pub const USER_STATS_RECEIVED: i32 = 1101;
pub const USER_STATS_STORED: i32 = 1102;
pub const USER_ACHIEVEMENT_STORED: i32 = 1103;

/// `CallbackMsg_t` (u64 layout, 24 bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct CallbackMsg {
    pub h_steam_user: i32,
    pub i_callback: i32,
    pub pub_param: *mut u8,
    pub cub_param: i32,
    pub pad: [u8; 4],
}

struct Entry {
    id: i32,
    data: Box<[u8]>,
}

struct State {
    queue: VecDeque<Entry>,
    results: BTreeMap<u64, (i32, Box<[u8]>, bool)>,
}

static STATE: Mutex<State> = Mutex::new(State { queue: VecDeque::new(), results: BTreeMap::new() });
static NEXT_CALL: AtomicU64 = AtomicU64::new(1);

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Queues a callback.
pub fn post(id: i32, data: Vec<u8>) {
    state().queue.push_back(Entry { id, data: data.into_boxed_slice() });
}

/// A new API call handle (never 0, `k_uAPICallInvalid`).
pub fn new_call() -> u64 {
    NEXT_CALL.fetch_add(1, Ordering::Relaxed)
}

/// Stores a call's result and announces it with `SteamAPICallCompleted_t`.
pub fn complete(call: u64, id: i32, data: Vec<u8>, failed: bool) {
    let len = data.len() as u32;
    let mut st = state();
    st.results.insert(call, (id, data.into_boxed_slice(), failed));
    st.queue.push_back(Entry { id: API_CALL_COMPLETED, data: api_call_completed(call, id, len).into_boxed_slice() });
}

/// Fills `msg` with the front callback. False (msg untouched) when empty.
///
/// # Safety
/// `msg` is null or points at a writable `CallbackMsg_t`.
pub unsafe fn get(msg: *mut CallbackMsg) -> bool {
    if msg.is_null() {
        return false;
    }
    let mut st = state();
    let Some(front) = st.queue.front_mut() else { return false };
    let m = CallbackMsg { h_steam_user: 1, i_callback: front.id, pub_param: front.data.as_mut_ptr(), cub_param: front.data.len() as i32, pad: [0; 4] };
    // SAFETY: checked non-null; the caller owns the struct.
    unsafe { msg.write(m) };
    true
}

/// Removes the front callback (the one `get` showed). False when empty.
pub fn free_last() -> bool {
    state().queue.pop_front().is_some()
}

/// Copies call `call`'s result into `buf` and forgets it. False, with
/// `failed` set, for an unknown or unfinished call, another callback id or
/// a buffer smaller than the result (which then stays for a correct ask).
///
/// # Safety
/// `buf` is null or has `size` writable bytes; `failed` is null or one
/// writable byte.
pub unsafe fn result(call: u64, buf: *mut c_void, size: i32, expected: i32, failed: *mut u8) -> bool {
    let set_failed = |v: u8| {
        if !failed.is_null() {
            // SAFETY: caller's byte.
            unsafe { *failed = v };
        }
    };
    let mut st = state();
    let ok = match st.results.get(&call) {
        Some((id, data, _)) => *id == expected && !buf.is_null() && size >= 0 && data.len() <= size as usize,
        None => false,
    };
    if !ok {
        set_failed(1);
        return false;
    }
    let (_, data, was_failed) = st.results.remove(&call).expect("checked");
    // SAFETY: buf has at least data.len() bytes (checked above).
    unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), buf.cast::<u8>(), data.len()) };
    set_failed(u8::from(was_failed));
    true
}

/// Is call `call` finished? (`ISteamUtils::IsAPICallCompleted`)
pub fn is_completed(call: u64) -> Option<bool> {
    state().results.get(&call).map(|(_, _, f)| *f)
}

#[cfg(test)]
pub(crate) fn reset() {
    let mut st = state();
    st.queue.clear();
    st.results.clear();
}

// ------------------------------------------------------------ structs

/// `SteamAPICallCompleted_t` (703): u64 handle, i32 id, u32 size; 16 bytes.
pub fn api_call_completed(call: u64, id: i32, size: u32) -> Vec<u8> {
    let mut b = Vec::with_capacity(16);
    b.extend(call.to_le_bytes());
    b.extend(id.to_le_bytes());
    b.extend(size.to_le_bytes());
    b
}

/// `UserStatsReceived_t` (1101, `_102x`): u64 game id, u32 result,
/// CSteamID at 12 (packed), 4 pad; 24 bytes.
pub fn user_stats_received(game_id: u64, eresult: u32, steam_id: u64) -> Vec<u8> {
    let mut b = Vec::with_capacity(24);
    b.extend(game_id.to_le_bytes());
    b.extend(eresult.to_le_bytes());
    b.extend(steam_id.to_le_bytes());
    b.extend([0; 4]);
    b
}

/// `UserStatsStored_t` (1102): u64 game id, u32 result, 4 pad; 16 bytes.
pub fn user_stats_stored(game_id: u64, eresult: u32) -> Vec<u8> {
    let mut b = Vec::with_capacity(16);
    b.extend(game_id.to_le_bytes());
    b.extend(eresult.to_le_bytes());
    b.extend([0; 4]);
    b
}

/// `UserAchievementStored_t` (1103): u64 game id, i8 group, char[128]
/// name (NUL-terminated, cut to 127 bytes), 3 pad, u32 current and max
/// progress (0, 0 = unlocked), 4 pad; 152 bytes.
pub fn user_achievement_stored(game_id: u64, name: &[u8], cur: u32, max: u32) -> Vec<u8> {
    let mut b = Vec::with_capacity(152);
    b.extend(game_id.to_le_bytes());
    b.push(0);
    let mut n = [0u8; 128];
    let len = name.iter().position(|c| *c == 0).unwrap_or(name.len()).min(127);
    n[..len].copy_from_slice(&name[..len]);
    b.extend(n);
    b.extend([0; 3]);
    b.extend(cur.to_le_bytes());
    b.extend(max.to_le_bytes());
    b.extend([0; 4]);
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg() -> CallbackMsg {
        CallbackMsg { h_steam_user: -1, i_callback: -1, pub_param: std::ptr::null_mut(), cub_param: -1, pad: [0; 4] }
    }

    /// cb-fifo: callbacks come out in order, each shown until freed, with a
    /// pointer to exactly its bytes that stays valid while later ones queue.
    #[test]
    fn callbacks_fifo_and_pointer_lifetime() {
        let _one = crate::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let mut m = msg();
        // SAFETY: valid struct.
        assert!(!unsafe { get(&mut m) });
        assert_eq!(m.i_callback, -1, "empty queue leaves msg untouched");
        assert!(!free_last());
        post(1101, vec![1, 2, 3]);
        post(1102, vec![4, 5]);
        assert!(unsafe { get(&mut m) });
        let first = (m.i_callback, m.pub_param, m.cub_param);
        assert_eq!((m.h_steam_user, m.i_callback, m.cub_param), (1, 1101, 3));
        // Showing again shows the same entry; queuing more keeps the pointer valid.
        for k in 0..100 {
            post(9000 + k, vec![0; 64]);
        }
        assert!(unsafe { get(&mut m) });
        assert_eq!((m.i_callback, m.pub_param, m.cub_param), first);
        // SAFETY: pointer is the front entry's bytes, still queued.
        assert_eq!(unsafe { std::slice::from_raw_parts(m.pub_param, 3) }, [1, 2, 3]);
        assert!(free_last());
        assert!(unsafe { get(&mut m) });
        assert_eq!((m.i_callback, m.cub_param), (1102, 2));
        assert_eq!(unsafe { std::slice::from_raw_parts(m.pub_param, 2) }, [4, 5]);
        assert!(!unsafe { get(std::ptr::null_mut()) });
        reset();
    }

    /// cb-results: a result is announced by 703 with its id and size, and
    /// handed out once, only for the expected id and a big enough buffer.
    #[test]
    fn call_results_once_for_right_id_and_size() {
        let _one = crate::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let a = new_call();
        let b = new_call();
        assert!(a != 0 && b != a);
        let mut buf = [0u8; 24];
        let mut failed = 7u8;
        // Unknown / unfinished.
        assert!(!unsafe { result(a, buf.as_mut_ptr().cast(), 24, 1101, &mut failed) });
        assert_eq!(failed, 1);
        assert_eq!(is_completed(a), None);
        complete(a, 1101, user_stats_received(10, 1, 20), false);
        assert_eq!(is_completed(a), Some(false));
        let mut m = msg();
        assert!(unsafe { get(&mut m) });
        assert_eq!((m.i_callback, m.cub_param), (703, 16));
        let c = unsafe { std::slice::from_raw_parts(m.pub_param, 16) };
        assert_eq!(c, api_call_completed(a, 1101, 24).as_slice());
        // Wrong id, small buffer, null buffer: refused and kept.
        failed = 0;
        assert!(!unsafe { result(a, buf.as_mut_ptr().cast(), 24, 1102, &mut failed) });
        assert_eq!(failed, 1);
        assert!(!unsafe { result(a, buf.as_mut_ptr().cast(), 23, 1101, &mut failed) });
        assert!(!unsafe { result(a, std::ptr::null_mut(), 24, 1101, &mut failed) });
        assert!(!unsafe { result(a, buf.as_mut_ptr().cast(), -1, 1101, &mut failed) });
        // Right ask: bytes copied, failed cleared, then gone.
        assert!(unsafe { result(a, buf.as_mut_ptr().cast(), 24, 1101, &mut failed) });
        assert_eq!(failed, 0);
        assert_eq!(buf.as_slice(), user_stats_received(10, 1, 20).as_slice());
        assert!(!unsafe { result(a, buf.as_mut_ptr().cast(), 24, 1101, &mut failed) });
        // A failed call reports failed = 1 with its bytes.
        complete(b, 1101, user_stats_received(10, 3, 20), true);
        assert!(unsafe { result(b, buf.as_mut_ptr().cast(), 24, 1101, std::ptr::null_mut()) });
        failed = 0;
        complete(b, 1101, user_stats_received(10, 3, 20), true);
        assert!(unsafe { result(b, buf.as_mut_ptr().cast(), 24, 1101, &mut failed) });
        assert_eq!(failed, 1);
        reset();
    }

    /// cb-layout: struct bytes match Proton's Linux layouts field by field.
    #[test]
    fn struct_layouts_match_proton() {
        let r = user_stats_received(0x0102030405060708, 0x11223344, 0x8877665544332211);
        assert_eq!(r.len(), 24);
        assert_eq!(&r[0..8], &0x0102030405060708u64.to_le_bytes());
        assert_eq!(&r[8..12], &0x11223344u32.to_le_bytes());
        assert_eq!(&r[12..20], &0x8877665544332211u64.to_le_bytes());
        assert_eq!(&r[20..], &[0; 4]);
        let s = user_stats_stored(5, 1);
        assert_eq!(s.len(), 16);
        assert_eq!((&s[0..8], &s[8..12], &s[12..]), (&5u64.to_le_bytes()[..], &1u32.to_le_bytes()[..], &[0u8; 4][..]));
        let long = [b'x'; 200];
        let a = user_achievement_stored(7, &long, 3, 9);
        assert_eq!(a.len(), 152);
        assert_eq!(&a[0..8], &7u64.to_le_bytes());
        assert_eq!(a[8], 0);
        assert!(a[9..136].iter().all(|c| *c == b'x'));
        assert_eq!(a[136], 0, "name always NUL-terminated");
        assert_eq!((&a[140..144], &a[144..148]), (&3u32.to_le_bytes()[..], &9u32.to_le_bytes()[..]));
        let short = user_achievement_stored(7, b"ACH_WIN\0junk", 0, 0);
        assert_eq!(&short[9..17], b"ACH_WIN\0");
        assert!(short[17..137].iter().all(|c| *c == 0));
        let c = api_call_completed(0xAABBCCDDEEFF0011, 1101, 24);
        assert_eq!(c.len(), 16);
        assert_eq!((&c[0..8], &c[8..12], &c[12..16]), (&0xAABBCCDDEEFF0011u64.to_le_bytes()[..], &1101i32.to_le_bytes()[..], &24u32.to_le_bytes()[..]));
        assert_eq!(std::mem::size_of::<CallbackMsg>(), 24);
        assert_eq!(std::mem::offset_of!(CallbackMsg, pub_param), 8);
        assert_eq!(std::mem::offset_of!(CallbackMsg, cub_param), 16);
    }
}
