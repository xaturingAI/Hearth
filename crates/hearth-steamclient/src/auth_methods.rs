//! `ISteamUser::GetAuthSessionTicket` / `CancelAuthTicket`: auth session
//! tickets made by Hearth from Valve's game connect token and ownership
//! ticket, registered with Valve (see `hearth_steam::authticket`).
//!
//! Steam's client returns the ticket at once and later posts
//! `GetAuthSessionTicketResponse_t` (163) when Valve has it. Hearth asks
//! the link synchronously (Valve has acknowledged by the time it answers)
//! and posts the callback with Valve's answer right away.

use crate::stubs::Slot;
use crate::{callbacks, link};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

pub const AUTH_TICKET_RESPONSE: i32 = 163;
/// `GetTicketForWebApiResponse_t`.
pub const WEB_TICKET_RESPONSE: i32 = 168;
/// `GetTicketForWebApiResponse_t::k_nCubTicketMaxLength`.
pub const WEB_TICKET_MAX: usize = 2560;

/// Handle → ticket CRC (what Hearth's link knows the ticket by).
static TICKETS: Mutex<BTreeMap<u32, u32>> = Mutex::new(BTreeMap::new());
/// Web API ticket handles handed out whose ticket is still being made.
/// A cancel removes the handle; the worker then drops the ticket at Valve.
static PENDING: Mutex<std::collections::BTreeSet<u32>> = Mutex::new(std::collections::BTreeSet::new());
static NEXT: AtomicU32 = AtomicU32::new(1);

#[cfg(test)]
pub(crate) fn reset() {
    TICKETS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).clear();
    *ENCRYPTED.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// `GetAuthSessionTicketResponse_t`: u32 handle, u32 result; 8 bytes.
pub fn ticket_response(handle: u32, eresult: u32) -> Vec<u8> {
    let mut b = handle.to_le_bytes().to_vec();
    b.extend(eresult.to_le_bytes());
    b
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || s.is_empty() || s.len() > 8192 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// Reads the link's answer: (ticket, CRC, Valve listed it).
pub fn parse_answer(a: &str) -> Option<(Vec<u8>, u32, bool)> {
    parse_tagged(a, "authticket")
}

fn parse_tagged(a: &str, tag: &str) -> Option<(Vec<u8>, u32, bool)> {
    let body = a.strip_suffix("\nend\n")?;
    let f: Vec<&str> = body.split('\t').collect();
    match f[..] {
        [t, hex, crc, listed] if t == tag => Some((unhex(hex)?, crc.parse().ok()?, match listed {
            "1" => true,
            "0" => false,
            _ => return None,
        })),
        _ => None,
    }
}

/// A ticket into `buf` (`cap` bytes), its size into `*len`; returns the
/// handle, or 0 (`k_HAuthTicketInvalid`) without a session, without a
/// ticket from Valve, or when it does not fit.
///
/// # Safety
/// `buf` has `cap` writable bytes or is null; `len` is null or writable.
pub unsafe fn get_ticket(buf: *mut c_void, cap: i32, len: *mut u32) -> u32 {
    crate::record("Answer", Some("ISteamUser::GetAuthSessionTicket"));
    if !len.is_null() {
        // SAFETY: caller's pointer.
        unsafe { len.write(0) };
    }
    if crate::session::current().is_none() {
        return 0;
    }
    let Some((ticket, crc, listed)) = link::request("authticket\n", Duration::from_secs(15)).and_then(|a| parse_answer(&a)) else { return 0 };
    if buf.is_null() || cap < 0 || ticket.len() > cap as usize {
        // Not handed out: let Valve forget it.
        link::spawn(move || {
            let _ = link::request(&format!("cancelticket\t{crc}\n"), Duration::from_secs(15));
        });
        return 0;
    }
    // SAFETY: checked size; caller's buffer and length pointer.
    unsafe {
        std::ptr::copy_nonoverlapping(ticket.as_ptr(), buf.cast::<u8>(), ticket.len());
        if !len.is_null() {
            len.write(ticket.len() as u32);
        }
    }
    let handle = NEXT.fetch_add(1, Ordering::Relaxed);
    TICKETS.lock().unwrap_or_else(|e| e.into_inner()).insert(handle, crc);
    callbacks::post(AUTH_TICKET_RESPONSE, ticket_response(handle, if listed { 1 } else { 2 }));
    handle
}

/// `GetTicketForWebApiResponse_t`: u32 handle, u32 result, i32 size,
/// 2560 ticket bytes (zeros past the ticket); 2572 bytes.
pub fn web_ticket_response(handle: u32, eresult: u32, ticket: &[u8]) -> Vec<u8> {
    let t = &ticket[..ticket.len().min(WEB_TICKET_MAX)];
    let mut b = Vec::with_capacity(12 + WEB_TICKET_MAX);
    b.extend(handle.to_le_bytes());
    b.extend(eresult.to_le_bytes());
    b.extend((t.len() as i32).to_le_bytes());
    b.extend(t);
    b.resize(12 + WEB_TICKET_MAX, 0);
    b
}

fn cancel_at_valve(crc: u32) {
    link::spawn(move || {
        let _ = link::request(&format!("cancelticket\t{crc}\n"), Duration::from_secs(15));
    });
}

/// `GetAuthTicketForWebApi(identity)`: as Steam's client, returns a handle
/// at once and posts `GetTicketForWebApiResponse_t` (168) when the ticket
/// is ready; the game reads the ticket from that callback. Hearth asks
/// Valve on the worker thread. 0 without a session.
///
/// # Safety
/// `identity` is null or a NUL-terminated string.
pub unsafe fn get_web_ticket(identity: *const std::ffi::c_char) -> u32 {
    crate::record("Answer", Some("ISteamUser::GetAuthTicketForWebApi"));
    if crate::session::current().is_none() {
        return 0;
    }
    let id = if identity.is_null() {
        Vec::new()
    } else {
        // SAFETY: caller's NUL-terminated string.
        unsafe { std::ffi::CStr::from_ptr(identity) }.to_bytes().to_vec()
    };
    let handle = NEXT.fetch_add(1, Ordering::Relaxed);
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).insert(handle);
    link::spawn(move || {
        let hex: String = id.iter().map(|b| format!("{b:02x}")).collect();
        let got = link::request(&format!("webticket\t{hex}\n"), Duration::from_secs(15)).and_then(|a| parse_tagged(&a, "webticket"));
        let still_wanted = PENDING.lock().unwrap_or_else(|e| e.into_inner()).remove(&handle);
        match got {
            Some((ticket, crc, listed)) if ticket.len() <= WEB_TICKET_MAX && still_wanted => {
                TICKETS.lock().unwrap_or_else(|e| e.into_inner()).insert(handle, crc);
                callbacks::post(WEB_TICKET_RESPONSE, web_ticket_response(handle, if listed { 1 } else { 2 }, &ticket));
            }
            Some((_, crc, _)) => {
                // Cancelled meanwhile, or too big for the callback.
                cancel_at_valve(crc);
                if still_wanted {
                    callbacks::post(WEB_TICKET_RESPONSE, web_ticket_response(handle, 2, &[]));
                }
            }
            None if still_wanted => callbacks::post(WEB_TICKET_RESPONSE, web_ticket_response(handle, 2, &[])),
            None => {}
        }
    });
    handle
}

/// Drops a ticket: Hearth tells Valve on the worker thread.
pub fn cancel(handle: u32) {
    crate::record("Answer", Some("ISteamUser::CancelAuthTicket"));
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).remove(&handle);
    let Some(crc) = TICKETS.lock().unwrap_or_else(|e| e.into_inner()).remove(&handle) else { return };
    link::spawn(move || {
        let _ = link::request(&format!("cancelticket\t{crc}\n"), Duration::from_secs(15));
    });
}

pub const ENCRYPTED_TICKET_RESPONSE: i32 = 154;

/// The last encrypted app ticket Valve sent (what `GetEncryptedAppTicket`
/// hands out).
static ENCRYPTED: Mutex<Option<Vec<u8>>> = Mutex::new(None);

/// Reads the link's `encticket` answer: (Valve's result, ticket).
pub fn parse_encrypted(a: &str) -> Option<(u32, Vec<u8>)> {
    let body = a.strip_suffix("\nend\n")?;
    let f: Vec<&str> = body.split('\t').collect();
    match f[..] {
        ["encticket", e, hex] => {
            let e: u32 = e.parse().ok()?;
            let t = if hex.is_empty() { Vec::new() } else { unhex(hex)? };
            (e == 1 || t.is_empty()).then_some((e, t))
        }
        _ => None,
    }
}

/// `RequestEncryptedAppTicket(data, len)`: asks Valve (through Hearth) on
/// the worker; the call result is `EncryptedAppTicketResponse_t` (154,
/// Valve's result). 0 without a session or with more than 1 KiB of data.
///
/// # Safety
/// `data` has `len` readable bytes or is null.
pub unsafe fn request_encrypted(data: *const c_void, len: i32) -> u64 {
    crate::record("Answer", Some("ISteamUser::RequestEncryptedAppTicket"));
    if crate::session::current().is_none() || !(0..=1024).contains(&len) {
        return 0;
    }
    let userdata = if data.is_null() || len == 0 {
        Vec::new()
    } else {
        // SAFETY: caller's buffer of `len` bytes.
        unsafe { std::slice::from_raw_parts(data.cast::<u8>(), len as usize) }.to_vec()
    };
    let call = callbacks::new_call();
    link::spawn(move || {
        let hex: String = userdata.iter().map(|b| format!("{b:02x}")).collect();
        let (e, t) = link::request(&format!("encticket\t{hex}\n"), Duration::from_secs(20)).and_then(|a| parse_encrypted(&a)).unwrap_or((3, Vec::new()));
        if e == 1 {
            *ENCRYPTED.lock().unwrap_or_else(|p| p.into_inner()) = Some(t);
        }
        callbacks::complete(call, ENCRYPTED_TICKET_RESPONSE, e.to_le_bytes().to_vec(), e != 1);
    });
    call
}

/// `GetEncryptedAppTicket(buf, max, *len)`: the last ticket, if it fits.
///
/// # Safety
/// `buf` has `max` writable bytes or is null; `len` is null or writable.
pub unsafe fn get_encrypted(buf: *mut c_void, max: i32, len: *mut u32) -> bool {
    let g = ENCRYPTED.lock().unwrap_or_else(|p| p.into_inner());
    let Some(t) = g.as_ref() else { return false };
    if !len.is_null() {
        // SAFETY: caller's pointer.
        unsafe { len.write(t.len() as u32) };
    }
    if buf.is_null() || max < 0 || t.len() > max as usize {
        return false;
    }
    // SAFETY: checked size.
    unsafe { std::ptr::copy_nonoverlapping(t.as_ptr(), buf.cast::<u8>(), t.len()) };
    true
}

unsafe extern "C" fn request_encrypted_app_ticket(_this: *mut c_void, data: *const c_void, len: i32) -> u64 {
    // SAFETY: the game's arguments.
    crate::guard(0, || unsafe { request_encrypted(data, len) })
}

unsafe extern "C" fn get_encrypted_app_ticket(_this: *mut c_void, buf: *mut c_void, max: i32, len: *mut u32) -> i8 {
    // SAFETY: the game's arguments.
    crate::guard(0, || i8::from(unsafe { get_encrypted(buf, max, len) }))
}

unsafe extern "C" fn get_auth_session_ticket(_this: *mut c_void, buf: *mut c_void, cap: i32, len: *mut u32) -> u32 {
    // SAFETY: the game's arguments.
    crate::guard(0, || unsafe { get_ticket(buf, cap, len) })
}

unsafe extern "C" fn get_auth_session_ticket_id(_this: *mut c_void, buf: *mut c_void, cap: i32, len: *mut u32, _identity: *const c_void) -> u32 {
    // SAFETY: the game's arguments. The identity (who the ticket is for) is
    // not part of the ticket Valve checks here.
    crate::guard(0, || unsafe { get_ticket(buf, cap, len) })
}

unsafe extern "C" fn get_auth_ticket_for_web_api(_this: *mut c_void, identity: *const std::ffi::c_char) -> u32 {
    // SAFETY: the game's argument.
    crate::guard(0, || unsafe { get_web_ticket(identity) })
}

extern "C" fn cancel_auth_ticket(_this: *mut c_void, handle: u32) {
    crate::guard((), || cancel(handle))
}

macro_rules! slot {
    ($f:expr, $t:ty) => {
        // SAFETY: called with signature `$t`, matching the checked method.
        Slot(unsafe { std::mem::transmute::<$t, unsafe extern "C" fn()>($f) })
    };
}

pub fn implemented(family: &str, name: &str, sig: &str) -> Option<Slot> {
    type G = unsafe extern "C" fn(*mut c_void, *mut c_void, i32, *mut u32) -> u32;
    type GI = unsafe extern "C" fn(*mut c_void, *mut c_void, i32, *mut u32, *const c_void) -> u32;
    type C = extern "C" fn(*mut c_void, u32);
    Some(match (family, name, sig) {
        ("ISteamUser", "GetAuthSessionTicket", "uint32_t(void *, int32_t, uint32_t *)") => slot!(get_auth_session_ticket as G, G),
        ("ISteamUser", "GetAuthSessionTicket", "uint32_t(void *, int32_t, uint32_t *, const SteamNetworkingIdentity_144 *)") => slot!(get_auth_session_ticket_id as GI, GI),
        ("ISteamUser", "CancelAuthTicket", "void(uint32_t)") => slot!(cancel_auth_ticket as C, C),
        ("ISteamUser", "GetAuthTicketForWebApi", "uint32_t(const char *)") => {
            type W = unsafe extern "C" fn(*mut c_void, *const std::ffi::c_char) -> u32;
            slot!(get_auth_ticket_for_web_api as W, W)
        }
        ("ISteamUser", "RequestEncryptedAppTicket", "uint64_t(void *, int32_t)") => {
            type R = unsafe extern "C" fn(*mut c_void, *const c_void, i32) -> u64;
            slot!(request_encrypted_app_ticket as R, R)
        }
        ("ISteamUser", "GetEncryptedAppTicket", "int8_t(void *, int32_t, uint32_t *)") => {
            type E = unsafe extern "C" fn(*mut c_void, *mut c_void, i32, *mut u32) -> i8;
            slot!(get_encrypted_app_ticket as E, E)
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first_callback() -> Option<(i32, Vec<u8>)> {
        let mut m = callbacks::CallbackMsg { h_steam_user: 0, i_callback: 0, pub_param: std::ptr::null_mut(), cub_param: 0, pad: [0; 4] };
        // SAFETY: valid struct; bytes copied while queued.
        if !unsafe { callbacks::get(&mut m) } {
            return None;
        }
        let v = unsafe { std::slice::from_raw_parts(m.pub_param, m.cub_param as usize) }.to_vec();
        callbacks::free_last();
        Some((m.i_callback, v))
    }

    /// au-answer: only an exact link answer is a ticket.
    #[test]
    fn link_answer_is_strict() {
        assert_eq!(parse_answer("authticket\tab01\t7\t1\nend\n"), Some((vec![0xab, 1], 7, true)));
        assert_eq!(parse_answer("authticket\tab01\t7\t0\nend\n"), Some((vec![0xab, 1], 7, false)));
        for bad in ["authticket\tfail\nend\n", "authticket\tab0\t7\t1\nend\n", "authticket\tab01\tx\t1\nend\n", "authticket\tab01\t7\t2\nend\n", "authticket\tab01\t7\t1\n", "authticket\t\t7\t1\nend\n"] {
            assert_eq!(parse_answer(bad), None, "{bad:?}");
        }
        assert_eq!(ticket_response(5, 1), [5, 0, 0, 0, 1, 0, 0, 0]);
    }

    /// au-ticket: a ticket comes only from Hearth (with a session), fits the
    /// game's buffer or is not handed out (and cancelled at Valve), gets a
    /// handle and Valve's result as callback 163; cancel tells Hearth once.
    #[test]
    fn tickets_from_hearth_with_callback_and_cancel() {
        crate::with_log(|_| {
            reset();
            let d = tempfile::tempdir().unwrap();
            let seen = link::test_server(d.path(), |req| match req {
                "authticket\n" => Some("authticket\tdeadbeef\t42\t1\nend\n".into()),
                _ if req.starts_with("cancelticket\t") => Some("cancelled\t1\nend\n".into()),
                _ => None,
            });
            let mut buf = [0u8; 16];
            let mut len = 99u32;
            // No session: nothing asked.
            assert_eq!(unsafe { get_ticket(buf.as_mut_ptr().cast(), 16, &mut len) }, 0);
            assert_eq!(len, 0);
            assert!(seen.lock().unwrap().is_empty());
            *crate::session::TEST_SESSION.lock().unwrap() = Some(crate::session::test_sample());
            let h = unsafe { get_ticket(buf.as_mut_ptr().cast(), 16, &mut len) };
            assert_ne!(h, 0);
            assert_eq!((len, &buf[..4]), (4, &[0xde, 0xad, 0xbe, 0xef][..]));
            assert_eq!(first_callback(), Some((AUTH_TICKET_RESPONSE, ticket_response(h, 1))));
            // Too small: not handed out, cancelled at Valve.
            let mut small = [0u8; 3];
            assert_eq!(unsafe { get_ticket(small.as_mut_ptr().cast(), 3, &mut len) }, 0);
            assert_eq!(len, 0);
            assert_eq!(first_callback(), None);
            cancel(h);
            cancel(h);
            cancel(12345);
            let (tx, rx) = std::sync::mpsc::channel();
            link::spawn(move || tx.send(()).unwrap());
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
            let reqs = seen.lock().unwrap().clone();
            assert_eq!(reqs, ["authticket\n", "authticket\n", "cancelticket\t42\n", "cancelticket\t42\n"], "small-buffer cancel, then one cancel for the handle");
            *crate::session::TEST_SESSION.lock().unwrap() = None;
        });
    }

    /// au-refused: a ticket Valve did not list is handed out (as Steam
    /// does) but its callback carries the failure.
    #[test]
    fn refused_ticket_reports_failure() {
        crate::with_log(|_| {
            let d = tempfile::tempdir().unwrap();
            link::test_server(d.path(), |req| (req == "authticket\n").then(|| "authticket\tbeef\t7\t0\nend\n".into()));
            *crate::session::TEST_SESSION.lock().unwrap() = Some(crate::session::test_sample());
            let mut buf = [0u8; 8];
            let mut len = 0u32;
            let h = unsafe { get_ticket(buf.as_mut_ptr().cast(), 8, &mut len) };
            assert_ne!(h, 0);
            assert_eq!(first_callback(), Some((AUTH_TICKET_RESPONSE, ticket_response(h, 2))));
            *crate::session::TEST_SESSION.lock().unwrap() = None;
        });
    }

    fn wait_callback() -> (i32, Vec<u8>) {
        (0..500).find_map(|_| first_callback().or_else(|| { std::thread::sleep(Duration::from_millis(10)); None })).expect("a callback")
    }

    /// wa-ticket: a web API ticket comes only from Hearth (with a session),
    /// the handle at once and the ticket in callback 168 with Valve's
    /// result; the identity reaches Hearth; failures and cancels behave.
    #[test]
    fn web_api_ticket_through_callback() {
        crate::with_log(|_| {
            reset();
            let d = tempfile::tempdir().unwrap();
            let seen = link::test_server(d.path(), |req| match req {
                "webticket\t6e696b6b69\n" => Some("webticket\tc0ffee\t77\t1\nend\n".into()),
                "webticket\t\n" => Some("webticket\tfail\nend\n".into()),
                "webticket\t626967\n" => Some(format!("webticket\t{}\t78\t1\nend\n", "00".repeat(WEB_TICKET_MAX + 1))),
                _ if req.starts_with("cancelticket\t") => Some("cancelled\t1\nend\n".into()),
                _ => None,
            });
            assert_eq!(unsafe { get_web_ticket(c"nikki".as_ptr()) }, 0, "no session");
            *crate::session::TEST_SESSION.lock().unwrap() = Some(crate::session::test_sample());
            let h = unsafe { get_web_ticket(c"nikki".as_ptr()) };
            assert_ne!(h, 0);
            let (id, bytes) = wait_callback();
            assert_eq!(id, WEB_TICKET_RESPONSE);
            assert_eq!(bytes.len(), 2572);
            assert_eq!(bytes, web_ticket_response(h, 1, &[0xc0, 0xff, 0xee]));
            assert_eq!(&bytes[8..15], &[3, 0, 0, 0, 0xc0, 0xff, 0xee]);
            // Valve gave nothing (null identity = empty): failure, no ticket.
            let h2 = unsafe { get_web_ticket(std::ptr::null()) };
            assert_eq!(wait_callback(), (WEB_TICKET_RESPONSE, web_ticket_response(h2, 2, &[])));
            // Too big for the callback: failure, and dropped at Valve.
            let h3 = unsafe { get_web_ticket(c"big".as_ptr()) };
            assert_eq!(wait_callback(), (WEB_TICKET_RESPONSE, web_ticket_response(h3, 2, &[])));
            cancel(h);
            let (tx, rx) = std::sync::mpsc::channel();
            link::spawn(move || tx.send(()).unwrap());
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(seen.lock().unwrap().as_slice(), ["webticket\t6e696b6b69\n", "webticket\t\n", "webticket\t626967\n", "cancelticket\t78\n", "cancelticket\t77\n"]);
            assert_eq!(first_callback(), None);
            *crate::session::TEST_SESSION.lock().unwrap() = None;
        });
    }

    /// wa-cancel: a ticket cancelled before Valve answered gets no callback
    /// and is dropped at Valve once made.
    #[test]
    fn web_api_ticket_cancelled_while_pending() {
        crate::with_log(|_| {
            reset();
            let d = tempfile::tempdir().unwrap();
            let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
            let go_rx = Mutex::new(go_rx);
            let seen = link::test_server(d.path(), move |req| match req {
                "webticket\t78\n" => {
                    go_rx.lock().unwrap().recv_timeout(Duration::from_secs(5)).unwrap();
                    Some("webticket\tab\t99\t1\nend\n".into())
                }
                _ if req.starts_with("cancelticket\t") => Some("cancelled\t1\nend\n".into()),
                _ => None,
            });
            *crate::session::TEST_SESSION.lock().unwrap() = Some(crate::session::test_sample());
            let h = unsafe { get_web_ticket(c"x".as_ptr()) };
            cancel(h);
            go_tx.send(()).unwrap();
            for _ in 0..2 {
                let (tx, rx) = std::sync::mpsc::channel();
                link::spawn(move || tx.send(()).unwrap());
                rx.recv_timeout(Duration::from_secs(5)).unwrap();
            }
            assert_eq!(first_callback(), None, "no callback for a cancelled ticket");
            assert_eq!(seen.lock().unwrap().as_slice(), ["webticket\t78\n", "cancelticket\t99\n"]);
            *crate::session::TEST_SESSION.lock().unwrap() = None;
        });
    }

    /// en-ticket: an encrypted ticket comes from Hearth (Valve) via a call
    /// result with Valve's result; only an OK ticket is handed out, and
    /// only if it fits; nothing without a session.
    #[test]
    fn encrypted_ticket_through_call_result() {
        crate::with_log(|_| {
            let d = tempfile::tempdir().unwrap();
            let seen = link::test_server(d.path(), |req| match req {
                "encticket\t0a0b\n" => Some("encticket\t1\tc0ffee\nend\n".into()),
                _ => Some("encticket\t21\t\nend\n".into()),
            });
            let data = [0x0au8, 0x0b];
            assert_eq!(unsafe { request_encrypted(data.as_ptr().cast(), 2) }, 0, "no session");
            *crate::session::TEST_SESSION.lock().unwrap() = Some(crate::session::test_sample());
            assert_eq!(unsafe { request_encrypted(data.as_ptr().cast(), 1025) }, 0, "too much data");
            let call = unsafe { request_encrypted(data.as_ptr().cast(), 2) };
            assert_ne!(call, 0);
            let (id, bytes) = (0..500).find_map(|_| first_callback().or_else(|| { std::thread::sleep(Duration::from_millis(10)); None })).unwrap();
            assert_eq!((id, bytes), (callbacks::API_CALL_COMPLETED, callbacks::api_call_completed(call, ENCRYPTED_TICKET_RESPONSE, 4)));
            let mut r = [0u8; 4];
            let mut failed = 9u8;
            assert!(unsafe { callbacks::result(call, r.as_mut_ptr().cast(), 4, ENCRYPTED_TICKET_RESPONSE, &mut failed) });
            assert_eq!((u32::from_le_bytes(r), failed), (1, 0), "{:?}", seen.lock().unwrap());
            let mut buf = [0u8; 8];
            let mut len = 0u32;
            assert!(unsafe { get_encrypted(buf.as_mut_ptr().cast(), 8, &mut len) });
            assert_eq!(&buf[..len as usize], &[0xc0, 0xff, 0xee]);
            assert!(!unsafe { get_encrypted(buf.as_mut_ptr().cast(), 2, &mut len) }, "too small");
            assert_eq!(len, 3, "size told even when it does not fit");
            // A refusal: failed call result, old ticket kept, nothing new.
            let call2 = unsafe { request_encrypted(std::ptr::null(), 0) };
            let _ = (0..500).find_map(|_| first_callback().or_else(|| { std::thread::sleep(Duration::from_millis(10)); None })).unwrap();
            assert!(unsafe { callbacks::result(call2, r.as_mut_ptr().cast(), 4, ENCRYPTED_TICKET_RESPONSE, &mut failed) });
            assert_eq!((u32::from_le_bytes(r), failed), (21, 1));
            assert!(unsafe { get_encrypted(buf.as_mut_ptr().cast(), 8, &mut len) });
            assert_eq!(&buf[..len as usize], &[0xc0, 0xff, 0xee], "the refusal did not replace the good ticket");
            assert_eq!(seen.lock().unwrap().as_slice(), ["encticket\t0a0b\n", "encticket\t\n"]);
            assert_eq!(parse_encrypted("encticket\t2\tc0ffee\nend\n"), None, "a ticket with a failure result is refused");
            assert_eq!(parse_encrypted("encticket\t1\tc0f\nend\n"), None);
            *crate::session::TEST_SESSION.lock().unwrap() = None;
        });
    }
}
