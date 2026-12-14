//! Hearth's sound in the window (console mode): starts the sound engine,
//! keeps it in step with the config and theme (sound pack, music, volumes,
//! equalizer), and runs the sound server changes the Audio page asks for
//! off the UI thread. The engine itself is `hearth-audio`.

use super::{App, Message};
use hearth_audio::{Engine, Pack, Sfx, Source, Status, eq, server};
use hearth_theme::ThemeFile;
use iced::Task;
use std::sync::Arc;
use std::time::Instant;

/// A change to the sound server (the Audio page's live rows).
#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    Output(String),
    Volume(u8),
    Mute(bool),
    Input(String),
    InputVolume(u8),
    /// The microphone test plays you back (or stops).
    Monitor(bool),
    TestSpeakers,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Status(Box<Status>),
    /// A sound server change finished (Err: why not).
    Done(Do, Result<(), String>),
    /// The equalizer was switched or changed (Err: why not).
    Eq(Result<(), String>),
}

/// What was last handed to the engine, so `sync` only sends changes.
#[derive(Debug, Default, PartialEq, Clone)]
struct Sent {
    pack: Option<String>,
    ui_volume: Option<u32>,
    music: Option<Vec<Source>>,
    music_volume: Option<u32>,
    hold: Option<bool>,
    soft_eq: Option<Option<[i8; 5]>>,
}

#[derive(Default)]
pub struct Audio {
    pub engine: Option<Engine>,
    /// The sound server as last read (None: not read yet).
    pub status: Option<Status>,
    /// Sound packs offered: (label, config value).
    pub packs: Vec<(String, String)>,
    /// The microphone test plays you back.
    pub monitor: bool,
    /// The equalizer state last applied: (on, gains), and whether a change
    /// is being applied now.
    eq_applied: Option<(bool, [i8; 5])>,
    eq_busy: bool,
    /// Why the equalizer is not working (shown on its page).
    pub eq_problem: Option<String>,
    sent: Sent,
    /// Last status read (the page reads again after a while).
    read_at: Option<Instant>,
    reading: bool,
}

impl Audio {
    pub fn kind(&self) -> server::Kind {
        self.status.as_ref().map_or_else(Default::default, |s| s.kind)
    }
}

/// Plays an interface sound (console mode only).
pub fn play(app: &App, s: Sfx) {
    if let Some(e) = &app.audio.engine {
        e.play(s);
    }
}

fn source(f: ThemeFile) -> Source {
    match f {
        ThemeFile::Path(p) => Source::File(p),
        ThemeFile::Builtin(n, b) => Source::Static(b, n),
    }
}

/// The theme a sound pack comes from ("" = the theme in use).
fn pack_theme(app: &App, key: &str) -> Option<hearth_theme::Loaded> {
    if key.is_empty() || key == app.ctx.config.console.theme {
        return Some(app.theme.clone());
    }
    match hearth_theme::load(&app.ctx.paths.data_dir, key) {
        Ok(t) => Some(t),
        Err(e) => {
            tracing::warn!("sound pack {key}: {e}");
            None
        }
    }
}

fn load_pack(t: &hearth_theme::Loaded) -> Pack {
    let s = &t.theme.sounds;
    let p = Pack::load(|sfx| hearth_theme::sound_file(t.dir.as_deref(), &s.pack, sfx.name()).map(source));
    for e in &p.problems {
        tracing::warn!("sound pack {}: {e}", s.pack_name);
    }
    p
}

/// The packs to offer: the theme's own first, then every theme's pack.
pub fn packs(app: &App) -> Vec<(String, String)> {
    let mut v = vec![(format!("The theme's own · {}", app.theme.theme.sounds.pack_name), String::new())];
    let mut names = vec![hearth_theme::DEFAULT_NAME.to_owned()];
    if let Ok(d) = std::fs::read_dir(app.ctx.paths.data_dir.join("themes")) {
        let mut more: Vec<String> = d.flatten().filter(|e| e.path().join(hearth_theme::FILE).is_file()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n != hearth_theme::DEFAULT_NAME).collect();
        more.sort();
        names.extend(more);
    }
    for n in names {
        if let Ok(t) = hearth_theme::load(&app.ctx.paths.data_dir, &n) {
            let theme_name = if t.theme.theme.name.is_empty() { n.clone() } else { t.theme.theme.name.clone() };
            v.push((format!("{} ({theme_name})", t.theme.sounds.pack_name), n));
        }
    }
    v
}

/// The theme's music, in order.
fn music(t: &hearth_theme::Loaded) -> Vec<Source> {
    t.theme.sounds.music.iter().filter_map(|m| hearth_theme::theme_file(t.dir.as_deref(), m)).map(source).collect()
}

/// Puts the engine in step with the config, the theme and what runs now.
/// Cheap when nothing changed (called after every console message).
pub fn sync(app: &mut App) -> Task<Message> {
    let console = app.console.is_some();
    if !console {
        if let Some(e) = &app.audio.engine {
            e.hold_music(true);
            e.set_mic(false, false);
        }
        return Task::none();
    }
    // Screenshot runs stay silent (no engine; the rows still read the server).
    if std::env::var_os("HEARTH_SCREENSHOT").is_some() {
        return if app.audio.status.is_none() && !app.audio.reading { refresh(app) } else { Task::none() };
    }
    let in_session = crate::session::in_session();
    let engine = app.audio.engine.get_or_insert_with(|| Engine::start(in_session)).clone();
    let cfg = app.ctx.config.audio.clone();
    let mut sent = app.audio.sent.clone();
    let pack_key = format!("{}|{}", cfg.sound_pack, if cfg.sound_pack.is_empty() { app.ctx.config.console.theme.clone() } else { String::new() });
    if sent.pack.as_deref() != Some(pack_key.as_str()) {
        let theme = pack_theme(app, &cfg.sound_pack).unwrap_or_else(|| app.theme.clone());
        engine.set_pack(Arc::new(load_pack(&theme)));
        sent.pack = Some(pack_key);
    }
    let ui = if cfg.ui_sounds { cfg.ui_volume.min(100) as u32 } else { 0 };
    if sent.ui_volume != Some(ui) {
        engine.set_ui_volume(ui as f32 / 100.0);
        sent.ui_volume = Some(ui);
    }
    let tracks = if cfg.music { music(&app.theme) } else { Vec::new() };
    if sent.music.as_ref() != Some(&tracks) {
        engine.set_music(tracks.clone());
        sent.music = Some(tracks);
    }
    let mv = cfg.music_volume.min(100) as u32;
    if sent.music_volume != Some(mv) {
        engine.set_music_volume(mv as f32 / 100.0);
        sent.music_volume = Some(mv);
    }
    // Music waits while a game from Hearth runs.
    let hold = !app.running.is_empty();
    if sent.hold != Some(hold) {
        engine.hold_music(hold);
        sent.hold = Some(hold);
    }
    // Without PipeWire the equalizer shapes Hearth's own sounds only.
    let kind = app.audio.kind();
    let soft = (cfg.eq && app.audio.status.is_some() && kind != server::Kind::PipeWire).then_some(cfg.eq_gains);
    if sent.soft_eq != Some(soft) {
        engine.set_eq(soft);
        sent.soft_eq = Some(soft);
    }
    app.audio.sent = sent;
    let mut tasks = vec![sync_eq(app)];
    if app.audio.status.is_none() && !app.audio.reading {
        tasks.push(refresh(app));
    }
    Task::batch(tasks)
}

/// Applies the equalizer (PipeWire) when the config differs from what
/// runs. One change at a time; the next sync picks up later changes.
fn sync_eq(app: &mut App) -> Task<Message> {
    if app.audio.kind() != server::Kind::PipeWire || app.audio.eq_busy {
        return Task::none();
    }
    let want = (app.ctx.config.audio.eq, app.ctx.config.audio.eq_gains);
    if app.audio.eq_applied == Some(want) {
        return Task::none();
    }
    // At start with the equalizer off, leave the system alone (it may
    // have been stopped by hand); turning it off later does stop it.
    if app.audio.eq_applied.is_none() && !want.0 {
        app.audio.eq_applied = Some(want);
        return Task::none();
    }
    app.audio.eq_busy = true;
    app.audio.eq_applied = Some(want);
    let conf = app.ctx.paths.data_dir.join("audio").join("hearth-eq.conf");
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || {
                if want.0 {
                    eq::apply(&want.1, &conf)
                } else {
                    eq::stop();
                    Ok(())
                }
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r)
        },
        |r| Message::Audio(Msg::Eq(r)),
    )
}

/// The theme was loaded again: its sounds and music may be new.
pub fn theme_changed(app: &mut App) -> Task<Message> {
    app.audio.sent.pack = None;
    app.audio.sent.music = None;
    if app.audio.status.is_some() {
        app.audio.packs = packs(app);
    }
    sync(app)
}

/// Reads the sound server again (off the UI thread).
pub fn refresh(app: &mut App) -> Task<Message> {
    app.audio.reading = true;
    app.audio.packs = packs(app);
    Task::perform(async { tokio::task::spawn_blocking(server::status).await.unwrap_or_default() }, |s| Message::Audio(Msg::Status(Box::new(s))))
}

/// Reads again when the last read is older than a few seconds (the Audio
/// page is open: volume may be changed by another program).
pub fn refresh_if_stale(app: &mut App) -> Task<Message> {
    if app.audio.reading || app.audio.read_at.is_some_and(|t| t.elapsed().as_secs() < 3) {
        return Task::none();
    }
    refresh(app)
}

/// Runs a change of the Audio page. The status is updated at once (the row
/// moves without waiting); the server is told off the UI thread.
pub fn run(app: &mut App, d: Do) -> Task<Message> {
    let kind = app.audio.kind();
    if let Some(s) = app.audio.status.as_mut() {
        match &d {
            Do::Output(id) => s.output = Some(id.clone()),
            Do::Volume(v) => {
                s.volume = Some(*v);
                s.muted = *v == 0 && s.muted;
            }
            Do::Mute(m) => s.muted = *m,
            Do::Input(id) => s.input = Some(id.clone()),
            Do::InputVolume(v) => s.in_volume = Some(*v),
            _ => {}
        }
    }
    match d {
        Do::Monitor(on) => {
            app.audio.monitor = on;
            if let Some(e) = &app.audio.engine {
                e.set_mic(true, on);
            }
            return Task::none();
        }
        Do::TestSpeakers => {
            if let Some(e) = &app.audio.engine {
                e.test_speakers();
            }
            return Task::none();
        }
        _ => {}
    }
    let job = d.clone();
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || match &job {
                Do::Output(id) => server::set_output(kind, id),
                Do::Volume(v) => server::set_volume(kind, *v),
                Do::Mute(m) => server::set_mute(kind, *m),
                Do::Input(id) => server::set_input(kind, id),
                Do::InputVolume(v) => server::set_input_volume(kind, *v),
                Do::Monitor(_) | Do::TestSpeakers => Ok(()),
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r)
        },
        move |r| Message::Audio(Msg::Done(d.clone(), r)),
    )
}

/// The microphone test opens or closes (the Audio page's Microphone).
pub fn mic_test(app: &mut App, on: bool) {
    if !on {
        app.audio.monitor = false;
    }
    if let Some(e) = &app.audio.engine {
        e.set_mic(on, on && app.audio.monitor);
    }
}

/// Plays a pack's "select" sound (the Sound pack picker, while choosing).
pub fn preview_pack(app: &App, key: &str) {
    let Some(e) = &app.audio.engine else { return };
    if !app.ctx.config.audio.ui_sounds {
        return;
    }
    let Some(t) = pack_theme(app, key) else { return };
    if let Some(f) = hearth_theme::sound_file(t.dir.as_deref(), &t.theme.sounds.pack, Sfx::Select.name())
        && let Ok(v) = hearth_audio::decode::decode_all(&source(f))
    {
        let g = app.ctx.config.audio.ui_volume.min(100) as f32 / 100.0;
        e.play_raw(v.into_iter().map(|x| x * g).collect::<Vec<f32>>().into());
    }
}

pub fn update(app: &mut App, m: Msg) -> Task<Message> {
    match m {
        Msg::Status(s) => {
            let old = app.audio.kind();
            let new = s.kind;
            app.audio.status = Some(*s);
            app.audio.reading = false;
            app.audio.read_at = Some(Instant::now());
            if let Some(e) = &app.audio.engine
                && old != new
            {
                e.set_server(new, None);
            }
            sync(app)
        }
        Msg::Done(d, r) => {
            match r {
                Ok(()) => {
                    if matches!(d, Do::Output(_))
                        && let Some(e) = &app.audio.engine
                    {
                        // Hearth's own stream moves to the new output too.
                        e.reopen();
                    }
                }
                Err(why) => super::console::runes_note(app, why),
            }
            refresh(app)
        }
        Msg::Eq(r) => {
            app.audio.eq_busy = false;
            app.audio.eq_problem = r.err();
            if let Some(p) = &app.audio.eq_problem {
                tracing::warn!("audio: equalizer: {p}");
                // Try again on the next change, not in a loop.
                app.audio.eq_applied = Some((app.ctx.config.audio.eq, app.ctx.config.audio.eq_gains));
            }
            sync(app)
        }
    }
}
