//! Hearth's own sound: interface sounds, theme music and the microphone
//! test, mixed on one thread and played as one stream ("Hearth" in the
//! sound server's list, so it follows the output you choose and passes
//! through the equalizer).
//!
//! With a sound server the stream is `pacat` (the mic test reads with
//! `parec`); without one Hearth writes `/dev/dsp` itself. Nothing runs
//! while nothing plays: the stream closes after a quiet while.

use crate::decode::{RATE, Source, Stream, decode_all};
use crate::eq::Biquads;
use crate::server::Kind;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Interface sounds (one file each in a sound pack: `<name>.wav`, `.ogg`
/// or `.mp3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sfx {
    Move,
    Select,
    Back,
    Toggle,
    Page,
    Open,
    Close,
    Error,
}

impl Sfx {
    pub const ALL: [Sfx; 8] = [Sfx::Move, Sfx::Select, Sfx::Back, Sfx::Toggle, Sfx::Page, Sfx::Open, Sfx::Close, Sfx::Error];

    pub fn name(self) -> &'static str {
        match self {
            Sfx::Move => "move",
            Sfx::Select => "select",
            Sfx::Back => "back",
            Sfx::Toggle => "toggle",
            Sfx::Page => "page",
            Sfx::Open => "open",
            Sfx::Close => "close",
            Sfx::Error => "error",
        }
    }
}

/// A loaded sound pack: each sound as stereo at [`RATE`].
#[derive(Debug, Clone, Default)]
pub struct Pack {
    sounds: Vec<(Sfx, Arc<[f32]>)>,
    /// Files that would not load, and why.
    pub problems: Vec<String>,
}

impl Pack {
    /// Loads every sound `find` gives a source for.
    pub fn load(find: impl Fn(Sfx) -> Option<Source>) -> Pack {
        let mut p = Pack::default();
        for s in Sfx::ALL {
            match find(s).map(|src| decode_all(&src)) {
                Some(Ok(v)) => p.sounds.push((s, v.into())),
                Some(Err(e)) => p.problems.push(e),
                None => {}
            }
        }
        p
    }

    pub fn get(&self, s: Sfx) -> Option<Arc<[f32]>> {
        self.sounds.iter().find(|x| x.0 == s).map(|x| x.1.clone())
    }

    pub fn len(&self) -> usize {
        self.sounds.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sounds.is_empty()
    }
}

enum Cmd {
    Play(Sfx),
    Raw(Arc<[f32]>),
    Pack(Arc<Pack>),
    UiVolume(f32),
    Music(Vec<Source>),
    MusicVolume(f32),
    Hold(bool),
    Eq(Option<[i8; 5]>),
    Mic { on: bool, monitor: bool },
    Server(Kind, Option<String>),
    Reopen,
}

/// What the screen shows of the engine (read every frame, cheap).
#[derive(Debug, Default)]
pub struct Live {
    /// Microphone level 0..1 (peak, falling slowly), f32 bits.
    level: AtomicU32,
    /// The microphone sent something louder than a whisper since the test
    /// opened.
    heard: AtomicBool,
    /// The microphone test runs (a reader is open).
    mic_open: AtomicBool,
    pub now_playing: Mutex<Option<String>>,
    /// Why sound or the microphone does not work right now.
    pub problem: Mutex<Option<String>>,
}

impl Live {
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    pub fn heard(&self) -> bool {
        self.heard.load(Ordering::Relaxed)
    }

    pub fn mic_open(&self) -> bool {
        self.mic_open.load(Ordering::Relaxed)
    }

    pub fn now_playing(&self) -> Option<String> {
        self.now_playing.lock().ok().and_then(|g| g.clone())
    }

    pub fn problem(&self) -> Option<String> {
        self.problem.lock().ok().and_then(|g| g.clone())
    }

    fn set_problem(&self, p: Option<String>) {
        if let Ok(mut g) = self.problem.lock() {
            *g = p;
        }
    }
}

/// The handle the UI keeps. Cheap to clone; the thread ends with the last
/// handle.
#[derive(Clone)]
pub struct Engine {
    tx: Sender<Cmd>,
    pub live: Arc<Live>,
}

impl Engine {
    /// Starts the mixing thread (idle until something plays). It finds
    /// the sound server itself; `ensure_server` (the login session) starts
    /// one when none runs (see [`crate::server::ensure_running`]).
    pub fn start(ensure_server: bool) -> Engine {
        let (tx, rx) = channel();
        let live = Arc::new(Live::default());
        let l = live.clone();
        let _ = std::thread::Builder::new().name("hearth-audio".into()).spawn(move || {
            let kind = if ensure_server { crate::server::ensure_running() } else { crate::server::detect() };
            tracing::info!("audio: sound server: {}", kind.label());
            Mixer::new(kind, None, l).run(rx)
        });
        Engine { tx, live }
    }

    fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }

    pub fn play(&self, s: Sfx) {
        self.send(Cmd::Play(s));
    }

    /// A stereo sound (interleaved, [`RATE`]).
    pub fn play_raw(&self, v: Arc<[f32]>) {
        self.send(Cmd::Raw(v));
    }

    pub fn set_pack(&self, p: Arc<Pack>) {
        self.send(Cmd::Pack(p));
    }

    /// Interface sounds volume 0..1 (0 = off).
    pub fn set_ui_volume(&self, v: f32) {
        self.send(Cmd::UiVolume(v.clamp(0.0, 1.0)));
    }

    /// The music to loop (empty: none). The same list again does nothing.
    pub fn set_music(&self, tracks: Vec<Source>) {
        self.send(Cmd::Music(tracks));
    }

    pub fn set_music_volume(&self, v: f32) {
        self.send(Cmd::MusicVolume(v.clamp(0.0, 1.0)));
    }

    /// Music fades out and waits (a game runs, or console mode is left);
    /// false: it fades back in where it was.
    pub fn hold_music(&self, hold: bool) {
        self.send(Cmd::Hold(hold));
    }

    /// Shapes Hearth's own sounds (only without PipeWire, where the system
    /// equalizer does it for everything).
    pub fn set_eq(&self, gains: Option<[i8; 5]>) {
        self.send(Cmd::Eq(gains));
    }

    /// The microphone test: `on` reads the level; `monitor` plays it back.
    pub fn set_mic(&self, on: bool, monitor: bool) {
        self.send(Cmd::Mic { on, monitor });
    }

    /// The sound server (or OSS device) changed: reopen there.
    pub fn set_server(&self, kind: Kind, dsp: Option<String>) {
        self.send(Cmd::Server(kind, dsp));
    }

    /// The default output changed: reopen the stream so it lands there.
    pub fn reopen(&self) {
        self.send(Cmd::Reopen);
    }

    /// Plays a chime on the left, then the right (Test speakers).
    pub fn test_speakers(&self) {
        self.play_raw(test_chime().into());
    }
}

/// A short bell on the left, then on the right.
pub fn test_chime() -> Vec<f32> {
    let one = |hz: f32| -> Vec<f32> {
        let n = (RATE as f32 * 0.45) as usize;
        (0..n)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let e = (-t * 7.0).exp() * (t * 400.0).min(1.0);
                0.35 * e * ((2.0 * std::f32::consts::PI * hz * t).sin() + 0.3 * (2.0 * std::f32::consts::PI * hz * 2.76 * t).sin() * (-t * 12.0).exp())
            })
            .collect()
    };
    let l = one(784.0);
    let r = one(988.0);
    let gap = (RATE as f32 * 0.15) as usize;
    let mut out = Vec::with_capacity((l.len() + gap + r.len()) * 2);
    for v in &l {
        out.extend([*v, 0.0]);
    }
    out.extend(std::iter::repeat_n(0.0, gap * 2));
    for v in &r {
        out.extend([0.0, *v]);
    }
    out
}

/// Where the mix goes.
enum Out {
    Pulse { child: Child, stdin: ChildStdin },
    Oss(std::fs::File),
}

impl Out {
    fn open(kind: Kind, dsp: Option<&str>) -> Result<Out, String> {
        if kind.pulse() {
            let mut child = Command::new("pacat")
                .args([
                    "--playback",
                    "--raw",
                    "--format=s16le",
                    &format!("--rate={RATE}"),
                    "--channels=2",
                    "--latency-msec=30",
                    "--client-name=Hearth",
                    "--stream-name=Hearth sounds",
                    "--property=media.role=event",
                    "--property=application.icon_name=hearth",
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("pacat: {e}"))?;
            let stdin = child.stdin.take().ok_or("pacat: no input")?;
            Ok(Out::Pulse { child, stdin })
        } else {
            let path = dsp.unwrap_or("/dev/dsp");
            let (f, rate) = crate::oss::open_dsp(path, true, RATE, 2).map_err(|e| format!("{path}: {e}"))?;
            if rate != RATE {
                return Err(format!("{path} plays at {rate} Hz, not {RATE}"));
            }
            Ok(Out::Oss(f))
        }
    }

    fn write(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        match self {
            Out::Pulse { stdin, .. } => stdin.write_all(bytes),
            Out::Oss(f) => f.write_all(bytes),
        }
    }
}

impl Drop for Out {
    fn drop(&mut self) {
        if let Out::Pulse { child, .. } = self {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

struct Voice {
    samples: Arc<[f32]>,
    pos: usize,
    gain: f32,
}

struct Music {
    tracks: Vec<Source>,
    at: usize,
    stream: Option<Stream>,
    /// Envelope 0..1 and where it is heading.
    env: f32,
    target: f32,
    /// Tracks that would not open in a row (stops a list of bad files from
    /// spinning).
    failures: usize,
}

/// The microphone reader (its own thread).
struct Mic {
    stop: Arc<AtomicBool>,
    child: Option<Child>,
    ring: Arc<Mutex<VecDeque<f32>>>,
}

impl Drop for Mic {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(c) = &mut self.child {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

const BLOCK: usize = (RATE / 100) as usize; // 10 ms
/// How far ahead of the clock the mix is written (latency vs dropouts).
const LEAD: Duration = Duration::from_millis(40);
/// Close the stream after this long with nothing to play.
const IDLE_CLOSE: Duration = Duration::from_secs(20);

struct Mixer {
    kind: Kind,
    dsp: Option<String>,
    live: Arc<Live>,
    out: Option<Out>,
    /// Pacing: when the stream (re)started and frames written since.
    clock: Option<(Instant, u64)>,
    last_sound: Instant,
    retry_after: Option<Instant>,
    pack: Arc<Pack>,
    ui_volume: f32,
    voices: Vec<Voice>,
    music: Option<Music>,
    music_volume: f32,
    held: bool,
    eq: Option<Biquads>,
    mic: Option<Mic>,
    monitor: bool,
}

impl Mixer {
    fn new(kind: Kind, dsp: Option<String>, live: Arc<Live>) -> Mixer {
        Mixer {
            kind,
            dsp,
            live,
            out: None,
            clock: None,
            last_sound: Instant::now(),
            retry_after: None,
            pack: Arc::new(Pack::default()),
            ui_volume: 0.7,
            voices: Vec::new(),
            music: None,
            music_volume: 0.4,
            held: false,
            eq: None,
            mic: None,
            monitor: false,
        }
    }

    fn handle(&mut self, c: Cmd) {
        match c {
            Cmd::Play(s) => {
                if self.ui_volume > 0.0
                    && let Some(v) = self.pack.get(s)
                {
                    // A burst of moves (holding the stick) does not stack up.
                    if s == Sfx::Move {
                        self.voices.retain(|v| v.pos > BLOCK * 2 * 4);
                    }
                    self.voices.push(Voice { samples: v, pos: 0, gain: self.ui_volume });
                }
            }
            Cmd::Raw(v) => self.voices.push(Voice { samples: v, pos: 0, gain: 1.0 }),
            Cmd::Pack(p) => self.pack = p,
            Cmd::UiVolume(v) => self.ui_volume = v,
            Cmd::Music(tracks) => {
                if self.music.as_ref().map(|m| &m.tracks) == Some(&tracks) {
                    return;
                }
                self.music = (!tracks.is_empty()).then(|| Music { tracks, at: 0, stream: None, env: 0.0, target: if self.held { 0.0 } else { 1.0 }, failures: 0 });
                if self.music.is_none()
                    && let Ok(mut g) = self.live.now_playing.lock()
                {
                    *g = None;
                }
            }
            Cmd::MusicVolume(v) => self.music_volume = v,
            Cmd::Hold(h) => {
                self.held = h;
                if let Some(m) = &mut self.music {
                    m.target = if h { 0.0 } else { 1.0 };
                }
            }
            Cmd::Eq(g) => self.eq = g.map(|g| Biquads::new(&g, RATE)),
            Cmd::Mic { on, monitor } => {
                self.monitor = on && monitor;
                if !on {
                    self.mic = None;
                    self.live.mic_open.store(false, Ordering::Relaxed);
                    self.live.level.store(0, Ordering::Relaxed);
                } else if self.mic.is_none() {
                    self.live.heard.store(false, Ordering::Relaxed);
                    match open_mic(self.kind, self.dsp.as_deref(), self.live.clone()) {
                        Ok(m) => {
                            self.mic = Some(m);
                            self.live.mic_open.store(true, Ordering::Relaxed);
                        }
                        Err(e) => self.live.set_problem(Some(format!("Microphone: {e}"))),
                    }
                }
            }
            Cmd::Server(kind, dsp) => {
                self.kind = kind;
                self.dsp = dsp;
                self.out = None;
                self.retry_after = None;
                let was = self.mic.is_some();
                self.mic = None;
                if was {
                    self.handle(Cmd::Mic { on: true, monitor: self.monitor });
                }
            }
            Cmd::Reopen => {
                self.out = None;
                self.retry_after = None;
            }
        }
    }

    fn busy(&self) -> bool {
        !self.voices.is_empty() || self.monitor || self.music.as_ref().is_some_and(|m| m.target > 0.0 || m.env > 0.0)
    }

    fn run(mut self, rx: Receiver<Cmd>) {
        loop {
            // Commands: wait long while idle, not at all while playing.
            let wait = if self.busy() { Duration::ZERO } else { Duration::from_millis(500) };
            match rx.recv_timeout(wait) {
                Ok(c) => {
                    self.handle(c);
                    while let Ok(c) = rx.try_recv() {
                        self.handle(c);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if !self.busy() {
                if self.out.is_some() && self.last_sound.elapsed() > IDLE_CLOSE {
                    self.out = None;
                    self.clock = None;
                }
                continue;
            }
            self.last_sound = Instant::now();
            if self.out.is_none() {
                if self.retry_after.is_some_and(|t| Instant::now() < t) {
                    // Cannot play now: drop what would have played.
                    self.voices.clear();
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                }
                match Out::open(self.kind, self.dsp.as_deref()) {
                    Ok(o) => {
                        self.out = Some(o);
                        self.clock = None;
                        self.retry_after = None;
                        self.live.set_problem(None);
                    }
                    Err(e) => {
                        tracing::warn!("audio: {e}");
                        self.live.set_problem(Some(e));
                        self.retry_after = Some(Instant::now() + Duration::from_secs(5));
                        continue;
                    }
                }
            }
            // Pace: stay LEAD ahead of the wall clock.
            let now = Instant::now();
            let (start, frames) = *self.clock.get_or_insert((now, 0));
            let played = Duration::from_secs_f64(frames as f64 / RATE as f64);
            let elapsed = now - start;
            if played > elapsed + LEAD {
                std::thread::sleep((played - elapsed - LEAD).min(Duration::from_millis(10)));
                continue;
            }
            if elapsed > played + Duration::from_millis(30) {
                // We fell behind (or were idle): start the clock again.
                self.clock = Some((now, 0));
            }
            let block = self.mix();
            let bytes: Vec<u8> = block.iter().flat_map(|v| ((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
            let ok = self.out.as_mut().is_some_and(|o| o.write(&bytes).is_ok());
            if !ok {
                self.out = None;
                self.clock = None;
                self.retry_after = Some(Instant::now() + Duration::from_secs(2));
                continue;
            }
            if let Some(c) = &mut self.clock {
                c.1 += BLOCK as u64;
            }
        }
    }

    fn mix(&mut self) -> Vec<f32> {
        let mut buf = vec![0.0f32; BLOCK * 2];
        // Music.
        if let Some(m) = &mut self.music {
            let mut tmp = vec![0.0f32; BLOCK * 2];
            let mut got = 0;
            let mut tries = 0;
            while got < BLOCK && m.env.max(m.target) > 0.0 && tries < 3 {
                tries += 1;
                if m.stream.is_none() {
                    let src = &m.tracks[m.at % m.tracks.len()];
                    match Stream::open(src) {
                        Ok(s) => {
                            m.stream = Some(s);
                            m.failures = 0;
                            if let Ok(mut g) = self.live.now_playing.lock() {
                                *g = Some(src.title());
                            }
                        }
                        Err(e) => {
                            tracing::warn!("audio: music: {e}");
                            m.failures += 1;
                            m.at += 1;
                            if m.failures >= m.tracks.len() {
                                self.live.set_problem(Some(format!("Music: {e}")));
                                m.target = 0.0;
                                m.env = 0.0;
                            }
                            continue;
                        }
                    }
                }
                let s = m.stream.as_mut().expect("opened above");
                let n = s.fill(&mut tmp[got * 2..]);
                got += n;
                if got < BLOCK {
                    // End of the track: the next one.
                    m.stream = None;
                    m.at += 1;
                }
            }
            // Fades: 2 s in, 1 s out.
            for (i, frame) in tmp.as_chunks::<2>().0.iter().enumerate().take(got) {
                if m.env < m.target {
                    m.env = (m.env + 1.0 / (2.0 * RATE as f32)).min(m.target);
                } else if m.env > m.target {
                    m.env = (m.env - 1.0 / RATE as f32).max(m.target);
                }
                let g = m.env * m.env * self.music_volume;
                buf[2 * i] += frame[0] * g;
                buf[2 * i + 1] += frame[1] * g;
            }
            if m.target == 0.0 && m.env == 0.0 && got == 0 {
                // Held: keep the place in the track.
            }
        }
        // Interface sounds.
        self.voices.retain_mut(|v| {
            let n = (v.samples.len() - v.pos).min(BLOCK * 2);
            for (o, x) in buf.iter_mut().zip(&v.samples[v.pos..v.pos + n]) {
                *o += x * v.gain;
            }
            v.pos += n;
            v.pos < v.samples.len()
        });
        // Microphone monitor: what arrived, at most 120 ms behind.
        if self.monitor
            && let Some(m) = &self.mic
            && let Ok(mut ring) = m.ring.lock()
        {
            while ring.len() > (RATE as usize * 12 / 100) {
                ring.pop_front();
            }
            for i in 0..BLOCK.min(ring.len()) {
                let v = ring.pop_front().unwrap_or(0.0);
                buf[2 * i] += v;
                buf[2 * i + 1] += v;
            }
        }
        if let Some(eq) = &mut self.eq {
            eq.run(&mut buf);
        }
        buf
    }
}

/// Opens the default microphone and starts its reader thread.
fn open_mic(kind: Kind, dsp: Option<&str>, live: Arc<Live>) -> Result<Mic, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let ring = Arc::new(Mutex::new(VecDeque::new()));
    let (reader, child): (Box<dyn Read + Send>, Option<Child>) = if kind.pulse() {
        let mut c = Command::new("parec")
            .args(["--raw", "--format=s16le", &format!("--rate={RATE}"), "--channels=1", "--latency-msec=20", "--client-name=Hearth", "--stream-name=Microphone test"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("parec: {e}"))?;
        let out = c.stdout.take().ok_or("parec: no output")?;
        (Box::new(out), Some(c))
    } else {
        let path = dsp.unwrap_or("/dev/dsp");
        let (f, rate) = crate::oss::open_dsp(path, false, RATE, 1).map_err(|e| format!("{path}: {e}"))?;
        if rate != RATE {
            return Err(format!("{path} records at {rate} Hz"));
        }
        (Box::new(f), None)
    };
    let (s, r) = (stop.clone(), ring.clone());
    std::thread::Builder::new()
        .name("hearth-mic".into())
        .spawn(move || mic_loop(reader, s, r, live))
        .map_err(|e| e.to_string())?;
    Ok(Mic { stop, child, ring })
}

fn mic_loop(mut reader: Box<dyn Read + Send>, stop: Arc<AtomicBool>, ring: Arc<Mutex<VecDeque<f32>>>, live: Arc<Live>) {
    let mut buf = vec![0u8; BLOCK * 2];
    let mut level = 0.0f32;
    while !stop.load(Ordering::Relaxed) {
        if reader.read_exact(&mut buf).is_err() {
            break;
        }
        let samples: Vec<f32> = buf.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
        let peak = samples.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        // Rise at once, fall over about half a second.
        level = peak.max(level * 0.82);
        live.level.store(level.to_bits(), Ordering::Relaxed);
        if peak > 0.05 {
            live.heard.store(true, Ordering::Relaxed);
        }
        if let Ok(mut r) = ring.lock() {
            r.extend(samples);
            let cap = RATE as usize / 2;
            while r.len() > cap {
                r.pop_front();
            }
        }
    }
    live.mic_open.store(false, Ordering::Relaxed);
    live.level.store(0, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chime_is_left_then_right() {
        let c = test_chime();
        let half = c.len() / 4 * 2;
        let left: f32 = c[..half].as_chunks::<2>().0.iter().map(|f| f[0].abs()).sum();
        let right_early: f32 = c[..half].as_chunks::<2>().0.iter().map(|f| f[1].abs()).sum();
        let right_late: f32 = c[half..].as_chunks::<2>().0.iter().map(|f| f[1].abs()).sum();
        assert!(left > 10.0 && right_early == 0.0 && right_late > 10.0);
        assert!(c.iter().all(|v| v.abs() <= 1.0));
    }

    /// Mixing: a sound plays once at its gain; music fades in; held music
    /// fades out and keeps its place.
    #[test]
    fn mix_sounds_and_music() {
        let mut m = Mixer::new(Kind::None, None, Arc::new(Live::default()));
        m.handle(Cmd::Raw(vec![0.5f32; BLOCK * 2 + 10].into()));
        let a = m.mix();
        assert!(a.iter().all(|v| (*v - 0.5).abs() < 1e-6));
        let b = m.mix();
        assert!((b[0] - 0.5).abs() < 1e-6 && b[20] == 0.0, "the tail, then silence");
        assert!(!m.busy());
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes/default/Morning-Light/Morning-Light.mp3");
        m.handle(Cmd::Music(vec![Source::File(root)]));
        assert!(m.busy());
        let mut loud = 0.0f32;
        for _ in 0..300 {
            loud = m.mix().iter().fold(0.0f32, |a, v| a.max(v.abs()));
        }
        assert!(loud > 0.0005, "music plays after 3 s ({loud})");
        assert!(m.live.now_playing().as_deref() == Some("Morning Light"));
        m.handle(Cmd::Hold(true));
        for _ in 0..120 {
            m.mix();
        }
        let after = m.mix().iter().fold(0.0f32, |a, v| a.max(v.abs()));
        assert_eq!(after, 0.0, "held: silent after the fade");
        assert!(!m.busy(), "and nothing keeps the stream open");
    }
}
