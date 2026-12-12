//! Current user, group membership and file ownership (for the one-account
//! checks: Steam data or prefixes owned by another user break Wine).

use std::ffi::{CStr, CString};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

pub fn current_uid() -> u32 {
    // SAFETY: getuid cannot fail.
    unsafe { libc::getuid() }
}

pub fn user_name(uid: u32) -> Option<String> {
    // SAFETY: getpwuid returns a pointer into static storage or null; we copy.
    let pw = unsafe { libc::getpwuid(uid) };
    if pw.is_null() {
        return None;
    }
    Some(unsafe { CStr::from_ptr((*pw).pw_name) }.to_string_lossy().into_owned())
}

pub fn home_dir_of(uid: u32) -> Option<std::path::PathBuf> {
    let pw = unsafe { libc::getpwuid(uid) };
    if pw.is_null() {
        return None;
    }
    Some(unsafe { CStr::from_ptr((*pw).pw_dir) }.to_string_lossy().into_owned().into())
}

/// gid of a group by name.
pub fn group_id(name: &str) -> Option<u32> {
    let c = CString::new(name).ok()?;
    // SAFETY: getgrnam returns static storage or null.
    let gr = unsafe { libc::getgrnam(c.as_ptr()) };
    if gr.is_null() { None } else { Some(unsafe { (*gr).gr_gid }) }
}

/// Is the current process a member of `group` (primary or supplementary)?
/// Note: reflects this login session; after `pw groupmod` a new login is
/// needed.
pub fn in_group(group: &str) -> Option<bool> {
    let gid = group_id(group)?;
    // SAFETY: first call gets the count, second fills the buffer.
    let n = unsafe { libc::getgroups(0, std::ptr::null_mut()) };
    if n < 0 {
        return None;
    }
    let mut groups = vec![0 as libc::gid_t; n as usize];
    let n = unsafe { libc::getgroups(n, groups.as_mut_ptr()) };
    if n < 0 {
        return None;
    }
    groups.truncate(n as usize);
    // SAFETY: getegid cannot fail.
    Some(groups.contains(&gid) || unsafe { libc::getegid() } == gid)
}

/// Owner uid of a path (without following a final symlink).
pub fn owner(path: &Path) -> Option<u32> {
    std::fs::symlink_metadata(path).ok().map(|m| m.uid())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_who_we_are() {
        let uid = current_uid();
        assert!(user_name(uid).is_some());
        assert!(home_dir_of(uid).is_some());
    }

    #[test]
    fn group_lookup() {
        assert_eq!(group_id("wheel"), Some(0));
        assert_eq!(group_id("hearth-no-such-group"), None);
        assert_eq!(in_group("hearth-no-such-group"), None);
    }

    #[test]
    fn owner_of_a_new_file_is_us() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("x");
        std::fs::write(&f, b"").unwrap();
        assert_eq!(owner(&f), Some(current_uid()));
    }
}
