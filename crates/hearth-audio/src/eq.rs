//! The equalizer: five bands, presets, and where it runs.
//!
//! With PipeWire it is a filter-chain "smart filter": PipeWire puts it in
//! front of whichever output is the default, so games, Hearth and every
//! other program pass through it, and picking another output keeps it.
//! Hearth starts it as its own small PipeWire client (`pipewire -c
//! hearth-eq.conf`), left running when Hearth quits so games keep the
//! sound you chose; band changes are applied live (`pw-cli set-param`).
//! Turning it off stops that client and sound goes straight to the device.
//!
//! Without PipeWire, [`Biquads`] shapes Hearth's own sounds only.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// The equalizer's node name (its input, a sink); `.out` is its output.
pub const NODE: &str = "hearth_eq";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    LowShelf,
    Peak,
    HighShelf,
}

/// The bands: (centre Hz, label, shape).
pub const BANDS: [(f32, &str, Shape); 5] = [
    (60.0, "Bass · 60 Hz", Shape::LowShelf),
    (250.0, "Low mids · 250 Hz", Shape::Peak),
    (1000.0, "Mids · 1 kHz", Shape::Peak),
    (4000.0, "Presence · 4 kHz", Shape::Peak),
    (12000.0, "Air · 12 kHz", Shape::HighShelf),
];

/// Gain limit of a band, dB.
pub const MAX_DB: i8 = 12;

/// Presets: (config key, label, gains dB per band).
pub const PRESETS: [(&str, &str, [i8; 5]); 7] = [
    ("flat", "Flat", [0, 0, 0, 0, 0]),
    ("warm", "Warm", [3, 2, 0, -1, -3]),
    ("bass", "Bass boost", [6, 3, 0, 0, 0]),
    ("voice", "Voices", [-4, -1, 3, 4, 0]),
    ("bright", "Bright", [-1, 0, 0, 3, 5]),
    ("night", "Late night", [-6, -2, 1, 1, -3]),
    ("custom", "Your own", [0, 0, 0, 0, 0]),
];

/// The preset whose gains these are ("custom" when none matches).
pub fn preset_of(gains: &[i8; 5]) -> &'static str {
    PRESETS.iter().find(|p| p.0 != "custom" && &p.2 == gains).map_or("custom", |p| p.0)
}

pub fn preset_label(key: &str) -> &'static str {
    PRESETS.iter().find(|p| p.0 == key).map_or("Your own", |p| p.1)
}

pub fn preset_gains(key: &str) -> Option<[i8; 5]> {
    PRESETS.iter().find(|p| p.0 == key && p.0 != "custom").map(|p| p.2)
}

fn label(s: Shape) -> &'static str {
    match s {
        Shape::LowShelf => "bq_lowshelf",
        Shape::Peak => "bq_peaking",
        Shape::HighShelf => "bq_highshelf",
    }
}

/// The filter-chain config: a whole PipeWire client (it is run with
/// `pipewire -c`), five biquads in a row, stereo.
pub fn conf(gains: &[i8; 5]) -> String {
    let mut nodes = String::new();
    for (i, ((hz, _, shape), g)) in BANDS.iter().zip(gains).enumerate() {
        let q = if *shape == Shape::Peak { 1.0 } else { 0.7 };
        nodes.push_str(&format!(
            "          {{ type = builtin name = b{} label = {} control = {{ \"Freq\" = {:.1} \"Q\" = {:.1} \"Gain\" = {:.1} }} }}\n",
            i + 1,
            label(*shape),
            hz,
            q,
            *g as f32
        ));
    }
    format!(
        "# Hearth's equalizer (Settings → Audio → Equalizer). Written by Hearth;\n\
         # edits are lost. Run as its own PipeWire client: pipewire -c <this file>\n\
         context.properties = {{ log.level = 0 }}\n\
         context.spa-libs = {{\n  audio.convert.* = audioconvert/libspa-audioconvert\n  support.* = support/libspa-support\n}}\n\
         context.modules = [\n\
         \x20 {{ name = libpipewire-module-rt flags = [ ifexists nofail ] }}\n\
         \x20 {{ name = libpipewire-module-protocol-native }}\n\
         \x20 {{ name = libpipewire-module-client-node }}\n\
         \x20 {{ name = libpipewire-module-adapter }}\n\
         \x20 {{ name = libpipewire-module-filter-chain\n\
         \x20   args = {{\n\
         \x20     node.description = \"Hearth Equalizer\"\n\
         \x20     media.name = \"Hearth Equalizer\"\n\
         \x20     filter.graph = {{\n\
         \x20       nodes = [\n{nodes}\
         \x20       ]\n\
         \x20       links = [\n\
         \x20         {{ output = \"b1:Out\" input = \"b2:In\" }}\n\
         \x20         {{ output = \"b2:Out\" input = \"b3:In\" }}\n\
         \x20         {{ output = \"b3:Out\" input = \"b4:In\" }}\n\
         \x20         {{ output = \"b4:Out\" input = \"b5:In\" }}\n\
         \x20       ]\n\
         \x20     }}\n\
         \x20     audio.channels = 2\n\
         \x20     audio.position = [ FL FR ]\n\
         \x20     capture.props = {{ node.name = \"{NODE}\" media.class = Audio/Sink filter.smart = true filter.smart.name = \"hearth-eq\" }}\n\
         \x20     playback.props = {{ node.name = \"{NODE}.out\" node.passive = true filter.smart = true filter.smart.name = \"hearth-eq\" }}\n\
         \x20   }}\n\
         \x20 }}\n\
         ]\n"
    )
}

/// The equalizer's node id, when it runs (from `pw-dump`).
pub fn node_id() -> Option<u32> {
    let out = Command::new("pw-dump").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    find_node(&String::from_utf8_lossy(&out.stdout))
}

pub fn find_node(dump: &str) -> Option<u32> {
    let v: serde_json::Value = serde_json::from_str(dump).ok()?;
    v.as_array()?.iter().find_map(|o| {
        (o["type"].as_str() == Some("PipeWire:Interface:Node") && o["info"]["props"]["node.name"].as_str() == Some(NODE)).then(|| o["id"].as_u64()).flatten().map(|i| i as u32)
    })
}

/// `pw-cli set-param` text for the gains.
pub fn params(gains: &[i8; 5]) -> String {
    let p: Vec<String> = gains.iter().enumerate().map(|(i, g)| format!("\"b{}:Gain\" {:.1}", i + 1, *g as f32)).collect();
    format!("{{ params = [ {} ] }}", p.join(" "))
}

fn pid_file() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("hearth-eq.pid")
}

/// Turns the equalizer on with these gains (PipeWire only): starts it, or
/// changes the running one live. `conf_path` is where its config is kept.
pub fn apply(gains: &[i8; 5], conf_path: &Path) -> Result<(), String> {
    if let Some(dir) = conf_path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    // The file always holds the gains, for the next start.
    std::fs::write(conf_path, conf(gains)).map_err(|e| format!("{}: {e}", conf_path.display()))?;
    if let Some(id) = node_id() {
        let out = Command::new("pw-cli")
            .args(["set-param", &id.to_string(), "Props", &params(gains)])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("pw-cli: {e}"))?;
        return if out.status.success() { Ok(()) } else { Err(format!("pw-cli: {}", String::from_utf8_lossy(&out.stderr).trim())) };
    }
    let pid = crate::spawn_detached("pipewire", &["-c", &conf_path.to_string_lossy()]).map_err(|e| format!("starting the equalizer: {e}"))?;
    let _ = std::fs::write(pid_file(), pid.to_string());
    for _ in 0..20 {
        if node_id().is_some() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("the equalizer did not start (is WirePlumber running?)".into())
}

/// Turns the equalizer off: sound goes straight to the output again.
/// Stops only Hearth's own equalizer client (`pipewire -c …hearth-eq…`
/// of this user), found by the pid Hearth saved or by its command line.
pub fn stop() {
    let mut pids: Vec<i32> = std::fs::read_to_string(pid_file()).ok().and_then(|s| s.trim().parse().ok()).into_iter().collect();
    // SAFETY: getuid(2) cannot fail.
    let uid = unsafe { libc::getuid() };
    if let Ok(o) = Command::new("pgrep").args(["-U", &uid.to_string(), "-f", "^pipewire -c .*hearth-eq"]).output() {
        pids.extend(String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| l.trim().parse::<i32>().ok()));
    }
    pids.sort_unstable();
    pids.dedup();
    for pid in pids {
        let ours = Command::new("ps")
            .args(["-o", "args=", "-p", &pid.to_string()])
            .output()
            .ok()
            .is_some_and(|o| is_ours(&String::from_utf8_lossy(&o.stdout)));
        if ours {
            // SAFETY: plain kill(2) on Hearth's own equalizer process.
            unsafe { libc::kill(pid, libc::SIGTERM) };
        }
    }
    let _ = std::fs::remove_file(pid_file());
}

/// A command line of Hearth's equalizer client.
fn is_ours(args: &str) -> bool {
    let a = args.trim();
    a.starts_with("pipewire -c ") && a.contains("hearth-eq")
}

// ---------------------------------------------------------------------------
// Hearth's own sounds without PipeWire: the same five bands in software.

/// One biquad (RBJ audio EQ cookbook), stereo state.
#[derive(Debug, Clone, Copy, Default)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [[f32; 2]; 2],
}

impl Biquad {
    fn new(shape: Shape, hz: f32, q: f32, db: f32, rate: f32) -> Biquad {
        let a = 10f32.powf(db / 40.0);
        let w = 2.0 * std::f32::consts::PI * hz.min(rate * 0.45) / rate;
        let (sn, cs) = w.sin_cos();
        let alpha = sn / (2.0 * q);
        let (b0, b1, b2, a0, a1, a2) = match shape {
            Shape::Peak => (1.0 + alpha * a, -2.0 * cs, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cs, 1.0 - alpha / a),
            Shape::LowShelf => {
                let s = 2.0 * a.sqrt() * alpha;
                (a * ((a + 1.0) - (a - 1.0) * cs + s), 2.0 * a * ((a - 1.0) - (a + 1.0) * cs), a * ((a + 1.0) - (a - 1.0) * cs - s), (a + 1.0) + (a - 1.0) * cs + s, -2.0 * ((a - 1.0) + (a + 1.0) * cs), (a + 1.0) + (a - 1.0) * cs - s)
            }
            Shape::HighShelf => {
                let s = 2.0 * a.sqrt() * alpha;
                (a * ((a + 1.0) + (a - 1.0) * cs + s), -2.0 * a * ((a - 1.0) + (a + 1.0) * cs), a * ((a + 1.0) + (a - 1.0) * cs - s), (a + 1.0) - (a - 1.0) * cs + s, 2.0 * ((a - 1.0) - (a + 1.0) * cs), (a + 1.0) - (a - 1.0) * cs - s)
            }
        };
        Biquad { b: [b0 / a0, b1 / a0, b2 / a0], a: [a1 / a0, a2 / a0], z: [[0.0; 2]; 2] }
    }

    fn run(&mut self, ch: usize, x: f32) -> f32 {
        // Transposed direct form II.
        let y = self.b[0] * x + self.z[ch][0];
        self.z[ch][0] = self.b[1] * x - self.a[0] * y + self.z[ch][1];
        self.z[ch][1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// The five bands over interleaved stereo.
#[derive(Debug, Clone)]
pub struct Biquads {
    bands: Vec<Biquad>,
}

impl Biquads {
    pub fn new(gains: &[i8; 5], rate: u32) -> Biquads {
        let bands = BANDS
            .iter()
            .zip(gains)
            .filter(|(_, g)| **g != 0)
            .map(|((hz, _, shape), g)| Biquad::new(*shape, *hz, if *shape == Shape::Peak { 1.0 } else { 0.7 }, *g as f32, rate as f32))
            .collect();
        Biquads { bands }
    }

    pub fn run(&mut self, stereo: &mut [f32]) {
        if self.bands.is_empty() {
            return;
        }
        for frame in stereo.as_chunks_mut::<2>().0.iter_mut() {
            for (ch, s) in frame.iter_mut().enumerate() {
                let mut x = *s;
                for b in &mut self.bands {
                    x = b.run(ch, x);
                }
                *s = x;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_and_custom() {
        assert_eq!(preset_of(&[0; 5]), "flat");
        assert_eq!(preset_of(&[6, 3, 0, 0, 0]), "bass");
        assert_eq!(preset_of(&[1, 0, 0, 0, 0]), "custom");
        assert!(PRESETS.iter().all(|p| p.2.iter().all(|g| g.abs() <= MAX_DB)));
        assert_eq!(preset_gains("custom"), None);
    }

    /// The config is what was checked live on PipeWire 1.6.12 (FreeBSD):
    /// five builtin biquads, smart filter in front of the default output.
    #[test]
    fn conf_has_the_bands_and_the_smart_filter() {
        let c = conf(&[3, 0, -2, 0, 6]);
        assert!(c.contains("name = b1 label = bq_lowshelf control = { \"Freq\" = 60.0 \"Q\" = 0.7 \"Gain\" = 3.0 }"), "{c}");
        assert!(c.contains("name = b3 label = bq_peaking control = { \"Freq\" = 1000.0 \"Q\" = 1.0 \"Gain\" = -2.0 }"));
        assert!(c.contains("label = bq_highshelf"));
        assert!(c.contains("node.name = \"hearth_eq\" media.class = Audio/Sink filter.smart = true"));
        assert!(c.contains("libpipewire-module-client-node"), "runs as its own client");
        assert_eq!(c.matches('{').count(), c.matches('}').count());
        assert_eq!(c.matches('[').count(), c.matches(']').count());
        assert_eq!(params(&[1, 0, 0, 0, -12]), "{ params = [ \"b1:Gain\" 1.0 \"b2:Gain\" 0.0 \"b3:Gain\" 0.0 \"b4:Gain\" 0.0 \"b5:Gain\" -12.0 ] }");
    }

    #[test]
    fn stops_only_its_own_client() {
        assert!(is_ours("pipewire -c /home/u/.local/share/hearth/audio/hearth-eq.conf\n"));
        assert!(!is_ours("pipewire"));
        assert!(!is_ours("pipewire-pulse"));
        assert!(!is_ours("vim hearth-eq.conf"));
    }

    #[test]
    fn finds_the_node_in_pw_dump() {
        let d = r#"[{"id":45,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"pcm0.play"}}},
                    {"id":64,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"hearth_eq"}}},
                    {"id":65,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"hearth_eq.out"}}}]"#;
        assert_eq!(find_node(d), Some(64));
        assert_eq!(find_node("[]"), None);
    }

    /// A +6 dB peak at 1 kHz lifts a 1 kHz tone by about 6 dB and leaves
    /// 60 Hz alone; flat does nothing.
    #[test]
    fn software_bands_shape_the_sound() {
        let rate = 44100;
        let level = |gains: [i8; 5], hz: f32| {
            let mut eq = Biquads::new(&gains, rate);
            let mut buf: Vec<f32> = (0..rate as usize).flat_map(|i| {
                let v = (2.0 * std::f32::consts::PI * hz * i as f32 / rate as f32).sin() * 0.25;
                [v, v]
            }).collect();
            eq.run(&mut buf);
            let tail = &buf[buf.len() / 2..];
            (tail.iter().map(|v| v * v).sum::<f32>() / tail.len() as f32).sqrt()
        };
        let base = level([0; 5], 1000.0);
        let up = level([0, 0, 6, 0, 0], 1000.0);
        let db = 20.0 * (up / base).log10();
        assert!((db - 6.0).abs() < 0.5, "{db} dB");
        let low = 20.0 * (level([0, 0, 6, 0, 0], 60.0) / level([0; 5], 60.0)).log10();
        assert!(low.abs() < 0.5, "{low} dB at 60 Hz");
    }
}
