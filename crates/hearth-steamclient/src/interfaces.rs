//! Interface objects handed to the bridge and to games, and the methods
//! Hearth answers for real.
//!
//! An object is one pointer to a vtable (Itanium C++ ABI). A virtual
//! destructor (16 interfaces: HTMLSurface, NetworkingSockets,
//! NetworkingUtils) is two slots, complete and deleting, where it is
//! declared; the generator emits both. Each version's vtable is built on
//! first request from [`crate::generated`]: every slot is its logging stub
//! unless [`implemented`] has a real method for that interface family,
//! method name **and** exact signature. Objects live for the whole process.
//!
//! What the real methods answer comes from [`crate::session`], which Hearth
//! writes after Valve confirmed ownership. Ownership is only ever "yes" for
//! apps in that file.

use crate::session;
use crate::stubs::Slot;
use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ret {
    Int,
    /// `const char *`: never null.
    Str,
    Float,
    Pair,
    /// Returned through memory; the struct's size in bytes.
    Sret(usize),
}

#[derive(Debug)]
pub struct Method {
    pub name: &'static str,
    pub ret: Ret,
    pub sig: &'static str,
}

#[derive(Debug)]
pub struct Iface {
    pub family: &'static str,
    pub version: &'static str,
    pub methods: &'static [Method],
}

/// The interface with this version string (`"SteamUtils009"`, …).
pub fn index_of(version: &str) -> Option<usize> {
    crate::generated::IFACES.iter().position(|i| i.version == version)
}

/// A C++ object: just its vtable pointer.
#[repr(C)]
struct Object {
    vtable: *const Slot,
}

/// Objects made so far, by interface index (addresses as usize: Sync).
static OBJECTS: Mutex<Option<HashMap<usize, usize>>> = Mutex::new(None);

/// The vtable for interface `i`: real methods where Hearth has them.
pub fn vtable(i: usize) -> Vec<Slot> {
    let iface = &crate::generated::IFACES[i];
    iface
        .methods
        .iter()
        .enumerate()
        .map(|(s, m)| implemented(iface.family, m.name, m.sig).unwrap_or(crate::generated::STUBS[i][s]))
        .collect()
}

/// The object for interface version `version` (same object every time),
/// or null if no Steam SDK has that version.
pub fn object_for(version: &str) -> *mut c_void {
    let Some(i) = index_of(version) else {
        return std::ptr::null_mut();
    };
    let Ok(mut map) = OBJECTS.lock() else {
        return std::ptr::null_mut();
    };
    let map = map.get_or_insert_with(HashMap::new);
    let addr = *map.entry(i).or_insert_with(|| {
        let vt: &'static [Slot] = Box::leak(vtable(i).into_boxed_slice());
        Box::leak(Box::new(Object { vtable: vt.as_ptr() })) as *mut Object as usize
    });
    addr as *mut c_void
}

// ---------------------------------------------------------------- answers

fn answer(what: &str) {
    crate::record("Answer", Some(what));
}

/// The session's string, or a fixed empty one (pointers stay valid).
fn session_str(f: impl Fn(&session::Session) -> *const c_char) -> *const c_char {
    static EMPTY: &CStr = c"";
    match session_static() {
        Some(s) => f(s),
        None => EMPTY.as_ptr(),
    }
}

/// The session kept for the whole process, so returned `const char *`
/// pointers never dangle.
fn session_static() -> Option<&'static session::Session> {
    #[cfg(test)]
    {
        // Tests change the session; leak each one they read.
        return session::current().map(|s| &*Box::leak(Box::new(s)));
    }
    #[allow(unreachable_code)]
    {
        static KEEP: std::sync::OnceLock<Option<session::Session>> = std::sync::OnceLock::new();
        KEEP.get_or_init(session::current).as_ref()
    }
}

fn owns(appid: u32) -> bool {
    session_static().is_some_and(|s| s.owns(appid))
}

// ISteamClient

extern "C" fn create_steam_pipe(_this: *mut c_void) -> i32 {
    crate::guard(0, || {
        answer("ISteamClient::CreateSteamPipe");
        1
    })
}
extern "C" fn release_steam_pipe(_this: *mut c_void, _pipe: i32) -> i8 {
    crate::guard(0, || 1)
}
extern "C" fn connect_to_global_user(_this: *mut c_void, pipe: i32) -> i32 {
    crate::guard(0, || {
        answer("ISteamClient::ConnectToGlobalUser");
        // Only Hearth's pipe, and only when Hearth set up this launch.
        if pipe == 1 && session_static().is_some() { 1 } else { 0 }
    })
}
extern "C" fn release_user(_this: *mut c_void, _pipe: i32, _user: i32) {}
extern "C" fn no_op(_this: *mut c_void) {}
extern "C" fn zero_u32(_this: *mut c_void) -> u32 {
    0
}
extern "C" fn false_i8(_this: *mut c_void) -> i8 {
    0
}
extern "C" fn ignore_ptr(_this: *mut c_void, _p: *mut c_void) {}

/// What each `GetISteamXxx` getter may hand out: the family of its name
/// (`GetISteamUser` → `ISteamUser`); "" = `GetISteamGenericInterface`, any.
pub const GETTER_FAMILIES: [&str; 31] = [
    "", "ISteamAppList", "ISteamApps", "ISteamBilling", "ISteamContentServer", "ISteamController", "ISteamFriends", "ISteamGameSearch",
    "ISteamGameServer", "ISteamGameServerStats", "ISteamHTMLSurface", "ISteamHTTP", "ISteamInput", "ISteamInventory", "ISteamMasterServerUpdater",
    "ISteamMatchmaking", "ISteamMatchmakingServers", "ISteamMusic", "ISteamMusicRemote", "ISteamNetworking", "ISteamParentalSettings", "ISteamParties",
    "ISteamRemotePlay", "ISteamRemoteStorage", "ISteamScreenshots", "ISteamUGC", "ISteamUnifiedMessages", "ISteamUser", "ISteamUserStats",
    "ISteamUtils", "ISteamVideo",
];

/// The getter's family index (name without `Get`; the generic getter is 0).
pub fn getter_family(name: &str) -> Option<usize> {
    if name == "GetISteamGenericInterface" {
        return Some(0);
    }
    // Steamworks renamed some old getters `DEPRECATED_GetISteamXxx`; they
    // still hand out their interface (GreedFall asks for UnifiedMessages).
    let fam = name.strip_prefix("DEPRECATED_").unwrap_or(name).strip_prefix("Get")?;
    GETTER_FAMILIES.iter().position(|f| !f.is_empty() && *f == fam)
}

/// The object a getter may hand out: Hearth's pipe (1) and user (1, or 0 =
/// "no user", which newer steam_api passes for user-independent interfaces
/// such as Utils), and a version of the getter's own family.
pub fn get_checked(family: &str, user: i32, pipe: i32, version: Option<&str>) -> *mut c_void {
    crate::record("Get", version);
    let v = version.unwrap_or("-");
    if pipe != 1 || !(user == 0 || user == 1) {
        crate::record("Refused", Some(&format!("{v} pipe={pipe} user={user}")));
        return std::ptr::null_mut();
    }
    let Some(i) = version.and_then(index_of) else { return std::ptr::null_mut() };
    let iface = &crate::generated::IFACES[i];
    if !family.is_empty() && iface.family != family {
        crate::record("Refused", Some(&format!("{v} not an {family}")));
        return std::ptr::null_mut();
    }
    // ISteamUserStats without RequestCurrentStats (013+): Steam fetches the
    // game's stats by itself.
    if iface.family == "ISteamUserStats" && !iface.methods.iter().any(|m| m.name == "RequestCurrentStats") {
        crate::stats_methods::auto_fetch_once();
    }
    object_for(v)
}

/// `GetISteamXxx(user, pipe, version)`; `F` indexes [`GETTER_FAMILIES`].
///
/// # Safety
/// `version` is null or a C string.
unsafe extern "C" fn get_iface_user_pipe<const F: usize>(_this: *mut c_void, user: i32, pipe: i32, version: *const c_char) -> *mut c_void {
    crate::guard(std::ptr::null_mut(), || {
        // SAFETY: caller's contract.
        let v = unsafe { crate::c_text(version) };
        get_checked(GETTER_FAMILIES[F], user, pipe, v.as_deref())
    })
}

/// `GetISteamUtils(pipe, version)`.
///
/// # Safety
/// `version` is null or a C string.
unsafe extern "C" fn get_iface_pipe(_this: *mut c_void, pipe: i32, version: *const c_char) -> *mut c_void {
    crate::guard(std::ptr::null_mut(), || {
        // SAFETY: caller's contract.
        let v = unsafe { crate::c_text(version) };
        get_checked("ISteamUtils", 0, pipe, v.as_deref())
    })
}

type GetUp = unsafe extern "C" fn(*mut c_void, i32, i32, *const c_char) -> *mut c_void;

macro_rules! getter_slots {
    ($($i:literal)*) => {
        fn getter_slot(f: usize) -> Option<Slot> {
            match f {
                $($i => Some(slot!(get_iface_user_pipe::<$i> as GetUp, GetUp)),)*
                _ => None,
            }
        }
    };
}

// ISteamUtils

extern "C" fn get_app_id(_this: *mut c_void) -> u32 {
    crate::guard(0, || {
        answer("ISteamUtils::GetAppID");
        session_static().map_or(0, |s| s.appid)
    })
}
extern "C" fn get_ui_language(_this: *mut c_void) -> *const c_char {
    crate::guard(std::ptr::null(), || session_str(|s| s.language.as_ptr()))
}
extern "C" fn get_ip_country(_this: *mut c_void) -> *const c_char {
    crate::guard(std::ptr::null(), || session_str(|s| s.country.as_ptr()))
}
extern "C" fn get_connected_universe(_this: *mut c_void) -> u32 {
    // k_EUniversePublic.
    crate::guard(0, || if session_static().is_some() { 1 } else { 0 })
}
extern "C" fn get_server_real_time(_this: *mut c_void) -> u32 {
    crate::guard(0, || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(0))
}

// ISteamApps

extern "C" fn b_is_subscribed(_this: *mut c_void) -> i8 {
    crate::guard(0, || {
        answer("ISteamApps::BIsSubscribed");
        i8::from(session_static().is_some_and(|s| s.owns(s.appid)))
    })
}
extern "C" fn b_is_subscribed_app(_this: *mut c_void, appid: u32) -> i8 {
    crate::guard(0, || {
        answer("ISteamApps::BIsSubscribedApp");
        i8::from(owns(appid))
    })
}
extern "C" fn b_is_app_installed(_this: *mut c_void, appid: u32) -> i8 {
    // Only the running game; anti-cheat runtimes and others: no.
    crate::guard(0, || i8::from(session_static().is_some_and(|s| s.appid == appid && s.owns(appid) && s.install_dir.is_some())))
}
/// `BIsDlcInstalled`: Valve confirmed the DLC this launch and its content
/// is on disk.
extern "C" fn b_is_dlc_installed(_this: *mut c_void, appid: u32) -> i8 {
    crate::guard(0, || {
        answer("ISteamApps::BIsDlcInstalled");
        i8::from(appid != 0 && session_static().is_some_and(|s| s.appid != appid && s.owns(appid) && s.dlc_installed.contains(&appid)))
    })
}

extern "C" fn get_game_language(_this: *mut c_void) -> *const c_char {
    crate::guard(std::ptr::null(), || session_str(|s| s.language.as_ptr()))
}
extern "C" fn get_game_languages(_this: *mut c_void) -> *const c_char {
    crate::guard(std::ptr::null(), || session_str(|s| s.languages.as_ptr()))
}
extern "C" fn zero_i32(_this: *mut c_void) -> i32 {
    0
}
extern "C" fn get_app_build_id(_this: *mut c_void) -> i32 {
    crate::guard(0, || session_static().map_or(0, |s| s.build_id))
}

/// Copies the running game's install folder into `buf` (with its NUL);
/// returns the length without the NUL, 0 for other apps or a too-small
/// buffer.
///
/// # Safety
/// `buf` points at `len` writable bytes (or len is 0).
unsafe extern "C" fn get_app_install_dir(_this: *mut c_void, appid: u32, buf: *mut c_char, len: u32) -> u32 {
    crate::guard(0, || {
        let Some(s) = session_static().filter(|s| s.appid == appid && s.owns(appid)) else {
            return 0;
        };
        let Some(dir) = &s.install_dir else { return 0 };
        let bytes = dir.as_bytes_with_nul();
        if buf.is_null() || (len as usize) < bytes.len() {
            return 0;
        }
        // SAFETY: buf has len >= bytes.len() writable bytes.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr().cast::<c_char>(), buf, bytes.len()) };
        (bytes.len() - 1) as u32
    })
}

// ISteamUser

extern "C" fn get_h_steam_user(_this: *mut c_void) -> i32 {
    crate::guard(0, || if session_static().is_some() { 1 } else { 0 })
}
/// "Logged on to Steam right now?" Only when Valve confirmed this launch
/// (`online` in the session) and the live link says Hearth is connected to
/// Valve now.
extern "C" fn b_logged_on(_this: *mut c_void) -> i8 {
    crate::guard(0, || i8::from(session_static().is_some_and(|s| s.online) && crate::link::online()))
}
extern "C" fn get_steam_id(_this: *mut c_void) -> u64 {
    crate::guard(0, || {
        answer("ISteamUser::GetSteamID");
        session_static().map_or(0, |s| s.steam_id)
    })
}

// ISteamAppTicket

/// Where the parts of Valve's ownership ticket are: (SteamID offset, app id
/// offset, signature offset, signature length). Valve's layout: u32 length
/// of the signed part (counting itself), u32 version, u64 SteamID at 8,
/// u32 app id at 16, …; the signature follows the signed part. `None` when
/// the ticket is not that shape or is not for `appid` and `steam_id`.
pub fn ticket_parts(t: &[u8], appid: u32, steam_id: u64) -> Option<(u32, u32, u32, u32)> {
    let len = u32::from_le_bytes(t.get(..4)?.try_into().ok()?) as usize;
    if len < 20 || len > t.len() {
        return None;
    }
    let sid = u64::from_le_bytes(t.get(8..16)?.try_into().ok()?);
    let app = u32::from_le_bytes(t.get(16..20)?.try_into().ok()?);
    (sid == steam_id && app == appid).then_some((8, 16, len as u32, (t.len() - len) as u32))
}

/// `GetAppOwnershipTicketData(appid, buf, len, *appid_off, *steamid_off,
/// *sig_off, *sig_len)`: copies Valve's signed ownership ticket for the
/// launched app (fetched by Hearth at launch) and says where its parts are;
/// returns its size. 0 for any other app, no ticket, or a small buffer.
unsafe extern "C" fn get_app_ownership_ticket_data(_this: *mut c_void, appid: u32, buf: *mut c_void, len: u32, appid_off: *mut u32, sid_off: *mut u32, sig_off: *mut u32, sig_len: *mut u32) -> u32 {
    crate::guard(0, || {
        answer("ISteamAppTicket::GetAppOwnershipTicketData");
        let Some(s) = session_static() else { return 0 };
        if appid != s.appid || !s.owns(appid) {
            return 0;
        }
        let Some(t) = &s.app_ticket else { return 0 };
        let Some((sid, app, sig, sigl)) = ticket_parts(t, appid, s.steam_id) else { return 0 };
        if buf.is_null() || (len as usize) < t.len() {
            return 0;
        }
        // SAFETY: the caller's buffer has `len` bytes; out pointers are
        // the caller's or null.
        unsafe {
            std::ptr::copy_nonoverlapping(t.as_ptr(), buf.cast::<u8>(), t.len());
            for (p, v) in [(appid_off, app), (sid_off, sid), (sig_off, sig), (sig_len, sigl)] {
                if !p.is_null() {
                    p.write(v);
                }
            }
        }
        t.len() as u32
    })
}

// ISteamFriends

/// The account's Steam name as Valve sent it at launch, or "" when Hearth
/// could not ask (Steam never hands a game a null name).
extern "C" fn get_persona_name(_this: *mut c_void) -> *const c_char {
    crate::guard(c"".as_ptr(), || {
        answer("ISteamFriends::GetPersonaName");
        session_str(|s| s.persona_name.as_ref().map_or(c"".as_ptr(), |n| n.as_ptr()))
    })
}

macro_rules! slot {
    ($f:expr, $t:ty) => {
        // SAFETY: the slot is called with the signature `$t`, which matches
        // the method signature checked by `implemented`.
        Slot(unsafe { std::mem::transmute::<$t, unsafe extern "C" fn()>($f) })
    };
}

const GET_UP: &str = "(int32_t, int32_t, const char *)";

getter_slots!(0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30);

/// Hearth's real method for `family::name` with exactly this signature.
pub fn implemented(family: &str, name: &str, sig: &str) -> Option<Slot> {
    type V = extern "C" fn(*mut c_void);
    type U32 = extern "C" fn(*mut c_void) -> u32;
    type I32 = extern "C" fn(*mut c_void) -> i32;
    type I8 = extern "C" fn(*mut c_void) -> i8;
    type Str = extern "C" fn(*mut c_void) -> *const c_char;
    Some(match (family, name, sig) {
        ("ISteamClient", "CreateSteamPipe", "int32_t()") => slot!(create_steam_pipe as I32, I32),
        ("ISteamClient", "BReleaseSteamPipe", "int8_t(int32_t)") => slot!(release_steam_pipe as extern "C" fn(*mut c_void, i32) -> i8, extern "C" fn(*mut c_void, i32) -> i8),
        ("ISteamClient", "ConnectToGlobalUser", "int32_t(int32_t)") => slot!(connect_to_global_user as extern "C" fn(*mut c_void, i32) -> i32, extern "C" fn(*mut c_void, i32) -> i32),
        ("ISteamClient", "ReleaseUser", "void(int32_t, int32_t)") => slot!(release_user as extern "C" fn(*mut c_void, i32, i32), extern "C" fn(*mut c_void, i32, i32)),
        ("ISteamClient", "GetISteamUtils", "void /*ISteamUtils*/ *(int32_t, const char *)") => {
            slot!(
                get_iface_pipe as unsafe extern "C" fn(*mut c_void, i32, *const c_char) -> *mut c_void,
                unsafe extern "C" fn(*mut c_void, i32, *const c_char) -> *mut c_void
            )
        }
        // Each getter gets its own instance, which only hands out its family.
        ("ISteamClient", n, s) if (n.starts_with("GetISteam") || n.starts_with("DEPRECATED_GetISteam")) && s.ends_with(GET_UP) && s.starts_with("void ") => return getter_family(n).and_then(getter_slot),
        ("ISteamClient" | "ISteamUtils", "RunFrame", "void()") => slot!(no_op as V, V),
        ("ISteamClient" | "ISteamUtils", "GetIPCCallCount", "uint32_t()") => {
            slot!(zero_u32 as U32, U32)
        }
        ("ISteamClient" | "ISteamUtils", "SetWarningMessageHook", _) => slot!(ignore_ptr as extern "C" fn(*mut c_void, *mut c_void), extern "C" fn(*mut c_void, *mut c_void)),
        ("ISteamClient", "Set_SteamAPI_CCheckCallbackRegisteredInProcess", _) => slot!(ignore_ptr as extern "C" fn(*mut c_void, *mut c_void), extern "C" fn(*mut c_void, *mut c_void)),
        ("ISteamClient", "BShutdownIfAllPipesClosed", "int8_t()") => slot!(false_i8 as I8, I8),
        ("ISteamUtils", "GetAppID", "uint32_t()") => slot!(get_app_id as U32, U32),
        ("ISteamUtils", "GetSteamUILanguage", "const char *()") => {
            slot!(get_ui_language as Str, Str)
        }
        ("ISteamUtils", "GetIPCountry", "const char *()") => slot!(get_ip_country as Str, Str),
        ("ISteamUtils", "GetConnectedUniverse", "uint32_t()") => {
            slot!(get_connected_universe as U32, U32)
        }
        ("ISteamUtils", "GetServerRealTime", "uint32_t()") => {
            slot!(get_server_real_time as U32, U32)
        }
        ("ISteamUtils", "GetSecondsSinceAppActive" | "GetSecondsSinceComputerActive", "uint32_t()") => slot!(zero_u32 as U32, U32),
        ("ISteamUtils", "IsOverlayEnabled" | "IsSteamRunningInVR" | "IsSteamInBigPictureMode" | "BOverlayNeedsPresent", "int8_t()") => slot!(false_i8 as I8, I8),
        ("ISteamApps", "BIsSubscribed", "int8_t()") => slot!(b_is_subscribed as I8, I8),
        ("ISteamApps", "BIsSubscribedApp", "int8_t(uint32_t)") => slot!(b_is_subscribed_app as extern "C" fn(*mut c_void, u32) -> i8, extern "C" fn(*mut c_void, u32) -> i8),
        ("ISteamApps", "BIsAppInstalled", "int8_t(uint32_t)") => slot!(b_is_app_installed as extern "C" fn(*mut c_void, u32) -> i8, extern "C" fn(*mut c_void, u32) -> i8),
        ("ISteamApps", "BIsDlcInstalled", "int8_t(uint32_t)") => slot!(b_is_dlc_installed as extern "C" fn(*mut c_void, u32) -> i8, extern "C" fn(*mut c_void, u32) -> i8),
        ("ISteamApps", "BIsLowViolence" | "BIsCybercafe" | "BIsVACBanned" | "BIsSubscribedFromFreeWeekend" | "BIsSubscribedFromFamilySharing", "int8_t()") => slot!(false_i8 as I8, I8),
        ("ISteamApps", "GetCurrentGameLanguage", "const char *()") => {
            slot!(get_game_language as Str, Str)
        }
        ("ISteamApps", "GetAvailableGameLanguages", "const char *()") => {
            slot!(get_game_languages as Str, Str)
        }
        ("ISteamApps", "GetDLCCount", "int32_t()") => slot!(zero_i32 as I32, I32),
        ("ISteamApps", "GetAppBuildId", "int32_t()") => slot!(get_app_build_id as I32, I32),
        ("ISteamApps", "GetAppInstallDir", "uint32_t(uint32_t, char *, uint32_t)") => {
            slot!(
                get_app_install_dir as unsafe extern "C" fn(*mut c_void, u32, *mut c_char, u32) -> u32,
                unsafe extern "C" fn(*mut c_void, u32, *mut c_char, u32) -> u32
            )
        }
        ("ISteamApps", "GetAppOwner", "CSteamID()") | ("ISteamUser", "GetSteamID", "CSteamID()") => slot!(get_steam_id as extern "C" fn(*mut c_void) -> u64, extern "C" fn(*mut c_void) -> u64),
        ("ISteamUser", "GetHSteamUser", "int32_t()") => slot!(get_h_steam_user as I32, I32),
        ("ISteamUser", "BLoggedOn", "int8_t()") => slot!(b_logged_on as I8, I8),
        ("ISteamFriends", "GetPersonaName", "const char *()") => slot!(get_persona_name as Str, Str),
        ("ISteamAppTicket", "GetAppOwnershipTicketData", "uint32_t(uint32_t, void *, uint32_t, uint32_t *, uint32_t *, uint32_t *, uint32_t *)") => {
            type T = unsafe extern "C" fn(*mut c_void, u32, *mut c_void, u32, *mut u32, *mut u32, *mut u32, *mut u32) -> u32;
            slot!(get_app_ownership_ticket_data as T, T)
        }
        _ => return crate::stats_methods::implemented(family, name, sig).or_else(|| crate::auth_methods::implemented(family, name, sig)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generated::{IFACES, STUBS};
    use std::ffi::CString;

    /// The method names of an interface in vtable order.
    fn names(version: &str) -> Vec<&'static str> {
        IFACES[index_of(version).unwrap()].methods.iter().map(|m| m.name).collect()
    }

    /// gen-tables-match: the generated tables are Proton's, in order.
    #[test]
    fn generated_tables_match_proton() {
        assert_eq!((crate::generated::IFACE_COUNT, crate::generated::METHOD_COUNT), (212, 6571));
        // Slot counts read from the header by a separate awk script
        // (gen/slot-counts.txt: every `virtual` line, destructors twice).
        let counts: std::collections::HashMap<&str, usize> =
            include_str!("../gen/slot-counts.txt").lines().map(|l| l.split_once(' ').unwrap()).map(|(k, v)| (k, v.parse().unwrap())).collect();
        assert_eq!(counts.len(), IFACES.len());
        for i in IFACES.iter() {
            assert_eq!(Some(&i.methods.len()), counts.get(format!("{}_{}", i.family, i.version).as_str()), "{}", i.version);
        }
        assert_eq!(crate::generated::OFFSET[1], IFACES[0].methods.len());
        // Virtual destructors: two slots where declared (header line 26 of
        // SteamNetworkingUtils004, the first line of the HTMLSurface ones).
        let nu = names("SteamNetworkingUtils004");
        assert_eq!((nu.len(), nu[24], nu[25], nu[26]), (27, "SteamNetworkingIdentity_ParseString", "~destructor (complete)", "~destructor (deleting)"));
        let html = names("STEAMHTMLSURFACE_INTERFACE_VERSION_005");
        assert_eq!((html[0], html[1], html[2]), ("~destructor (complete)", "~destructor (deleting)", "Init"));
        let dtors: usize = IFACES.iter().map(|i| i.methods.iter().filter(|m| m.name.starts_with('~')).count()).sum();
        assert_eq!(dtors, 32);
        let mut versions: Vec<&str> = IFACES.iter().map(|i| i.version).collect();
        versions.sort_unstable();
        let n = versions.len();
        versions.dedup();
        assert_eq!(versions.len(), n, "a version string appears twice");
        assert!(IFACES.iter().all(|i| !i.methods.is_empty()));
        for (i, iface) in IFACES.iter().enumerate() {
            assert_eq!(STUBS[i].len(), iface.methods.len(), "{}", iface.version);
        }
        // Copied from unix_private_generated.h (proton_10.0).
        assert_eq!(
            names("SteamClient017"),
            [
                "CreateSteamPipe",
                "BReleaseSteamPipe",
                "ConnectToGlobalUser",
                "CreateLocalUser",
                "ReleaseUser",
                "GetISteamUser",
                "GetISteamGameServer",
                "SetLocalIPBinding",
                "GetISteamFriends",
                "GetISteamUtils",
                "GetISteamMatchmaking",
                "GetISteamMatchmakingServers",
                "GetISteamGenericInterface",
                "GetISteamUserStats",
                "GetISteamGameServerStats",
                "GetISteamApps",
                "GetISteamNetworking",
                "GetISteamRemoteStorage",
                "GetISteamScreenshots",
                "RunFrame",
                "GetIPCCallCount",
                "SetWarningMessageHook",
                "BShutdownIfAllPipesClosed",
                "GetISteamHTTP",
                "DEPRECATED_GetISteamUnifiedMessages",
                "GetISteamController",
                "GetISteamUGC",
                "GetISteamAppList",
                "GetISteamMusic",
                "GetISteamMusicRemote",
                "GetISteamHTMLSurface",
                "DEPRECATED_Set_SteamAPI_CPostAPIResultInProcess",
                "DEPRECATED_Remove_SteamAPI_CPostAPIResultInProcess",
                "Set_SteamAPI_CCheckCallbackRegisteredInProcess",
                "GetISteamInventory",
                "GetISteamVideo",
                "GetISteamParentalSettings"
            ]
        );
        let utils = names("SteamUtils009");
        assert_eq!((utils.len(), utils[9], utils[23], utils[33]), (34, "GetAppID", "GetSteamUILanguage", "GetIPv6ConnectivityState"));
        let apps = names("STEAMAPPS_INTERFACE_VERSION008");
        assert_eq!(
            (apps.len(), apps[0], apps[6], apps[18], apps[19], apps[32]),
            (33, "BIsSubscribed", "BIsSubscribedApp", "GetAppInstallDir", "BIsAppInstalled", "SetActiveBeta")
        );
        let m = &IFACES[index_of("STEAMAPPS_INTERFACE_VERSION008").unwrap()].methods[20];
        assert_eq!((m.name, m.ret, m.sig), ("GetAppOwner", Ret::Int, "CSteamID()"));
    }

    /// stub-identity: every one of the 6539 stubs logs exactly its own
    /// `<version>::<method>`, returns nothing of its kind, and an sret stub
    /// hands back the hidden pointer.
    #[test]
    fn every_stub_names_itself() {
        crate::with_log(|log| {
            let mut buf = [0u8; 64];
            for (i, iface) in IFACES.iter().enumerate() {
                for (s, m) in iface.methods.iter().enumerate() {
                    let raw = STUBS[i][s].0;
                    // SAFETY: each stub ignores its arguments and returns the kind it was generated for.
                    unsafe {
                        match m.ret {
                            Ret::Int => assert_eq!(std::mem::transmute::<unsafe extern "C" fn(), extern "C" fn() -> u64>(raw)(), 0),
                            Ret::Str => {
                                let p = std::mem::transmute::<unsafe extern "C" fn(), extern "C" fn() -> *const std::ffi::c_char>(raw)();
                                assert!(!p.is_null(), "{}::{} returned null text", iface.version, m.name);
                                assert_eq!(CStr::from_ptr(p).to_bytes(), b"");
                            }
                            Ret::Float => assert_eq!(std::mem::transmute::<unsafe extern "C" fn(), extern "C" fn() -> f32>(raw)(), 0.0),
                            Ret::Pair => {
                                let p = std::mem::transmute::<unsafe extern "C" fn(), extern "C" fn() -> crate::stubs::Pair>(raw)();
                                assert_eq!((p.0, p.1), (0, 0));
                            }
                            Ret::Sret(n) => {
                                buf.fill(0xAA);
                                let want = buf.as_mut_ptr().cast::<c_void>();
                                assert_eq!(std::mem::transmute::<unsafe extern "C" fn(), extern "C" fn(*mut c_void) -> *mut c_void>(raw)(want), want);
                                assert!(buf[..n].iter().all(|&b| b == 0), "{}::{} left the struct unwritten", iface.version, m.name);
                                assert!(buf[n..].iter().all(|&b| b == 0xAA), "{}::{} wrote past its struct", iface.version, m.name);
                            }
                        }
                    }
                }
            }
            let text = std::fs::read_to_string(log).unwrap();
            let got: Vec<String> = text.lines().map(|l| crate::parse_line(l).unwrap()).map(|(f, a)| format!("{f} {}", a.unwrap())).collect();
            let want: Vec<String> = IFACES.iter().flat_map(|i| i.methods.iter().map(move |m| format!("Call {}::{}", i.version, m.name))).collect();
            // A method name can repeat within an interface (overloads); the log keeps each line once.
            let mut uniq = Vec::new();
            for w in want {
                if !uniq.contains(&w) {
                    uniq.push(w);
                }
            }
            assert_eq!(got.len(), uniq.len());
            assert_eq!(got, uniq);
        });
    }

    /// vtable-swap: a slot gets Hearth's method only for an exact
    /// family + name + signature match; everything else stays its stub.
    #[test]
    fn real_methods_only_on_exact_signatures() {
        for (i, iface) in IFACES.iter().enumerate() {
            let vt = vtable(i);
            for (s, m) in iface.methods.iter().enumerate() {
                match implemented(iface.family, m.name, m.sig) {
                    Some(slot) => assert_eq!(vt[s].0 as usize, slot.0 as usize),
                    None => assert_eq!(vt[s].0 as usize, STUBS[i][s].0 as usize, "{}::{}", iface.version, m.name),
                }
            }
        }
        assert!(implemented("ISteamApps", "GetAppInstallDir", "uint32_t(uint32_t, char *, uint32_t)").is_some());
        assert!(implemented("ISteamApps", "GetAppInstallDir", "int32_t(uint32_t, char *, int32_t)").is_none());
        assert!(implemented("ISteamGameServer", "GetSteamID", "CSteamID()").is_none());
        assert!(implemented("ISteamUser", "GetSteamID", "uint64_t()").is_none());
        // A different argument list or return never gets the real method.
        assert!(implemented("ISteamClient", "GetISteamUtils", "void /*ISteamUtils*/ *(const char *)").is_none());
        assert!(implemented("ISteamClient", "GetISteamUser", "void /*ISteamUser*/ *(int32_t, const char *)").is_none());
        assert!(implemented("ISteamClient", "GetISteamUser", "int32_t(int32_t, int32_t, const char *)").is_none());
        // The bridge's own start-up path is answered for real.
        let i = index_of("SteamClient017").unwrap();
        let vt = vtable(i);
        for name in ["CreateSteamPipe", "ConnectToGlobalUser", "GetISteamUtils", "GetISteamApps", "BReleaseSteamPipe"] {
            let s = IFACES[i].methods.iter().position(|m| m.name == name).unwrap();
            assert_ne!(vt[s].0 as usize, STUBS[i][s].0 as usize, "{name}");
        }
    }

    unsafe fn method<T: Copy>(obj: *mut c_void, version: &str, name: &str) -> T {
        let i = index_of(version).unwrap();
        let s = IFACES[i].methods.iter().position(|m| m.name == name).unwrap();
        // SAFETY: obj is an Object from object_for(version); slot s exists.
        let vt = unsafe { *(obj as *const *const Slot) };
        let slot = unsafe { *vt.add(s) };
        assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<Slot>());
        unsafe { std::mem::transmute_copy::<Slot, T>(&slot) }
    }

    /// objects: same version → same object; unknown → null; CreateInterface
    /// says OK only with an object.
    #[test]
    fn objects_and_create_interface() {
        crate::with_log(|_| {
            let a = object_for("SteamUtils009");
            assert!(!a.is_null());
            assert_eq!(a, object_for("SteamUtils009"));
            assert_ne!(a, object_for("SteamUtils010"));
            assert!(object_for("SteamUtils999").is_null());
            // Exact versions only: no prefixes, no longer names, no case games.
            for v in ["SteamUtils", "SteamUtils0090", "steamutils009", "SteamUtils009 ", ""] {
                assert!(object_for(v).is_null(), "{v:?}");
                let c = CString::new(v).unwrap();
                // SAFETY: valid C string.
                assert!(!unsafe { crate::Steam_IsKnownInterface(c.as_ptr()) }, "{v:?}");
            }
            let known = CString::new("SteamUtils009").unwrap();
            // SAFETY: valid C string.
            assert!(unsafe { crate::Steam_IsKnownInterface(known.as_ptr()) });
            let mut rc = -1;
            let name = CString::new("SteamClient017").unwrap();
            // SAFETY: valid C string, writable rc.
            let c = unsafe { crate::CreateInterface(name.as_ptr(), &mut rc) };
            assert_eq!((c, rc), (object_for("SteamClient017"), crate::IFACE_OK));
            let bad = CString::new("SteamClient999").unwrap();
            // SAFETY: as above.
            assert!(unsafe { crate::CreateInterface(bad.as_ptr(), &mut rc) }.is_null());
            assert_eq!(rc, crate::IFACE_FAILED);
        });
    }

    type U32Fn = extern "C" fn(*mut c_void, u32) -> i8;

    /// ownership: the DRM answer is "yes" only for apps Valve confirmed in
    /// this launch's session; no session, wrong app, app 0 → "no".
    /// Walks the bridge's real start-up path through vtables.
    #[test]
    fn ownership_answers_come_only_from_the_session() {
        crate::with_log(|_| unsafe {
            let client = object_for("SteamClient017");
            let create: extern "C" fn(*mut c_void) -> i32 = method(client, "SteamClient017", "CreateSteamPipe");
            let connect: extern "C" fn(*mut c_void, i32) -> i32 = method(client, "SteamClient017", "ConnectToGlobalUser");
            let get_apps: unsafe extern "C" fn(*mut c_void, i32, i32, *const c_char) -> *mut c_void = method(client, "SteamClient017", "GetISteamApps");
            let get_user: unsafe extern "C" fn(*mut c_void, i32, i32, *const c_char) -> *mut c_void = method(client, "SteamClient017", "GetISteamUser");
            let get_utils: unsafe extern "C" fn(*mut c_void, i32, *const c_char) -> *mut c_void = method(client, "SteamClient017", "GetISteamUtils");
            let v_apps = CString::new("STEAMAPPS_INTERFACE_VERSION008").unwrap();
            let v_user = CString::new("SteamUser021").unwrap();
            let v_utils = CString::new("SteamUtils009").unwrap();

            // No session: no user, nothing owned, no SteamID.
            let pipe = create(client);
            assert_eq!(pipe, 1);
            assert_eq!(connect(client, pipe), 0);
            let apps = get_apps(client, 1, pipe, v_apps.as_ptr());
            let sub: extern "C" fn(*mut c_void) -> i8 = method(apps, "STEAMAPPS_INTERFACE_VERSION008", "BIsSubscribed");
            let sub_app: U32Fn = method(apps, "STEAMAPPS_INTERFACE_VERSION008", "BIsSubscribedApp");
            let installed: U32Fn = method(apps, "STEAMAPPS_INTERFACE_VERSION008", "BIsAppInstalled");
            let dir: unsafe extern "C" fn(*mut c_void, u32, *mut c_char, u32) -> u32 = method(apps, "STEAMAPPS_INTERFACE_VERSION008", "GetAppInstallDir");
            let user = get_user(client, 1, pipe, v_user.as_ptr());
            let sid: extern "C" fn(*mut c_void) -> u64 = method(user, "SteamUser021", "GetSteamID");
            let logged: extern "C" fn(*mut c_void) -> i8 = method(user, "SteamUser021", "BLoggedOn");
            let utils = get_utils(client, pipe, v_utils.as_ptr());
            let app_id: extern "C" fn(*mut c_void) -> u32 = method(utils, "SteamUtils009", "GetAppID");
            assert_eq!((sub(apps), sub_app(apps, 2386250), sid(user), logged(user), app_id(utils)), (0, 0, 0, 0, 0));
            // A wrong pipe or user number gets no interface; user 0 ("no
            // user", newer steam_api for user-independent interfaces) does.
            assert!(get_apps(client, 1, 2, v_apps.as_ptr()).is_null());
            assert!(get_apps(client, 2, 1, v_apps.as_ptr()).is_null());
            assert!(get_apps(client, -1, 1, v_apps.as_ptr()).is_null());
            assert_eq!(get_apps(client, 0, 1, v_apps.as_ptr()), apps);
            // A getter only hands out its own family.
            assert!(get_apps(client, 1, pipe, v_user.as_ptr()).is_null());
            assert!(get_user(client, 1, pipe, v_apps.as_ptr()).is_null());
            assert!(get_utils(client, pipe, v_apps.as_ptr()).is_null());
            let generic: unsafe extern "C" fn(*mut c_void, i32, i32, *const c_char) -> *mut c_void = method(client, "SteamClient017", "GetISteamGenericInterface");
            assert_eq!(generic(client, 0, pipe, v_utils.as_ptr()), utils);

            // A session Valve confirmed.
            let s = crate::session::test_sample();
            *crate::session::TEST_SESSION.lock().unwrap() = Some(s.clone());
            assert_eq!(connect(client, pipe), 1);
            assert_eq!(connect(client, 2), 0);
            assert_eq!((sub(apps), sub_app(apps, 2386250), sub_app(apps, 440), sub_app(apps, 0)), (1, 1, 0, 0));
            // Not "logged on": Hearth keeps no live connection during play (yet).
            assert_eq!((sid(user), logged(user), app_id(utils)), (76561198000000001, 0, 2386250));
            // Anti-cheat runtimes (EAC 1826330, BattlEye 1161040) are never "installed".
            assert_eq!((installed(apps, 2386250), installed(apps, 1826330), installed(apps, 1161040)), (1, 0, 0));
            let mut buf = [0 as c_char; 64];
            let n = dir(apps, 2386250, buf.as_mut_ptr(), 64);
            assert_eq!(CStr::from_ptr(buf.as_ptr()).to_str().unwrap(), "/games/It gets so lonely here");
            assert_eq!(n as usize, "/games/It gets so lonely here".len());
            assert_eq!(dir(apps, 2386250, buf.as_mut_ptr(), 5), 0, "too small");
            // Exactly one byte short (no room for the NUL): refused, nothing written.
            let path = "/games/It gets so lonely here";
            let mut exact = vec![0x55 as c_char; path.len() + 8];
            assert_eq!(dir(apps, 2386250, exact.as_mut_ptr(), path.len() as u32), 0);
            assert!(exact.iter().all(|&b| b == 0x55 as c_char), "wrote into a buffer that was too small");
            // Exactly big enough: the path and its NUL, nothing after.
            assert_eq!(dir(apps, 2386250, exact.as_mut_ptr(), path.len() as u32 + 1) as usize, path.len());
            assert_eq!(exact[path.len()], 0);
            assert_eq!(exact[path.len() + 1], 0x55 as c_char);
            assert_eq!(dir(apps, 1826330, buf.as_mut_ptr(), 64), 0);
            let lang: extern "C" fn(*mut c_void) -> *const c_char = method(apps, "STEAMAPPS_INTERFACE_VERSION008", "GetAvailableGameLanguages");
            assert_eq!(CStr::from_ptr(lang(apps)).to_str().unwrap(), "english,french");

            // Offline (Valve not reached, Steam-style offline mode): still the
            // owner, but not logged on.
            *crate::session::TEST_SESSION.lock().unwrap() = Some(crate::session::Session { online: false, ..s.clone() });
            assert_eq!((sub(apps), logged(user)), (1, 0));
            // Valve did not confirm this app: not owned, even though it runs.
            *crate::session::TEST_SESSION.lock().unwrap() = Some(crate::session::Session {
                owned: Default::default(),
                ..s.clone()
            });
            assert_eq!((sub(apps), sub_app(apps, 2386250), installed(apps, 2386250)), (0, 0, 0));
            assert_eq!(dir(apps, 2386250, buf.as_mut_ptr(), 64), 0);
            // Owning another app does not make this one owned.
            *crate::session::TEST_SESSION.lock().unwrap() = Some(crate::session::Session { owned: [440].into(), ..s });
            assert_eq!((sub(apps), sub_app(apps, 440), sub_app(apps, 2386250)), (0, 1, 0));
        });
    }

    /// lo-logged-on: logged on only with a Valve-confirmed session and the
    /// link saying Hearth is connected now; the persona name is Valve's from
    /// the session, never a null pointer.
    #[test]
    fn logged_on_and_persona_name() {
        crate::with_log(|_| {
            let d = tempfile::tempdir().unwrap();
            let lo = |online: bool, link: Option<&str>| {
                let mut s = crate::session::test_sample();
                s.online = online;
                *crate::session::TEST_SESSION.lock().unwrap() = Some(s);
                *crate::link::TEST_LINK.lock().unwrap() = None;
                if let Some(ans) = link {
                    let sub = tempfile::tempdir_in(d.path()).unwrap().keep();
                    let a = ans.to_owned();
                    crate::link::test_server(&sub, move |_| Some(a.clone()));
                }
                crate::link::forget_online();
                b_logged_on(std::ptr::null_mut())
            };
            assert_eq!(lo(true, Some("hello\t1\nend\n")), 1);
            assert_eq!(lo(false, Some("hello\t1\nend\n")), 0, "Valve did not confirm this launch");
            assert_eq!(lo(true, Some("hello\t0\nend\n")), 0, "Hearth not connected");
            assert_eq!(lo(true, None), 0, "no link");
            *crate::session::TEST_SESSION.lock().unwrap() = None;
            crate::link::forget_online();
            assert_eq!(b_logged_on(std::ptr::null_mut()), 0, "no session");
            *crate::link::TEST_LINK.lock().unwrap() = None;
            let name = |s: Option<crate::session::Session>| {
                *crate::session::TEST_SESSION.lock().unwrap() = s;
                let p = get_persona_name(std::ptr::null_mut());
                assert!(!p.is_null());
                // SAFETY: a valid C string from the session or the static "".
                unsafe { CStr::from_ptr(p) }.to_str().unwrap().to_owned()
            };
            assert_eq!(name(Some(crate::session::test_sample())), "Hearth Tester");
            assert_eq!(name(Some(crate::session::Session { persona_name: None, ..crate::session::test_sample() })), "");
            assert_eq!(name(None), "");
            crate::link::forget_online();
        });
    }

    /// tk-ticket: only Valve's ticket for the launched app and this account
    /// is handed out, whole, with the offsets of its parts.
    #[test]
    fn ownership_ticket_only_for_launched_app() {
        crate::with_log(|_| {
            let call = |appid: u32, len: u32| {
                let mut buf = vec![0u8; 512];
                let (mut a, mut b, mut c, mut d) = (9u32, 9u32, 9u32, 9u32);
                // SAFETY: buffer of `len` <= 512 bytes, valid out pointers.
                let n = unsafe { get_app_ownership_ticket_data(std::ptr::null_mut(), appid, buf.as_mut_ptr().cast(), len, &mut a, &mut b, &mut c, &mut d) };
                (n, buf[..n as usize].to_vec(), (a, b, c, d))
            };
            let s = crate::session::test_sample();
            let t = crate::session::test_ticket(2386250, 76561198000000001);
            *crate::session::TEST_SESSION.lock().unwrap() = Some(s.clone());
            let (n, bytes, offs) = call(2386250, 512);
            assert_eq!(n as usize, t.len());
            assert_eq!(bytes, t);
            assert_eq!(offs, (16, 8, (t.len() - 128) as u32, 128));
            assert_eq!(call(440, 512).0, 0, "another app");
            assert_eq!(call(2386250, t.len() as u32 - 1), (0, vec![], (9, 9, 9, 9)), "small buffer");
            for bad in [None, Some(crate::session::test_ticket(440, 76561198000000001)), Some(crate::session::test_ticket(2386250, 1)), Some(vec![1, 2, 3])] {
                *crate::session::TEST_SESSION.lock().unwrap() = Some(crate::session::Session { app_ticket: bad.clone(), ..s.clone() });
                assert_eq!(call(2386250, 512).0, 0, "{bad:?}");
            }
            *crate::session::TEST_SESSION.lock().unwrap() = Some(crate::session::Session { owned: [].into(), ..s.clone() });
            assert_eq!(call(2386250, 512).0, 0, "not owned");
            *crate::session::TEST_SESSION.lock().unwrap() = None;
            assert_eq!(call(2386250, 512).0, 0, "no session");
            let mut short = t.clone();
            short[..4].copy_from_slice(&((t.len() + 1) as u32).to_le_bytes());
            assert_eq!(ticket_parts(&short, 2386250, 76561198000000001), None, "length past the end");
        });
    }

    /// dg-deprecated: `DEPRECATED_GetISteamUnifiedMessages` is a real getter
    /// of its own family only.
    #[test]
    fn deprecated_getter_hands_out_its_interface() {
        crate::with_log(|_| {
            *crate::session::TEST_SESSION.lock().unwrap() = Some(crate::session::test_sample());
            assert_eq!(getter_family("DEPRECATED_GetISteamUnifiedMessages"), getter_family("GetISteamUnifiedMessages"));
            assert!(getter_family("DEPRECATED_GetISteamUnifiedMessages").is_some());
            assert_eq!(getter_family("DEPRECATED_Foo"), None);
            let client = object_for("SteamClient017");
            type G = unsafe extern "C" fn(*mut c_void, i32, i32, *const c_char) -> *mut c_void;
            // SAFETY: object from object_for; slot exists with this signature.
            let get: G = unsafe { method(client, "SteamClient017", "DEPRECATED_GetISteamUnifiedMessages") };
            let um = unsafe { get(client, 1, 1, c"STEAMUNIFIEDMESSAGES_INTERFACE_VERSION001".as_ptr()) };
            assert!(!um.is_null());
            assert_eq!(um, object_for("STEAMUNIFIEDMESSAGES_INTERFACE_VERSION001"));
            assert!(unsafe { get(client, 1, 1, c"SteamUtils009".as_ptr()) }.is_null(), "another family");
        });
    }

    /// dlc-installed: a DLC is installed only if Valve confirmed it this
    /// launch (owned) and its content is on disk; the game itself is not DLC.
    #[test]
    fn dlc_installed_needs_ownership_and_content() {
        crate::with_log(|_| {
            let mut s = crate::session::test_sample();
            s.owned = [2386250, 506970, 506971].into();
            s.dlc_installed = [506970, 999].into();
            *crate::session::TEST_SESSION.lock().unwrap() = Some(s);
            let t = std::ptr::null_mut();
            assert_eq!((b_is_dlc_installed(t, 506970), b_is_dlc_installed(t, 506971), b_is_dlc_installed(t, 999), b_is_dlc_installed(t, 2386250), b_is_dlc_installed(t, 0)), (1, 0, 0, 0, 0));
            assert_eq!(b_is_subscribed_app(t, 506971), 1);
            *crate::session::TEST_SESSION.lock().unwrap() = None;
            assert_eq!(b_is_dlc_installed(t, 506970), 0);
        });
    }
}
