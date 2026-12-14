//! Hearth's sound (console Settings → Audio):
//!
//! - [`server`]: the sound server (PipeWire, PulseAudio, or plain OSS),
//!   outputs, inputs, defaults and volume;
//! - [`eq`]: the five-band equalizer (system-wide with PipeWire);
//! - [`engine`]: interface sounds, theme music and the microphone test;
//! - [`decode`]: MP3 / Ogg Vorbis / WAV files to the mix format.

pub mod decode;
pub mod engine;
pub mod eq;
pub mod oss;
pub mod server;

pub use decode::Source;
pub use engine::{Engine, Pack, Sfx};
pub use server::{Device, Kind, Status};

/// Starts `prog` so it outlives Hearth (a sound server, the equalizer):
/// through `sh`, so it is not Hearth's child and never waits as a zombie.
/// Returns its pid.
pub fn spawn_detached(prog: &str, args: &[&str]) -> std::io::Result<u32> {
    let out = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(r#"p="$1"; shift; "$p" "$@" </dev/null >/dev/null 2>&1 & echo $!"#)
        .arg("sh")
        .arg(prog)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().map_err(|_| std::io::Error::other(format!("{prog} did not start")))
}
