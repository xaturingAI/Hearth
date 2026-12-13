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

/// Handle → ticket CRC (what Hearth's link knows the ticket by).
static TICKETS: Mutex<BTreeMap<u32, u32>> = Mutex::new(BTreeMap::new());
static NEXT: AtomicU32 = AtomicU32::new(1);

#[cfg(test)]
pub(crate) fn reset() {
    TICKETS.lock().unwrap_or_else(|e| e.into_inner()).clear();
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
    let body = a.strip_suffix("\nend\n")?;
    let f: Vec<&str> = body.split('\t').collect();
    match f[..] {
        ["authticket", hex, crc, listed] => Some((unhex(hex)?, crc.parse().ok()?, match listed {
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

/// Drops a ticket: Hearth tells Valve on the worker thread.
pub fn cancel(handle: u32) {
    crate::record("Answer", Some("ISteamUser::CancelAuthTicket"));
    let Some(crc) = TICKETS.lock().unwrap_or_else(|e| e.into_inner()).remove(&handle) else { return };
    link::spawn(move || {
        let _ = link::request(&format!("cancelticket\t{crc}\n"), Duration::from_secs(15));
    });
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
}
