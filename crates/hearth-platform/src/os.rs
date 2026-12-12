//! OS identity (uname) and the OS-specific Wine prerequisites.

use std::ffi::CStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    FreeBsd,
    NetBsd,
    OpenBsd,
    Linux,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OsInfo {
    pub os: Os,
    pub name: String,
    pub release: String,
    pub machine: String,
}

pub fn current() -> OsInfo {
    // SAFETY: utsname is plain old data; uname fills it or fails.
    let mut u: libc::utsname = unsafe { std::mem::zeroed() };
    let ok = unsafe { libc::uname(&mut u) } == 0;
    let field = |f: &[libc::c_char]| -> String {
        if !ok {
            return String::new();
        }
        // SAFETY: uname NUL-terminates every field.
        unsafe { CStr::from_ptr(f.as_ptr()) }.to_string_lossy().into_owned()
    };
    let name = field(&u.sysname);
    let os = match name.as_str() {
        "FreeBSD" => Os::FreeBsd,
        "NetBSD" => Os::NetBsd,
        "OpenBSD" => Os::OpenBsd,
        "Linux" => Os::Linux,
        _ => Os::Other,
    };
    OsInfo { os, name, release: field(&u.release), machine: field(&u.machine) }
}

/// Reads an integer sysctl by name (BSDs only).
#[cfg(any(target_os = "freebsd", target_os = "netbsd", target_os = "openbsd"))]
pub fn sysctl_int(name: &str) -> Option<i64> {
    let cname = std::ffi::CString::new(name).ok()?;
    let mut buf = [0u8; 8];
    let mut len: libc::size_t = buf.len();
    // SAFETY: buf/len describe a valid writable buffer.
    let rc = unsafe {
        libc::sysctlbyname(cname.as_ptr(), buf.as_mut_ptr().cast(), &mut len, std::ptr::null(), 0)
    };
    match (rc, len) {
        (0, 4) => Some(i32::from_ne_bytes(buf[..4].try_into().ok()?) as i64),
        (0, 8) => Some(i64::from_ne_bytes(buf)),
        _ => None,
    }
}

#[cfg(not(any(target_os = "freebsd", target_os = "netbsd", target_os = "openbsd")))]
pub fn sysctl_int(_name: &str) -> Option<i64> {
    None
}

/// Reads a string sysctl by name (BSDs only).
#[cfg(any(target_os = "freebsd", target_os = "netbsd", target_os = "openbsd"))]
pub fn sysctl_string(name: &str) -> Option<String> {
    let cname = std::ffi::CString::new(name).ok()?;
    let mut len: libc::size_t = 0;
    // SAFETY: a null buffer asks the kernel for the needed length.
    let rc = unsafe {
        libc::sysctlbyname(cname.as_ptr(), std::ptr::null_mut(), &mut len, std::ptr::null(), 0)
    };
    if rc != 0 {
        return None;
    }
    let mut buf = vec![0u8; len];
    // SAFETY: buf has len bytes.
    let rc = unsafe {
        libc::sysctlbyname(cname.as_ptr(), buf.as_mut_ptr().cast(), &mut len, std::ptr::null(), 0)
    };
    if rc != 0 {
        return None;
    }
    buf.truncate(len);
    let s = String::from_utf8_lossy(&buf);
    Some(s.trim_end_matches('\0').to_owned())
}

#[cfg(not(any(target_os = "freebsd", target_os = "netbsd", target_os = "openbsd")))]
pub fn sysctl_string(_name: &str) -> Option<String> {
    None
}

/// One sysctl Wine needs on NetBSD (build prompt §2), with the value Wine
/// needs and the command that sets it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WineSysctl {
    pub name: &'static str,
    pub value: Option<i64>,
    pub wanted: i64,
}

impl WineSysctl {
    pub fn ok(&self) -> bool {
        self.value == Some(self.wanted)
    }
    pub fn fix_command(&self) -> String {
        format!("sysctl -w {}={}", self.name, self.wanted)
    }
}

/// NetBSD's Wine prerequisites. Empty on other systems.
pub fn wine_sysctls(os: Os) -> Vec<WineSysctl> {
    if os != Os::NetBsd {
        return Vec::new();
    }
    [("vm.user_va0_disable", 0), ("machdep.user_ldt", 1)]
        .into_iter()
        .map(|(name, wanted)| WineSysctl { name, value: sysctl_int(name), wanted })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uname_works() {
        let info = current();
        assert!(!info.name.is_empty());
        #[cfg(target_os = "freebsd")]
        assert_eq!(info.os, Os::FreeBsd);
    }

    #[cfg(target_os = "freebsd")]
    #[test]
    fn reads_real_sysctls() {
        assert!(sysctl_int("hw.ncpu").unwrap() >= 1);
        assert!(sysctl_string("kern.ostype").unwrap() == "FreeBSD");
        assert_eq!(sysctl_int("no.such.sysctl"), None);
    }

    #[test]
    fn netbsd_checks_only_on_netbsd() {
        assert!(wine_sysctls(Os::FreeBsd).is_empty());
        let s = WineSysctl { name: "machdep.user_ldt", value: Some(0), wanted: 1 };
        assert!(!s.ok());
        assert_eq!(s.fix_command(), "sysctl -w machdep.user_ldt=1");
    }
}
