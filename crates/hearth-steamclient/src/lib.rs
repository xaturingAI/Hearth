//! Hearth's own `steamclient.so`.
//!
//! Proton's Steam bridge (`lsteamclient.so`, a Linux library FreeBSD Wine
//! loads through libc6-shim) `dlopen`s `"$HOME/.steam/sdk64/steamclient.so"`
//! and looks up these functions (names from the bridge's string table,
//! 2026-12-12): `CreateInterface`, `Steam_BGetCallback`,
//! `Steam_FreeLastCallback`, `Steam_GetAPICallResult`,
//! `Steam_IsKnownInterface`, `Steam_NotifyMissingInterface`,
//! `Steam_ReleaseThreadLocalMemory`.
//!
//! **Milestone 1** (`docs/steam-client-plan.md`): every call is written to a
//! log and answered with "nothing" (no interface, no callback), so a game
//! reports that Steam is not running. That proves the loading path and
//! gives the real list of interfaces each game asks for. No account data
//! passes through here yet; the log only holds interface version names.
//!
//! Every exported function runs inside [`guard`]: a panic must never unwind
//! into the bridge or the game.

pub mod home;

use std::ffi::{CStr, c_char, c_int, c_void};
use std::io::Write;
use std::path::PathBuf;

/// What the log calls each exported function.
pub const FUNCTIONS: [&str; 7] = [
    "CreateInterface",
    "Steam_BGetCallback",
    "Steam_FreeLastCallback",
    "Steam_GetAPICallResult",
    "Steam_IsKnownInterface",
    "Steam_NotifyMissingInterface",
    "Steam_ReleaseThreadLocalMemory",
];

/// Valve's interface-factory return code for "not created".
pub const IFACE_FAILED: c_int = 1;

/// Runs `f`; if it panics, returns `fallback` instead of unwinding.
pub fn guard<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or(fallback)
}

/// Reads a C string from the bridge. `None` for a null pointer; bytes that
/// are not UTF-8 are kept visible as `\xNN`.
///
/// # Safety
/// `p` is null or points at a NUL-terminated string.
pub unsafe fn c_text(p: *const c_char) -> Option<String> {
    if p.is_null() {
        return None;
    }
    // SAFETY: the caller promises a NUL-terminated string.
    let bytes = unsafe { CStr::from_ptr(p) }.to_bytes();
    Some(match std::str::from_utf8(bytes) {
        Ok(s) => s.to_owned(),
        Err(_) => bytes.iter().map(|&b| if b.is_ascii() { (b as char).to_string() } else { format!("\\x{b:02x}") }).collect(),
    })
}

/// One log line: `<function> <argument>` with the argument escaped so a
/// line can never be split or forged (`\` → `\\`, newline → `\n`, CR →
/// `\r`, tab → `\t`, space → `\s`). A null argument is `-`.
pub fn format_line(function: &str, arg: Option<&str>) -> String {
    let a = match arg {
        None => "-".to_owned(),
        Some(s) => {
            let mut o = String::with_capacity(s.len() + 1);
            // An empty string must stay distinct from a null one.
            if s.is_empty() || s == "-" {
                o.push('\\');
                o.push('e');
            }
            for c in s.chars() {
                match c {
                    '\\' => o.push_str("\\\\"),
                    '\n' => o.push_str("\\n"),
                    '\r' => o.push_str("\\r"),
                    '\t' => o.push_str("\\t"),
                    ' ' => o.push_str("\\s"),
                    c => o.push(c),
                }
            }
            o
        }
    };
    format!("{function} {a}")
}

/// Reads a line written by [`format_line`]. `None` if it is not one.
pub fn parse_line(line: &str) -> Option<(String, Option<String>)> {
    let (f, a) = line.split_once(' ')?;
    if f.is_empty() || a.contains(' ') || !FUNCTIONS.contains(&f) {
        return None;
    }
    if a == "-" {
        return Some((f.to_owned(), None));
    }
    let a = a.strip_prefix("\\e").map_or(a, |rest| rest);
    let mut out = String::with_capacity(a.len());
    let mut it = a.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next()? {
            '\\' => out.push('\\'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            's' => out.push(' '),
            _ => return None,
        }
    }
    Some((f.to_owned(), Some(out)))
}

/// Interface names asked for (`CreateInterface`, `Steam_IsKnownInterface`,
/// `Steam_NotifyMissingInterface`), each once, in the order first seen.
pub fn interfaces_seen<'a>(lines: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in lines {
        if let Some((f, Some(a))) = parse_line(l)
            && matches!(f.as_str(), "CreateInterface" | "Steam_IsKnownInterface" | "Steam_NotifyMissingInterface")
            && !out.contains(&a)
        {
            out.push(a);
        }
    }
    out
}

/// Where calls are logged: `$HEARTH_STEAMCLIENT_LOG`, else
/// `$XDG_STATE_HOME/hearth/steamclient.log` (`~/.local/state/...`).
fn log_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("HEARTH_STEAMCLIENT_LOG") {
        return Some(PathBuf::from(p));
    }
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(state.join("hearth").join("steamclient.log"))
}

/// Appends one line for a call (best effort: logging never fails a call).
fn record(function: &str, arg: Option<&str>) {
    let Some(path) = log_path() else { return };
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{}", format_line(function, arg));
    }
}

/// Logs a call whose argument is a C string.
///
/// # Safety
/// As [`c_text`].
unsafe fn record_c(function: &str, p: *const c_char) {
    // SAFETY: forwarded from the exported function's contract.
    let a = unsafe { c_text(p) };
    record(function, a.as_deref());
}

/// `void *CreateInterface(const char *version, int *return_code)`.
/// Milestone 1: no interface yet.
///
/// # Safety
/// `version` is null or a C string; `return_code` is null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn CreateInterface(version: *const c_char, return_code: *mut c_int) -> *mut c_void {
    guard(std::ptr::null_mut(), || {
        // SAFETY: the bridge passes an interface name or null.
        unsafe { record_c("CreateInterface", version) };
        if !return_code.is_null() {
            // SAFETY: non-null return_code points at an int the caller owns.
            unsafe { *return_code = IFACE_FAILED };
        }
        std::ptr::null_mut()
    })
}

/// `bool Steam_BGetCallback(HSteamPipe, CallbackMsg_t *, ...)`: none.
#[unsafe(no_mangle)]
pub extern "C" fn Steam_BGetCallback(_pipe: i32, _msg: *mut c_void, _call: *mut i32) -> bool {
    guard(false, || false)
}

/// `bool Steam_FreeLastCallback(HSteamPipe)`: nothing to free.
#[unsafe(no_mangle)]
pub extern "C" fn Steam_FreeLastCallback(_pipe: i32) -> bool {
    guard(false, || false)
}

/// `bool Steam_GetAPICallResult(HSteamPipe, SteamAPICall_t, void *, int,
/// int, bool *failed)`: no results; `failed` set when given.
///
/// # Safety
/// `failed` is null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Steam_GetAPICallResult(_pipe: i32, _call: u64, _buf: *mut c_void, _size: c_int, _expected: c_int, failed: *mut bool) -> bool {
    guard(false, || {
        if !failed.is_null() {
            // SAFETY: non-null `failed` points at a bool the caller owns.
            unsafe { *failed = true };
        }
        false
    })
}

/// `bool Steam_IsKnownInterface(const char *version)`: none known yet.
///
/// # Safety
/// `version` is null or a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Steam_IsKnownInterface(version: *const c_char) -> bool {
    guard(false, || {
        // SAFETY: as above.
        unsafe { record_c("Steam_IsKnownInterface", version) };
        false
    })
}

/// `void Steam_NotifyMissingInterface(HSteamPipe, const char *version)`.
///
/// # Safety
/// `version` is null or a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Steam_NotifyMissingInterface(_pipe: i32, version: *const c_char) {
    guard((), || {
        // SAFETY: as above.
        unsafe { record_c("Steam_NotifyMissingInterface", version) };
    })
}

/// `void Steam_ReleaseThreadLocalMemory(bool)`: nothing held.
#[unsafe(no_mangle)]
pub extern "C" fn Steam_ReleaseThreadLocalMemory(_thread_exit: bool) {
    guard((), || ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    /// P1 "answers nothing": null for every kind of input, return code
    /// set to IFACE_FAILED when given, and each call logged.
    #[test]
    fn create_interface_answers_nothing_and_logs() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("sc.log");
        // SAFETY: single-threaded test; the variable is only read by record().
        unsafe { std::env::set_var("HEARTH_STEAMCLIENT_LOG", &log) };
        let names: Vec<CString> = ["SteamClient020", "", "-", "with space"].into_iter().map(|s| CString::new(s).unwrap()).collect();
        let odd = CString::new(vec![0x53u8, 0xFF, 0x41]).unwrap();
        let mut inputs: Vec<*const c_char> = names.iter().map(|c| c.as_ptr()).collect();
        inputs.push(odd.as_ptr());
        inputs.push(std::ptr::null());
        for p in &inputs {
            let mut rc: c_int = -7;
            // SAFETY: valid C strings or null; rc is writable.
            let r = unsafe { CreateInterface(*p, &mut rc) };
            assert!(r.is_null());
            assert_eq!(rc, IFACE_FAILED);
            // A null return-code pointer is allowed too.
            // SAFETY: as above.
            assert!(unsafe { CreateInterface(*p, std::ptr::null_mut()) }.is_null());
        }
        let text = std::fs::read_to_string(&log).unwrap();
        let parsed: Vec<_> = text.lines().map(|l| parse_line(l).expect(l)).collect();
        assert_eq!(parsed.len(), inputs.len() * 2);
        assert_eq!(parsed[0], ("CreateInterface".into(), Some("SteamClient020".into())));
        assert_eq!(parsed[2].1.as_deref(), Some(""));
        assert_eq!(parsed[4].1.as_deref(), Some("-"));
        assert_eq!(parsed[6].1.as_deref(), Some("with space"));
        assert_eq!(parsed[8].1.as_deref(), Some("S\\xffA"));
        assert_eq!(parsed[10].1, None);
        // The other exports answer nothing too.
        let mut failed = false;
        // SAFETY: null buffer is never written; failed is writable.
        assert!(!unsafe { Steam_GetAPICallResult(1, 2, std::ptr::null_mut(), 0, 0, &mut failed) });
        assert!(failed);
        assert!(!Steam_BGetCallback(1, std::ptr::null_mut(), std::ptr::null_mut()));
        assert!(!Steam_FreeLastCallback(1));
        // SAFETY: valid C string.
        assert!(!unsafe { Steam_IsKnownInterface(names[0].as_ptr()) });
        unsafe { std::env::remove_var("HEARTH_STEAMCLIENT_LOG") };
    }

    /// P2 "never unwinds": a panic inside the guarded body gives the
    /// fallback.
    #[test]
    fn guard_turns_panics_into_fallbacks() {
        let r = guard(std::ptr::null_mut::<c_void>(), || panic!("boom"));
        assert!(r.is_null());
        assert!(!guard(false, || panic!("boom")));
        assert_eq!(guard(3, || 4), 4);
    }

    /// P3 "log round-trip": every string comes back exactly; nothing
    /// written can be read as two lines or as a different call.
    #[test]
    fn log_lines_round_trip() {
        let samples = ["SteamClient020", "", "-", " ", "a b", "\\", "\\e", "x\ny", "x\r\ny", "\t", "\\s", "-x", "STEAMAPPS_INTERFACE_VERSION008", "ü"];
        for f in FUNCTIONS {
            for s in samples {
                let line = format_line(f, Some(s));
                assert!(!line.contains('\n') && !line.contains('\r'), "{line:?}");
                assert_eq!(parse_line(&line), Some((f.to_owned(), Some(s.to_owned()))), "{f} {s:?} -> {line:?}");
            }
            assert_eq!(parse_line(&format_line(f, None)), Some((f.to_owned(), None)));
        }
        for bad in ["", "CreateInterface", "Nope x", "CreateInterface a b", "CreateInterface \\q", "CreateInterface x\\"] {
            assert_eq!(parse_line(bad), None, "{bad:?}");
        }
    }

    /// P4 "summary": each interface once, first-seen order; other calls and
    /// broken lines ignored.
    #[test]
    fn interface_summary() {
        let lines = [
            format_line("CreateInterface", Some("SteamClient020")),
            format_line("Steam_BGetCallback", Some("ignored")),
            format_line("Steam_IsKnownInterface", Some("SteamUser021")),
            "garbage".to_owned(),
            format_line("CreateInterface", Some("SteamClient020")),
            format_line("CreateInterface", None),
            format_line("Steam_NotifyMissingInterface", Some("SteamUtils010")),
        ];
        assert_eq!(interfaces_seen(lines.iter().map(String::as_str)), ["SteamClient020", "SteamUser021", "SteamUtils010"]);
    }
}
