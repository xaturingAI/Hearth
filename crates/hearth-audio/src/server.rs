//! The sound server: which one runs, its outputs and inputs, the default
//! of each, and volume.
//!
//! Hearth talks to PipeWire (through its PulseAudio layer, pipewire-pulse)
//! or PulseAudio with `pactl`, so games, which also use that layer, follow
//! the same choices. Without a sound server it reads FreeBSD's OSS devices
//! directly (`/dev/sndstat`, `/dev/mixerN`).

use crate::oss;
use std::process::{Command, Stdio};
use std::time::Duration;

/// The sound server in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    /// PipeWire with pipewire-pulse.
    PipeWire,
    PulseAudio,
    /// No sound server: FreeBSD's OSS devices directly.
    Oss,
    /// Nothing found (no server, no /dev/sndstat).
    #[default]
    None,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::PipeWire => "PipeWire",
            Kind::PulseAudio => "PulseAudio",
            Kind::Oss => "OSS (no sound server)",
            Kind::None => "No sound",
        }
    }

    /// Talks the PulseAudio protocol (`pactl` works).
    pub fn pulse(self) -> bool {
        matches!(self, Kind::PipeWire | Kind::PulseAudio)
    }
}

/// One output or input.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Device {
    /// The server's name for it (`pcm1.play`, `oss_output.dsp1`), or the
    /// OSS device path without a server (`/dev/dsp1`).
    pub id: String,
    /// What the hardware calls itself ("Realtek ALC255 (Internal Analog)").
    pub description: String,
    /// The OSS device behind it, when known (`/dev/dsp1`).
    pub dsp: Option<String>,
    /// A microphone / line in (not an output).
    pub input: bool,
}

impl Device {
    /// A name for people: what it is first ("Speakers · Realtek ALC255").
    pub fn label(&self) -> String {
        if self.input { friendly_input(&self.description) } else { friendly(&self.description) }
    }
}

/// Everything the Audio page shows, read in one go.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    pub kind: Kind,
    pub outputs: Vec<Device>,
    /// The default output's id.
    pub output: Option<String>,
    /// The default output's volume, percent (0..=150).
    pub volume: Option<u8>,
    pub muted: bool,
    pub inputs: Vec<Device>,
    pub input: Option<String>,
    pub in_volume: Option<u8>,
    pub in_muted: bool,
}

impl Status {
    pub fn output_device(&self) -> Option<&Device> {
        self.output.as_ref().and_then(|id| self.outputs.iter().find(|d| &d.id == id))
    }

    pub fn input_device(&self) -> Option<&Device> {
        self.input.as_ref().and_then(|id| self.inputs.iter().find(|d| &d.id == id))
    }
}

/// "1 - Realtek ALC255 (Front Analog Headphones)" → "Headphones · Realtek
/// ALC255 (front)". The kind of output leads; the chip follows.
pub fn friendly(desc: &str) -> String {
    // PulseAudio's OSS module puts "<unit> - " first.
    let d = match desc.split_once(" - ") {
        Some((n, rest)) if n.trim().chars().all(|c| c.is_ascii_digit()) => rest,
        _ => desc,
    };
    let (chip, detail) = match d.find(" (") {
        Some(i) => (d[..i].trim(), d[i + 2..].trim_end_matches(')').trim()),
        None => (d.trim(), ""),
    };
    let lower = d.to_ascii_lowercase();
    let what = if lower.contains("hdmi") || lower.contains("/dp") || lower.contains("displayport") {
        "HDMI / DisplayPort"
    } else if lower.contains("headphone") {
        "Headphones"
    } else if lower.contains("usb") {
        "USB audio"
    } else if lower.contains("mic") {
        "Microphone"
    } else if lower.contains("internal") || lower.contains("analog") || lower.contains("speaker") || lower.contains("line") {
        "Speakers"
    } else {
        return d.to_owned();
    };
    // NVIDIA's HDMI reports "NVIDIA (0x0084)": the id says nothing.
    let chip = chip.split(" (0x").next().unwrap_or(chip);
    let front = detail.to_ascii_lowercase().starts_with("front");
    match (front, what) {
        (true, "Headphones") => format!("{what} · {chip} (front jack)"),
        _ => format!("{what} · {chip}"),
    }
}

/// An input's name for people: "Microphone · Realtek ALC255".
pub fn friendly_input(desc: &str) -> String {
    let d = match desc.split_once(" - ") {
        Some((n, rest)) if n.trim().chars().all(|c| c.is_ascii_digit()) => rest,
        _ => desc,
    };
    let chip = d.split(" (").next().unwrap_or(d).trim();
    let lower = d.to_ascii_lowercase();
    let what = if lower.contains("headset") {
        "Headset mic"
    } else if lower.contains("line") {
        "Line in"
    } else if lower.contains("usb") {
        "USB microphone"
    } else {
        "Microphone"
    };
    format!("{what} · {chip}")
}

fn pactl(args: &[&str]) -> Result<String, String> {
    let out = Command::new("pactl")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("pactl: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        Err(if err.is_empty() { format!("pactl {} failed", args.join(" ")) } else { err })
    }
}

/// Which server answers (PipeWire, PulseAudio), else OSS when FreeBSD's
/// sound devices exist.
pub fn detect() -> Kind {
    match pactl(&["-f", "json", "info"]).ok().and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()) {
        Some(v) => {
            if v["server_name"].as_str().unwrap_or("").contains("PipeWire") {
                Kind::PipeWire
            } else {
                Kind::PulseAudio
            }
        }
        None if std::path::Path::new("/dev/sndstat").exists() => Kind::Oss,
        None => Kind::None,
    }
}

/// Average volume (percent) of a pactl JSON volume object.
fn percent(v: &serde_json::Value) -> Option<u8> {
    let o = v.as_object()?;
    let all: Vec<f64> = o.values().filter_map(|c| c["value"].as_f64()).collect();
    if all.is_empty() {
        return None;
    }
    let avg = all.iter().sum::<f64>() / all.len() as f64;
    Some((avg / 65536.0 * 100.0).round().clamp(0.0, 255.0) as u8)
}

/// Sinks or sources from `pactl -f json list <what>`. Monitors (a copy of
/// an output) and Hearth's own equalizer are left out: they are not
/// devices you pick.
pub fn parse_devices(json: &str, sources: bool) -> Vec<(Device, Option<u8>, bool)> {
    let Ok(serde_json::Value::Array(all)) = serde_json::from_str::<serde_json::Value>(json) else { return Vec::new() };
    all.iter()
        .filter_map(|d| {
            let name = d["name"].as_str()?.to_owned();
            let props = &d["properties"];
            if name.starts_with(crate::eq::NODE) || props["media.class"].as_str().is_some_and(|c| c.contains("Virtual")) {
                return None;
            }
            if sources && (name.ends_with(".monitor") || props["device.class"].as_str() == Some("monitor") || d["monitor_of_sink"].as_str().is_some_and(|m| !m.is_empty() && m != "n/a")) {
                return None;
            }
            let description = d["description"].as_str().unwrap_or(&name).to_owned();
            // PulseAudio's OSS module: device.string; PipeWire's OSS
            // plugin: api.freebsd-oss.dsp-path or the pcmN node name.
            let dsp = props["device.string"]
                .as_str()
                .or(props["api.freebsd-oss.dsp-path"].as_str())
                .filter(|s| s.starts_with("/dev/dsp"))
                .map(str::to_owned)
                .or_else(|| name.strip_prefix("pcm").and_then(|r| r.split('.').next()).filter(|n| n.chars().all(|c| c.is_ascii_digit())).map(|n| format!("/dev/dsp{n}")));
            Some((Device { id: name, description, dsp, input: sources }, percent(&d["volume"]), d["mute"].as_bool().unwrap_or(false)))
        })
        .collect()
}

/// Reads everything at once (about 20 ms with a server).
pub fn status() -> Status {
    let kind = detect();
    match kind {
        Kind::PipeWire | Kind::PulseAudio => {
            let sinks = parse_devices(&pactl(&["-f", "json", "list", "sinks"]).unwrap_or_default(), false);
            let sources = parse_devices(&pactl(&["-f", "json", "list", "sources"]).unwrap_or_default(), true);
            let def_out = pactl(&["get-default-sink"]).ok().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
            let def_in = pactl(&["get-default-source"]).ok().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
            let out = def_out.as_ref().and_then(|id| sinks.iter().find(|d| &d.0.id == id));
            let inp = def_in.as_ref().and_then(|id| sources.iter().find(|d| &d.0.id == id));
            Status {
                kind,
                volume: out.and_then(|d| d.1),
                muted: out.is_some_and(|d| d.2),
                in_volume: inp.and_then(|d| d.1),
                in_muted: inp.is_some_and(|d| d.2),
                output: out.map(|d| d.0.id.clone()),
                input: inp.map(|d| d.0.id.clone()),
                outputs: sinks.into_iter().map(|d| d.0).collect(),
                inputs: sources.into_iter().map(|d| d.0).collect(),
            }
        }
        Kind::Oss => {
            let units = oss::units();
            let def = oss::default_unit();
            let dev = |u: &oss::Unit, input: bool| Device { id: format!("/dev/dsp{}", u.n), description: u.description.clone(), dsp: Some(format!("/dev/dsp{}", u.n)), input };
            let output = def.filter(|d| units.iter().any(|u| u.n == *d && u.play)).map(|d| format!("/dev/dsp{d}"));
            let input = def.filter(|d| units.iter().any(|u| u.n == *d && u.rec)).map(|d| format!("/dev/dsp{d}"));
            let vol = def.and_then(|d| oss::mixer_volume(d, oss::MIXER_VOLUME).ok());
            let in_vol = def.and_then(|d| oss::mixer_volume(d, oss::MIXER_MIC).ok());
            Status {
                kind,
                outputs: units.iter().filter(|u| u.play).map(|u| dev(u, false)).collect(),
                inputs: units.iter().filter(|u| u.rec).map(|u| dev(u, true)).collect(),
                output,
                input,
                volume: vol,
                muted: vol == Some(0),
                in_volume: in_vol,
                in_muted: false,
            }
        }
        Kind::None => Status::default(),
    }
}

/// Makes `id` the default output and moves what is playing now onto it.
pub fn set_output(kind: Kind, id: &str) -> Result<(), String> {
    match kind {
        k if k.pulse() => {
            pactl(&["set-default-sink", id])?;
            // Streams that asked for no device follow the default; older
            // servers keep them where they were, so move them too.
            if let Ok(list) = pactl(&["list", "short", "sink-inputs"]) {
                for line in list.lines() {
                    if let Some(n) = line.split_whitespace().next() {
                        let _ = pactl(&["move-sink-input", n, id]);
                    }
                }
            }
            Ok(())
        }
        Kind::Oss => Err(format!("Without a sound server the default is hw.snd.default_unit, which needs root: sysctl hw.snd.default_unit={}", id.trim_start_matches("/dev/dsp"))),
        _ => Err("No sound devices".into()),
    }
}

pub fn set_input(kind: Kind, id: &str) -> Result<(), String> {
    match kind {
        k if k.pulse() => pactl(&["set-default-source", id]).map(|_| ()),
        Kind::Oss => Err("Without a sound server the input follows hw.snd.default_unit (needs root)".into()),
        _ => Err("No sound devices".into()),
    }
}

/// Default output volume, percent (0..=100).
pub fn set_volume(kind: Kind, pct: u8) -> Result<(), String> {
    let pct = pct.min(100);
    match kind {
        k if k.pulse() => {
            pactl(&["set-sink-volume", "@DEFAULT_SINK@", &format!("{pct}%")])?;
            if pct > 0 {
                pactl(&["set-sink-mute", "@DEFAULT_SINK@", "0"])?;
            }
            Ok(())
        }
        Kind::Oss => oss::default_unit().ok_or_else(|| "no default sound device".to_owned()).and_then(|u| oss::set_mixer_volume(u, oss::MIXER_VOLUME, pct).map_err(|e| e.to_string())),
        _ => Err("No sound devices".into()),
    }
}

pub fn set_mute(kind: Kind, mute: bool) -> Result<(), String> {
    match kind {
        k if k.pulse() => pactl(&["set-sink-mute", "@DEFAULT_SINK@", if mute { "1" } else { "0" }]).map(|_| ()),
        _ => Err("Mute needs a sound server; turn the volume down instead".into()),
    }
}

/// Default input (microphone) volume, percent (0..=100).
pub fn set_input_volume(kind: Kind, pct: u8) -> Result<(), String> {
    let pct = pct.min(100);
    match kind {
        k if k.pulse() => {
            pactl(&["set-source-volume", "@DEFAULT_SOURCE@", &format!("{pct}%")])?;
            if pct > 0 {
                pactl(&["set-source-mute", "@DEFAULT_SOURCE@", "0"])?;
            }
            Ok(())
        }
        Kind::Oss => oss::default_unit().ok_or_else(|| "no default sound device".to_owned()).and_then(|u| oss::set_mixer_volume(u, oss::MIXER_MIC, pct).map_err(|e| e.to_string())),
        _ => Err("No sound devices".into()),
    }
}

/// Login session: makes sure a sound server runs. PipeWire first (it
/// starts WirePlumber itself, then pipewire-pulse for games), PulseAudio
/// when PipeWire is not installed. Does nothing when one already answers.
/// Returns what runs afterwards.
pub fn ensure_running() -> Kind {
    let now = detect();
    if now.pulse() {
        return now;
    }
    let have = |p: &str| std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|d| d.join(p).is_file()));
    if have("pipewire") && have("pipewire-pulse") {
        tracing::info!("audio: starting PipeWire");
        let _ = crate::spawn_detached("pipewire", &[]);
        std::thread::sleep(Duration::from_millis(400));
        let _ = crate::spawn_detached("pipewire-pulse", &[]);
    } else if have("pulseaudio") {
        tracing::info!("audio: starting PulseAudio");
        let _ = Command::new("pulseaudio").arg("--start").stdin(Stdio::null()).status();
    }
    // The servers take a moment to answer.
    for _ in 0..20 {
        let k = detect();
        if k.pulse() {
            return k;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    detect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn friendly_names_lead_with_what_it_is() {
        assert_eq!(friendly("1 - Realtek ALC255 (Internal Analog)"), "Speakers · Realtek ALC255");
        assert_eq!(friendly("Realtek ALC255 (Front Analog Headphones)"), "Headphones · Realtek ALC255 (front jack)");
        assert_eq!(friendly("NVIDIA (0x0084) (HDMI/DP 8ch)"), "HDMI / DisplayPort · NVIDIA");
        assert_eq!(friendly("0 - NVIDIA (0x0084) (HDMI/DP 8ch) @ nid=7"), "HDMI / DisplayPort · NVIDIA");
        assert_eq!(friendly("Something odd"), "Something odd");
        assert_eq!(friendly_input("1 - Realtek ALC255 (Internal Analog)"), "Microphone · Realtek ALC255");
        let mic = Device { id: "pcm1.rec".into(), description: "Realtek ALC255 (Internal Analog)".into(), dsp: None, input: true };
        assert_eq!(mic.label(), "Microphone · Realtek ALC255");
    }

    /// Shapes seen from PulseAudio 17 (module-oss) and PipeWire 1.6
    /// (pipewire-pulse, freebsd-oss) on FreeBSD 15.1.
    #[test]
    fn devices_from_pulseaudio_and_pipewire() {
        let pa = r#"[{"name":"oss_output.dsp1","description":"1 - Realtek ALC255 (Internal Analog)","mute":false,
            "volume":{"front-left":{"value":32768},"front-right":{"value":32768}},"properties":{"device.string":"/dev/dsp1"}},
            {"name":"hearth_eq","description":"Hearth Equalizer","mute":false,"volume":{},"properties":{}}]"#;
        let v = parse_devices(pa, false);
        assert_eq!(v.len(), 1, "the equalizer is not a device");
        assert_eq!(v[0].0.dsp.as_deref(), Some("/dev/dsp1"));
        assert_eq!(v[0].1, Some(50));
        let pw = r#"[{"name":"pcm1.play.monitor","description":"Monitor","properties":{"device.class":"monitor"},"monitor_of_sink":"pcm1.play"},
            {"name":"pcm1.rec","description":"Realtek ALC255 (Internal Analog)","mute":true,"volume":{"mono":{"value":65536}},"properties":{},"monitor_of_sink":"n/a"}]"#;
        let v = parse_devices(pw, true);
        assert_eq!(v.len(), 1, "monitors are not microphones");
        assert_eq!((v[0].0.id.as_str(), v[0].0.dsp.as_deref(), v[0].1, v[0].2), ("pcm1.rec", Some("/dev/dsp1"), Some(100), true));
        assert!(parse_devices("not json", false).is_empty());
    }
}
