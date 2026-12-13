//! Stub methods: every vtable slot Hearth does not answer yet logs
//! `<version>::<method>` once and returns "nothing" of the right kind for
//! the x86-64 SysV calling convention (C++ member functions: `this` first;
//! a struct returned through memory has its hidden pointer before `this`):
//!
//! - `int`:   0 in RAX (integers, pointers, bools, `void`, 8-byte structs);
//! - `str`:   a pointer to an empty C string in RAX (`const char *`: Steam
//!   never returns null text, and games read it without checking);
//! - `float`: 0.0 in XMM0;
//! - `pair`:  a 16-byte all-integer struct, 0 in RAX and RDX;
//! - `sret`:  a struct of `N` bytes returned through memory: the hidden
//!   pointer (first argument, before `this`) is filled with `N` zero bytes
//!   and comes back in RAX.
//!
//! Arguments are never read. Each stub is a separate function
//! (`I` = interface index in [`crate::generated::IFACES`], `S` = slot) so
//! the log can name exactly what a game called.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

/// One vtable entry.
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct Slot(pub unsafe extern "C" fn());

/// The 16-byte integer struct a `pair` stub returns (RAX:RDX).
#[repr(C)]
pub struct Pair(pub u64, pub u64);

/// Set once a slot has been logged; later calls skip all logging work
/// (games call some methods every frame, from many threads).
static LOGGED: [AtomicBool; crate::generated::METHOD_COUNT] = [const { AtomicBool::new(false) }; crate::generated::METHOD_COUNT];

/// Tests: every stub logs again.
#[cfg(test)]
pub(crate) fn reset_logged() {
    for f in &LOGGED {
        f.store(false, Ordering::Relaxed);
    }
}

fn hit(i: usize, s: usize) {
    if LOGGED[crate::generated::OFFSET[i] + s].swap(true, Ordering::Relaxed) {
        return;
    }
    crate::guard((), || {
        crate::test_panic_point();
        let iface = &crate::generated::IFACES[i];
        crate::record("Call", Some(&format!("{}::{}", iface.version, iface.methods[s].name)));
    })
}

extern "C" fn stub_int<const I: usize, const S: usize>() -> u64 {
    hit(I, S);
    0
}

/// The empty string every unanswered text method returns.
pub static EMPTY: &std::ffi::CStr = c"";

extern "C" fn stub_str<const I: usize, const S: usize>() -> *const std::ffi::c_char {
    hit(I, S);
    EMPTY.as_ptr()
}

extern "C" fn stub_float<const I: usize, const S: usize>() -> f32 {
    hit(I, S);
    0.0
}

extern "C" fn stub_pair<const I: usize, const S: usize>() -> Pair {
    hit(I, S);
    Pair(0, 0)
}

extern "C" fn stub_sret<const I: usize, const S: usize, const N: usize>(ret: *mut c_void) -> *mut c_void {
    hit(I, S);
    if !ret.is_null() {
        // SAFETY: the caller passes room for the N-byte struct it expects.
        unsafe { std::ptr::write_bytes(ret.cast::<u8>(), 0, N) };
    }
    ret
}

pub const fn int<const I: usize, const S: usize>() -> Slot {
    // SAFETY: only stored in a vtable and called through the same ABI the
    // caller expects for an integer-returning method (arguments unread).
    Slot(unsafe { std::mem::transmute::<extern "C" fn() -> u64, unsafe extern "C" fn()>(stub_int::<I, S>) })
}

pub const fn str<const I: usize, const S: usize>() -> Slot {
    // SAFETY: as above, a pointer in RAX for a `const char *` method.
    Slot(unsafe { std::mem::transmute::<extern "C" fn() -> *const std::ffi::c_char, unsafe extern "C" fn()>(stub_str::<I, S>) })
}

pub const fn float<const I: usize, const S: usize>() -> Slot {
    // SAFETY: as above, float return in XMM0.
    Slot(unsafe { std::mem::transmute::<extern "C" fn() -> f32, unsafe extern "C" fn()>(stub_float::<I, S>) })
}

pub const fn pair<const I: usize, const S: usize>() -> Slot {
    // SAFETY: as above, 16-byte integer struct in RAX:RDX.
    Slot(unsafe { std::mem::transmute::<extern "C" fn() -> Pair, unsafe extern "C" fn()>(stub_pair::<I, S>) })
}

pub const fn sret<const I: usize, const S: usize, const N: usize>() -> Slot {
    // SAFETY: as above, hidden return pointer passed first, filled and returned.
    Slot(unsafe { std::mem::transmute::<extern "C" fn(*mut c_void) -> *mut c_void, unsafe extern "C" fn()>(stub_sret::<I, S, N>) })
}
