//! FreeBSD's sound devices without a sound server: `/dev/sndstat`,
//! `hw.snd.default_unit`, `/dev/mixerN` and `/dev/dspN` (soundcard(4)).
//! FreeBSD mixes several openers of one device itself (virtual channels),
//! so Hearth playing here does not take the device from games.

use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;

/// Mixer channels (sys/soundcard.h).
pub const MIXER_VOLUME: u32 = 0;
pub const MIXER_MIC: u32 = 7;

// _IOR('M', n, int) and _IOWR('M', n, int) on FreeBSD.
const fn mixer_read(n: u32) -> libc::c_ulong {
    (0x4000_0000 | (4 << 16) | ((b'M' as u32) << 8) | n) as libc::c_ulong
}
const fn mixer_write(n: u32) -> libc::c_ulong {
    (0xc000_0000 | (4 << 16) | ((b'M' as u32) << 8) | n) as libc::c_ulong
}
// _IOWR('P', n, int).
const fn dsp(n: u32) -> libc::c_ulong {
    (0xc000_0000 | (4 << 16) | ((b'P' as u32) << 8) | n) as libc::c_ulong
}
const SNDCTL_DSP_SPEED: libc::c_ulong = dsp(2);
const SNDCTL_DSP_SETFMT: libc::c_ulong = dsp(5);
const SNDCTL_DSP_CHANNELS: libc::c_ulong = dsp(6);
const SNDCTL_DSP_SETFRAGMENT: libc::c_ulong = dsp(10);
const AFMT_S16_LE: libc::c_int = 0x10;

/// One `pcmN` from /dev/sndstat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    pub n: u32,
    pub description: String,
    pub play: bool,
    pub rec: bool,
    pub default: bool,
}

/// `pcm1: <Realtek ALC255 (Internal Analog)> (play/rec) default`.
pub fn parse_sndstat(text: &str) -> Vec<Unit> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let rest = l.strip_prefix("pcm")?;
            let (n, rest) = rest.split_once(':')?;
            let n: u32 = n.parse().ok()?;
            let open = rest.find('<')?;
            let close = rest.rfind('>')?;
            let description = rest[open + 1..close].to_owned();
            let tail = &rest[close + 1..];
            let caps = tail.split(['(', ')']).nth(1).unwrap_or("");
            Some(Unit { n, description, play: caps.contains("play"), rec: caps.contains("rec"), default: tail.contains("default") })
        })
        .collect()
}

pub fn units() -> Vec<Unit> {
    std::fs::read_to_string("/dev/sndstat").map(|t| parse_sndstat(&t)).unwrap_or_default()
}

/// `hw.snd.default_unit` (the device `/dev/dsp` opens).
pub fn default_unit() -> Option<u32> {
    let mut v: libc::c_int = -1;
    let mut len = std::mem::size_of::<libc::c_int>();
    let name = c"hw.snd.default_unit";
    // SAFETY: a valid NUL-terminated name and an int-sized out buffer.
    let r = unsafe { libc::sysctlbyname(name.as_ptr(), (&mut v as *mut libc::c_int).cast(), &mut len, std::ptr::null(), 0) };
    if r == 0 && v >= 0 { Some(v as u32) } else { units().into_iter().find(|u| u.default).map(|u| u.n) }
}

fn ioctl_int(f: &File, req: libc::c_ulong, v: &mut libc::c_int) -> io::Result<()> {
    // SAFETY: the soundcard ioctls used here read/write one int.
    let r = unsafe { libc::ioctl(f.as_raw_fd(), req, v as *mut libc::c_int) };
    if r < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// A mixer channel's level (percent, the louder side).
pub fn mixer_volume(unit: u32, channel: u32) -> io::Result<u8> {
    let f = File::open(format!("/dev/mixer{unit}"))?;
    let mut v: libc::c_int = 0;
    ioctl_int(&f, mixer_read(channel), &mut v)?;
    Ok(((v & 0x7f).max((v >> 8) & 0x7f)) as u8)
}

pub fn set_mixer_volume(unit: u32, channel: u32, pct: u8) -> io::Result<()> {
    let f = std::fs::OpenOptions::new().read(true).write(true).open(format!("/dev/mixer{unit}"))?;
    let p = pct.min(100) as libc::c_int;
    let mut v = p | (p << 8);
    ioctl_int(&f, mixer_write(channel), &mut v)
}

/// Opens `/dev/dspN` (or `/dev/dsp`) for 16-bit PCM at `rate`, with small
/// fragments so sounds start quickly. Returns the rate the device took.
pub fn open_dsp(path: &str, write: bool, rate: u32, channels: u32) -> io::Result<(File, u32)> {
    let f = std::fs::OpenOptions::new().read(!write).write(write).open(path)?;
    // 4 fragments of 2^10 bytes: about 23 ms at 44.1 kHz stereo.
    let mut frag: libc::c_int = (4 << 16) | 10;
    let _ = ioctl_int(&f, SNDCTL_DSP_SETFRAGMENT, &mut frag);
    let mut fmt = AFMT_S16_LE;
    ioctl_int(&f, SNDCTL_DSP_SETFMT, &mut fmt)?;
    if fmt != AFMT_S16_LE {
        return Err(io::Error::other("the device does not take 16-bit samples"));
    }
    let mut ch = channels as libc::c_int;
    ioctl_int(&f, SNDCTL_DSP_CHANNELS, &mut ch)?;
    if ch as u32 != channels {
        return Err(io::Error::other(format!("the device does not take {channels} channels")));
    }
    let mut speed = rate as libc::c_int;
    ioctl_int(&f, SNDCTL_DSP_SPEED, &mut speed)?;
    Ok((f, speed as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sndstat_lines() {
        let t = "Installed devices:\npcm0: <NVIDIA (0x0084) (HDMI/DP 8ch)> (play)\npcm1: <Realtek ALC255 (Internal Analog)> (play/rec) default\npcm2: <Realtek ALC255 (Front Analog Headphones)> (play)\nNo devices installed from userspace.\n";
        let u = parse_sndstat(t);
        assert_eq!(u.len(), 3);
        assert_eq!(u[0], Unit { n: 0, description: "NVIDIA (0x0084) (HDMI/DP 8ch)".into(), play: true, rec: false, default: false });
        assert!(u[1].play && u[1].rec && u[1].default);
        assert!(!u[2].rec);
    }

    #[test]
    fn ioctl_numbers_match_soundcard_h() {
        assert_eq!(mixer_read(0), 0x4004_4d00);
        assert_eq!(mixer_write(0), 0xc004_4d00);
        assert_eq!(SNDCTL_DSP_SETFMT, 0xc004_5005);
        assert_eq!(SNDCTL_DSP_SPEED, 0xc004_5002);
    }
}
