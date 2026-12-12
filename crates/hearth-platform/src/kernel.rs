//! Kernel modules (FreeBSD). `modfind(2)` finds a module whether it was
//! loaded from a file or compiled into the kernel.

#[cfg(target_os = "freebsd")]
unsafe extern "C" {
    // FreeBSD libc: int modfind(const char *modname); -1 if not present.
    fn modfind(modname: *const libc::c_char) -> libc::c_int;
}

/// `Some(true)` if the module is present, `None` where the question does
/// not apply (non-FreeBSD).
pub fn module_present(name: &str) -> Option<bool> {
    #[cfg(target_os = "freebsd")]
    {
        let c = std::ffi::CString::new(name).ok()?;
        // SAFETY: c is a valid NUL-terminated string.
        Some(unsafe { modfind(c.as_ptr()) } != -1)
    }
    #[cfg(not(target_os = "freebsd"))]
    {
        let _ = name;
        None
    }
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "freebsd")]
    #[test]
    fn finds_a_builtin_module_and_rejects_nonsense() {
        // elf64 is compiled into every amd64 GENERIC kernel.
        assert_eq!(super::module_present("elf64"), Some(true));
        assert_eq!(super::module_present("hearth_no_such_module"), Some(false));
    }
}
