//! Mounted filesystems (getmntinfo on FreeBSD).

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub fstype: String,
    pub on: PathBuf,
    pub from: String,
}

#[cfg(target_os = "freebsd")]
pub fn list() -> Vec<Mount> {
    use std::ffi::CStr;
    let mut buf: *mut libc::statfs = std::ptr::null_mut();
    // SAFETY: getmntinfo points buf at an internal array of n entries that
    // stays valid until the next call; we copy out before returning.
    let n = unsafe { libc::getmntinfo(&mut buf, libc::MNT_NOWAIT) };
    if n <= 0 || buf.is_null() {
        return Vec::new();
    }
    let entries = unsafe { std::slice::from_raw_parts(buf, n as usize) };
    let s = |f: &[libc::c_char]| unsafe { CStr::from_ptr(f.as_ptr()) }.to_string_lossy().into_owned();
    entries
        .iter()
        .map(|e| Mount {
            fstype: s(&e.f_fstypename),
            on: PathBuf::from(s(&e.f_mntonname)),
            from: s(&e.f_mntfromname),
        })
        .collect()
}

#[cfg(not(target_os = "freebsd"))]
pub fn list() -> Vec<Mount> {
    Vec::new()
}

/// The mount whose mount point is exactly `on`.
pub fn find(mounts: &[Mount], on: &std::path::Path) -> Option<Mount> {
    mounts.iter().find(|m| m.on == on).cloned()
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "freebsd")]
    #[test]
    fn root_is_mounted() {
        let all = super::list();
        assert!(super::find(&all, std::path::Path::new("/")).is_some());
    }
}
