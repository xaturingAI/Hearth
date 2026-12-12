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
//! Signatures: only the symbol names are confirmed (string table). The
//! parameter lists follow the commonly published steamclient exports
//! (`bool Steam_BGetCallback(HSteamPipe, CallbackMsg_t *, HSteamCall *)`,
//! …) and are unverified against the bridge's call sites; every argument is
//! ignored in M1, and M2 checks them against Proton's lsteamclient source
//! before using any. Incoming flags are read as bytes (`u8`), not Rust
//! `bool`, so a caller's register garbage cannot make an invalid `bool`.
//!
//! Every exported function runs inside [`guard`]: a panic must never unwind
//! into the bridge or the game (a test makes each one panic on purpose).

pub mod home;

use std::collections::HashSet;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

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

/// Test hook: when set, every exported body panics first, to prove that
/// each one is guarded.
#[cfg(test)]
static PANIC_INSIDE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[inline]
fn test_panic_point() {
    #[cfg(test)]
    if PANIC_INSIDE.load(std::sync::atomic::Ordering::SeqCst) {
        panic!("test: panic inside an exported function");
    }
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
/// line can never be split or forged: `\` → `\\`, space → `\s`, newline →
/// `\n`, CR → `\r`, tab → `\t`, any other control or line/paragraph
/// separator → `\u{hex};`. A null argument is `-`; an empty or `-`
/// argument starts with `\e`.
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
                    c if c.is_control() || c == '\u{2028}' || c == '\u{2029}' => o.push_str(&format!("\\u{{{:x}}};", c as u32)),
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
            if c.is_control() {
                return None;
            }
            out.push(c);
            continue;
        }
        match it.next()? {
            '\\' => out.push('\\'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            's' => out.push(' '),
            'u' => {
                if it.next()? != '{' {
                    return None;
                }
                let hex: String = it.by_ref().take_while(|&c| c != '}').collect();
                if it.next()? != ';' {
                    return None;
                }
                out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
            }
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

/// Tests log here instead of reading the environment (no `set_var` while
/// other tests run).
#[cfg(test)]
static TEST_LOG: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Where calls are logged: `$HEARTH_STEAMCLIENT_LOG` (Hearth sets it per
/// game), else `$XDG_STATE_HOME/hearth/steamclient.log`
/// (`~/.local/state/...`; inside a game's home that resolves into the real
/// `~/.local`).
fn log_path() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(p) = TEST_LOG.lock().ok().and_then(|g| g.clone()) {
        return Some(p);
    }
    if let Some(p) = std::env::var_os("HEARTH_STEAMCLIENT_LOG") {
        return Some(PathBuf::from(p));
    }
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(state.join("hearth").join("steamclient.log"))
}

/// Lines already written by this process (a game that calls the same thing
/// in a loop logs it once).
static SEEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// Appends one line for a call, once per process and line (best effort:
/// logging never fails a call). One `write` per line, so lines from
/// several processes appending to the same file never run together.
fn record(function: &str, arg: Option<&str>) {
    let line = format_line(function, arg);
    {
        let Ok(mut seen) = SEEN.lock() else { return };
        if !seen.get_or_insert_with(HashSet::new).insert(line.clone()) {
            return;
        }
    }
    let Some(path) = log_path() else { return };
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(format!("{line}\n").as_bytes());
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
    // Say "failed" before anything else can go wrong.
    if !return_code.is_null() {
        // SAFETY: non-null return_code points at an int the caller owns.
        unsafe { *return_code = IFACE_FAILED };
    }
    guard(std::ptr::null_mut(), || {
        test_panic_point();
        // SAFETY: the bridge passes an interface name or null.
        unsafe { record_c("CreateInterface", version) };
        std::ptr::null_mut()
    })
}

/// `bool Steam_BGetCallback(HSteamPipe, CallbackMsg_t *, HSteamCall *)`:
/// none.
#[unsafe(no_mangle)]
pub extern "C" fn Steam_BGetCallback(_pipe: i32, _msg: *mut c_void, _call: *mut i32) -> bool {
    guard(false, || {
        test_panic_point();
        false
    })
}

/// `bool Steam_FreeLastCallback(HSteamPipe)`: nothing to free.
#[unsafe(no_mangle)]
pub extern "C" fn Steam_FreeLastCallback(_pipe: i32) -> bool {
    guard(false, || {
        test_panic_point();
        false
    })
}

/// `bool Steam_GetAPICallResult(HSteamPipe, SteamAPICall_t, void *, int,
/// int, bool *failed)`: no results; `failed` set (to 1) when given.
///
/// # Safety
/// `failed` is null or points at one writable byte.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Steam_GetAPICallResult(_pipe: i32, _call: u64, _buf: *mut c_void, _size: c_int, _expected: c_int, failed: *mut u8) -> bool {
    if !failed.is_null() {
        // SAFETY: non-null `failed` points at a byte the caller owns.
        unsafe { *failed = 1 };
    }
    guard(false, || {
        test_panic_point();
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
        test_panic_point();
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
        test_panic_point();
        // SAFETY: as above.
        unsafe { record_c("Steam_NotifyMissingInterface", version) };
    })
}

/// `void Steam_ReleaseThreadLocalMemory(bool thread_exit)`: nothing held.
/// The flag is read as a byte.
#[unsafe(no_mangle)]
pub extern "C" fn Steam_ReleaseThreadLocalMemory(_thread_exit: u8) {
    guard((), test_panic_point)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    /// Tests that touch the log or the panic hook run one at a time.
    static SERIAL: Mutex<()> = Mutex::new(());

    fn with_log<T>(f: impl FnOnce(&std::path::Path) -> T) -> T {
        let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("sc.log");
        *TEST_LOG.lock().unwrap() = Some(log.clone());
        if let Ok(mut s) = SEEN.lock() {
            *s = None;
        }
        let r = f(&log);
        *TEST_LOG.lock().unwrap() = None;
        r
    }

    /// P1 "answers nothing": null for every kind of input, return code
    /// set to IFACE_FAILED when given, every other export answers nothing,
    /// and each distinct call is logged once.
    #[test]
    fn create_interface_answers_nothing_and_logs() {
        with_log(|log| {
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
                // A null return-code pointer is allowed; a repeat is not logged again.
                // SAFETY: as above.
                assert!(unsafe { CreateInterface(*p, std::ptr::null_mut()) }.is_null());
            }
            let mut failed: u8 = 0;
            // SAFETY: null buffer is never written; failed is writable.
            assert!(!unsafe { Steam_GetAPICallResult(1, 2, std::ptr::null_mut(), 0, 0, &mut failed) });
            assert_eq!(failed, 1);
            assert!(!Steam_BGetCallback(1, std::ptr::null_mut(), std::ptr::null_mut()));
            assert!(!Steam_FreeLastCallback(1));
            // SAFETY: valid C strings.
            assert!(!unsafe { Steam_IsKnownInterface(names[0].as_ptr()) });
            unsafe { Steam_NotifyMissingInterface(1, names[3].as_ptr()) };
            Steam_ReleaseThreadLocalMemory(0xFE);
            let text = std::fs::read_to_string(log).unwrap();
            let parsed: Vec<_> = text.lines().map(|l| parse_line(l).expect(l)).collect();
            let args: Vec<Option<&str>> = parsed.iter().map(|(_, a)| a.as_deref()).collect();
            assert_eq!(args, [Some("SteamClient020"), Some(""), Some("-"), Some("with space"), Some("S\\xffA"), None, Some("SteamClient020"), Some("with space")]);
            let fns: Vec<&str> = parsed.iter().map(|(f, _)| f.as_str()).collect();
            assert_eq!(fns[5..], ["CreateInterface", "Steam_IsKnownInterface", "Steam_NotifyMissingInterface"]);
        });
    }

    /// P2 "never unwinds": with every exported body made to panic, each
    /// export still returns its "nothing" value (and sets its out
    /// parameters first).
    #[test]
    fn every_export_is_guarded() {
        with_log(|_| {
            PANIC_INSIDE.store(true, std::sync::atomic::Ordering::SeqCst);
            let prev = std::panic::take_hook();
            std::panic::set_hook(Box::new(|_| {}));
            let name = CString::new("SteamClient017").unwrap();
            let r = std::panic::catch_unwind(|| {
                let mut rc: c_int = -7;
                // SAFETY: valid C string; writable out parameters.
                assert!(unsafe { CreateInterface(name.as_ptr(), &mut rc) }.is_null());
                assert_eq!(rc, IFACE_FAILED);
                assert!(!Steam_BGetCallback(1, std::ptr::null_mut(), std::ptr::null_mut()));
                assert!(!Steam_FreeLastCallback(1));
                let mut failed: u8 = 0;
                assert!(!unsafe { Steam_GetAPICallResult(1, 2, std::ptr::null_mut(), 0, 0, &mut failed) });
                assert_eq!(failed, 1);
                assert!(!unsafe { Steam_IsKnownInterface(name.as_ptr()) });
                unsafe { Steam_NotifyMissingInterface(1, name.as_ptr()) };
                Steam_ReleaseThreadLocalMemory(1);
            });
            std::panic::set_hook(prev);
            PANIC_INSIDE.store(false, std::sync::atomic::Ordering::SeqCst);
            assert!(r.is_ok(), "a panic escaped an exported function");
            assert!(!guard(false, || panic!("boom")));
            assert_eq!(guard(3, || 4), 4);
        });
    }

    /// P3 "log round-trip": every string comes back exactly; nothing
    /// written can be read as two lines or as a different call.
    #[test]
    fn log_lines_round_trip() {
        let samples = [
            "SteamClient020", "", "-", " ", "a b", "\\", "\\e", "x\ny", "x\r\ny", "\t", "\\s", "-x", "STEAMAPPS_INTERFACE_VERSION008", "ü",
            "a\u{1b}b", "a\u{85}b", "a\u{2028}b", "\u{7f}", "\\u{41};",
        ];
        for f in FUNCTIONS {
            for s in samples {
                let line = format_line(f, Some(s));
                assert!(!line.chars().any(|c| c.is_control() || c == '\u{2028}' || c == '\u{2029}'), "{line:?}");
                assert_eq!(parse_line(&line), Some((f.to_owned(), Some(s.to_owned()))), "{f} {s:?} -> {line:?}");
            }
            assert_eq!(parse_line(&format_line(f, None)), Some((f.to_owned(), None)));
        }
        for bad in ["", "CreateInterface", "Nope x", "CreateInterface a b", "CreateInterface \\q", "CreateInterface x\\", "CreateInterface \\u{zz};", "CreateInterface \\u{41}", "CreateInterface a\u{1b}"] {
            assert_eq!(parse_line(bad), None, "{bad:?}");
        }
    }

    /// One write per line: many threads appending never glue lines.
    #[test]
    fn concurrent_lines_stay_whole() {
        with_log(|log| {
            std::thread::scope(|s| {
                for t in 0..8 {
                    s.spawn(move || {
                        for i in 0..200 {
                            record("CreateInterface", Some(&format!("Iface{t}_{i}")));
                        }
                    });
                }
            });
            let text = std::fs::read_to_string(log).unwrap();
            assert_eq!(text.lines().count(), 8 * 200);
            assert!(text.lines().all(|l| parse_line(l).is_some()), "a line was glued or cut");
        });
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
