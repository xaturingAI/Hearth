//! Windows executable (PE) header: which CPU a `.exe` is built for.
//! Layout: "MZ" DOS header, its u32 at 0x3c points to "PE\0\0", then the
//! COFF header whose first u16 is the machine type.

use hearth_core::models::PeArch;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const IMAGE_FILE_MACHINE_I386: u16 = 0x014c;
const IMAGE_FILE_MACHINE_AMD64: u16 = 0x8664;

/// Architecture of the PE file at `path`; `Unknown` if it is not a PE file
/// or the machine is something else (ARM64, ...).
pub fn arch(path: &Path) -> std::io::Result<PeArch> {
    let mut f = std::fs::File::open(path)?;
    let mut mz = [0u8; 64];
    if f.read_exact(&mut mz).is_err() || &mz[..2] != b"MZ" {
        return Ok(PeArch::Unknown);
    }
    let pe_offset = u32::from_le_bytes([mz[0x3c], mz[0x3d], mz[0x3e], mz[0x3f]]) as u64;
    if pe_offset > 16 * 1024 * 1024 {
        return Ok(PeArch::Unknown);
    }
    f.seek(SeekFrom::Start(pe_offset))?;
    let mut head = [0u8; 6];
    if f.read_exact(&mut head).is_err() || &head[..4] != b"PE\0\0" {
        return Ok(PeArch::Unknown);
    }
    Ok(match u16::from_le_bytes([head[4], head[5]]) {
        IMAGE_FILE_MACHINE_I386 => PeArch::X86,
        IMAGE_FILE_MACHINE_AMD64 => PeArch::X86_64,
        _ => PeArch::Unknown,
    })
}

/// Does this path name a Windows program (by extension)?
pub fn is_windows_program(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        let e = e.to_ascii_lowercase();
        matches!(e.as_str(), "exe" | "bat" | "msi" | "lnk")
    })
}

#[cfg(test)]
pub(crate) fn fake_pe(machine: u16) -> Vec<u8> {
    let mut v = vec![0u8; 0x80 + 6];
    v[0] = b'M';
    v[1] = b'Z';
    v[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    v[0x80..0x84].copy_from_slice(b"PE\0\0");
    v[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_machine_types() {
        let dir = tempfile::tempdir().unwrap();
        for (m, want) in [(0x8664u16, PeArch::X86_64), (0x014c, PeArch::X86), (0xaa64, PeArch::Unknown)] {
            let p = dir.path().join("a.exe");
            std::fs::write(&p, fake_pe(m)).unwrap();
            assert_eq!(arch(&p).unwrap(), want);
        }
        let p = dir.path().join("t.exe");
        std::fs::write(&p, b"#!/bin/sh\n").unwrap();
        assert_eq!(arch(&p).unwrap(), PeArch::Unknown);
    }

    #[test]
    fn windows_extensions() {
        assert!(is_windows_program(Path::new("/g/Game.EXE")));
        assert!(!is_windows_program(Path::new("/usr/local/bin/game")));
    }
}
