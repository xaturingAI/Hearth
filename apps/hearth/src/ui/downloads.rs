//! The Downloads page and Steam installs, updates and verifies from the
//! window (no Steam client). Every download Hearth makes (games, mods,
//! tools) is an entry in `App::transfers` (`hearth_core::downloads`).

use super::{App, Message};
use crate::steam_install::{self, Event, Job, Library};
use hearth_steam::content::install::Cancel;
use iced::Task;
use iced::futures::SinkExt;
use tokio::sync::mpsc::unbounded_channel;

#[derive(Clone)]
pub struct Download {
    pub status: String,
    pub done: u64,
    pub total: u64,
    pub downloaded: u64,
    pub started: std::time::Instant,
    pub cancel: Cancel,
    /// Its entry on the Downloads page.
    pub reg: u64,
}

impl Download {
    pub fn fraction(&self) -> f32 {
        if self.total == 0 { 0.0 } else { self.done as f32 / self.total as f32 }
    }
    pub fn speed_text(&self) -> String {
        let secs = self.started.elapsed().as_secs_f64().max(1.0);
        format!("{:.0} MB downloaded · {:.1} MB/s", self.downloaded as f64 / 1e6, self.downloaded as f64 / 1e6 / secs)
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    /// Install, update or verify (same pipeline).
    Start(i64),
    /// An Epic install, update, verify or link.
    EpicStart(i64, crate::epic_install::Mode),
    Pause(i64),
    Library(Library),
    Event(i64, Event),
    /// me3 download finished: (Downloads entry, tag or error).
    Me3Done(u64, Result<String, String>),
    /// Bytes so far / in all for a Downloads entry.
    Bytes(u64, u64, Option<u64>),
    /// Start an ended (or paused) entry again.
    Again(u64),
    /// Pause a running Steam install (by Downloads entry).
    PauseEntry(u64),
    /// Show only this kind (None: everything).
    Filter(Option<hearth_core::downloads::Kind>),
    ClearHistory,
    Remove(u64),
    /// `[downloads] parallel` (applies to downloads started after).
    Parallel(u8),
    /// `[downloads] limit_mb` (applies at once, to running ones too).
    Limit(u32),
    /// `[downloads] gentle_disk` (applies to downloads started after).
    Gentle(bool),
}

/// Pieces-at-once choices offered.
pub const PARALLEL_CHOICES: [u8; 5] = [2, 4, 8, 16, 32];
/// Speed limits offered, MB/s (0 = no limit).
pub const LIMIT_CHOICES: [u32; 7] = [0, 1, 2, 5, 10, 25, 50];

/// "No limit", "5 MB/s".
pub fn limit_label(mb: u32) -> String {
    if mb == 0 { "No limit".into() } else { format!("{mb} MB/s") }
}

fn save_downloads(app: &mut App) {
    app.dl_limit.set_mb(app.ctx.config.downloads.limit_mb);
    if let Err(e) = app.ctx.save_config() {
        tracing::warn!("saving config: {e}");
    }
}

/// Downloads and installs the latest me3, as an entry on the Downloads
/// page. Done goes to every page that shows me3 (they read its state).
pub fn me3_install(app: &mut App) -> Task<Message> {
    use hearth_core::downloads::{Again, Kind, New, State};
    if app.transfers.active_for(&Again::Me3).is_some() {
        return Task::none();
    }
    let reg = app.transfers.add(
        New {
            kind: Kind::Tool,
            title: "me3 (mod loader for FromSoftware games)".into(),
            game: None,
            source: "GitHub".into(),
            detail: "garyttierney/me3 · latest release · me3-windows-amd64.zip".into(),
            url: Some("https://github.com/garyttierney/me3/releases/latest".into()),
            again: Some(Again::Me3),
        },
        State::Downloading,
    );
    let data = app.ctx.paths.data_dir.clone();
    let stream = iced::stream::channel(16, async move |mut out: iced::futures::channel::mpsc::Sender<Message>| {
        let (tx, mut rx) = unbounded_channel::<(u64, Option<u64>)>();
        let mut last = std::time::Instant::now();
        let mut progress = move |d: u64, t: Option<u64>| {
            if last.elapsed().as_millis() >= 250 {
                last = std::time::Instant::now();
                let _ = tx.send((d, t));
            }
        };
        let work = crate::me3::install_latest_with(&data, &mut progress);
        tokio::pin!(work);
        let r = loop {
            tokio::select! {
                Some((d, t)) = rx.recv() => { let _ = out.send(Message::Downloads(Msg::Bytes(reg, d, t))).await; }
                r = &mut work => break r,
            }
        };
        let _ = out.send(Message::Downloads(Msg::Me3Done(reg, r.map_err(|e| e.to_string())))).await;
    });
    Task::run(stream, |m| m)
}

pub fn update(app: &mut App, m: Msg) -> Task<Message> {
    match m {
        Msg::Library(l) => app.install_library = Some(l.path),
        Msg::Filter(k) => app.dl_filter = k,
        Msg::Parallel(n) => {
            app.ctx.config.downloads.parallel = n.clamp(1, hearth_core::config::DownloadsConfig::MAX_PARALLEL);
            save_downloads(app);
        }
        Msg::Limit(mb) => {
            app.ctx.config.downloads.limit_mb = mb;
            save_downloads(app);
        }
        Msg::Gentle(on) => {
            app.ctx.config.downloads.gentle_disk = on;
            save_downloads(app);
        }
        Msg::Bytes(reg, d, t) => app.transfers.progress(reg, t.map(|t| d as f32 / t.max(1) as f32), Some((d, t.unwrap_or(0)))),
        Msg::ClearHistory => app.transfers.clear_history(),
        Msg::Remove(id) => app.transfers.remove(id),
        Msg::PauseEntry(id) => {
            if let Some(hearth_core::downloads::Again::Steam { game_id } | hearth_core::downloads::Again::Epic { game_id }) = app.transfers.get(id).and_then(|e| e.again.clone()) {
                return update(app, Msg::Pause(game_id));
            }
        }
        Msg::Again(id) => {
            use hearth_core::downloads::Again;
            let Some(e) = app.transfers.get(id).cloned() else { return Task::none() };
            match e.again {
                Some(Again::Steam { game_id }) => return update(app, Msg::Start(game_id)),
                Some(Again::Epic { game_id }) => {
                    let root = crate::epic_install::default_root(&app.ctx.config);
                    return update(app, Msg::EpicStart(game_id, crate::epic_install::Mode::Install { root }));
                }
                Some(Again::Nexus { game_id, domain, mod_id, file_id }) => {
                    // A paused/failed entry is replaced by the new attempt.
                    app.transfers.remove(id);
                    return Task::done(Message::Nexus(super::nexus::Msg::Download(game_id, domain, mod_id, file_id, e.title)));
                }
                Some(Again::Me3) => {
                    app.transfers.remove(id);
                    return me3_install(app);
                }
                None => {}
            }
        }
        Msg::Me3Done(reg, r) => {
            use hearth_core::downloads::State;
            match &r {
                Ok(tag) => app.transfers.set(reg, State::Done, format!("me3 {tag} installed")),
                Err(e) => app.transfers.set(reg, State::Failed(e.clone()), ""),
            }
            let note = r.map(|t| format!("me3 {t} installed (github.com/garyttierney/me3, MIT/Apache-2.0). Turn on \"Play starts me3\" to use it."));
            if let Some(p) = app.mods.as_mut() {
                p.set_note(note.clone());
            }
            super::console::hub::set_note(app, note);
        }
        Msg::Start(id) => {
            if app.downloads.contains_key(&id) {
                return Task::none();
            }
            let Some(g) = app.game(id).cloned() else { return Task::none() };
            let Ok(appid) = g.provider_game_id.parse::<u32>() else { return Task::none() };
            let library = g
                .install
                .as_ref()
                .filter(|i| !i.offline)
                .and_then(|i| steam_install::library_of(&i.path))
                .or_else(|| app.install_library.clone());
            let cancel = Cancel::default();
            use hearth_core::downloads::{Again, Kind, New, State};
            let again = Again::Steam { game_id: id };
            // Resuming a paused install continues its entry.
            let reg = match app.transfers.active_for(&again).map(|e| e.id) {
                Some(r) => {
                    app.transfers.set(r, State::Queued, "resuming");
                    r
                }
                None => app.transfers.add(
                    New {
                        kind: Kind::Game,
                        title: g.title.clone(),
                        game: Some((id, g.title.clone())),
                        source: "Steam".into(),
                        detail: format!("app {appid} · depots from Steam's servers (no Steam client)"),
                        url: Some(format!("https://store.steampowered.com/app/{appid}")),
                        again: Some(again),
                    },
                    State::Queued,
                ),
            };
            app.downloads.insert(
                id,
                Download { status: "Starting…".into(), done: 0, total: 0, downloaded: 0, started: std::time::Instant::now(), cancel: cancel.clone(), reg },
            );
            app.launch_error = None;
            let job = Job { paths: app.ctx.paths.clone(), config: app.ctx.config.clone(), secrets: app.ctx.secrets.clone(), appid, library, limit: app.dl_limit.clone() };
            let stream = iced::stream::channel(32, async move |mut out: iced::futures::channel::mpsc::Sender<Message>| {
                let (tx, mut rx) = unbounded_channel();
                let work = tokio::spawn(steam_install::run(job, tx, cancel));
                let mut last = std::time::Instant::now();
                while let Some(ev) = rx.recv().await {
                    // Progress at most 4 times a second; everything else at once.
                    if matches!(ev, Event::Progress { .. }) && last.elapsed().as_millis() < 250 {
                        continue;
                    }
                    last = std::time::Instant::now();
                    let _ = out.send(Message::Downloads(Msg::Event(id, ev))).await;
                }
                let _ = work.await;
                let _ = out.send(Message::Downloads(Msg::Event(id, Event::Phase("finished".into())))).await;
            });
            return Task::run(stream, |m| m);
        }
        Msg::EpicStart(id, mode) => {
            if app.downloads.contains_key(&id) {
                return Task::none();
            }
            let Some(g) = app.game(id).cloned() else { return Task::none() };
            let cancel = Cancel::default();
            use hearth_core::downloads::{Again, Kind, New, State};
            let again = Again::Epic { game_id: id };
            let what = match &mode {
                crate::epic_install::Mode::Install { .. } => "install",
                crate::epic_install::Mode::Update => "update",
                crate::epic_install::Mode::Verify => "verify files",
                crate::epic_install::Mode::Link { .. } => "use the copy on disk",
            };
            let reg = match app.transfers.active_for(&again).map(|e| e.id) {
                Some(r) => {
                    app.transfers.set(r, State::Queued, "resuming");
                    r
                }
                None => app.transfers.add(
                    New {
                        kind: Kind::Game,
                        title: g.title.clone(),
                        game: Some((id, g.title.clone())),
                        source: "Epic Games".into(),
                        detail: format!("{what} · from Epic's CDN (no Epic launcher)"),
                        url: None,
                        again: Some(again),
                    },
                    State::Queued,
                ),
            };
            app.downloads.insert(
                id,
                Download { status: "Starting…".into(), done: 0, total: 0, downloaded: 0, started: std::time::Instant::now(), cancel: cancel.clone(), reg },
            );
            app.launch_error = None;
            let job = crate::epic_install::Job { paths: app.ctx.paths.clone(), secrets: app.ctx.secrets.clone(), app_name: g.provider_game_id.clone(), mode, pace: hearth_core::pace::Pace::new(&app.ctx.config.downloads, app.dl_limit.clone()) };
            let flag = cancel.flag();
            let stream = iced::stream::channel(32, async move |mut out: iced::futures::channel::mpsc::Sender<Message>| {
                let (tx, mut rx) = unbounded_channel();
                let work = tokio::spawn(crate::epic_install::run(job, tx, flag));
                let mut last = std::time::Instant::now();
                while let Some(ev) = rx.recv().await {
                    if matches!(ev, Event::Progress { .. }) && last.elapsed().as_millis() < 250 {
                        continue;
                    }
                    last = std::time::Instant::now();
                    let _ = out.send(Message::Downloads(Msg::Event(id, ev))).await;
                }
                let _ = work.await;
                let _ = out.send(Message::Downloads(Msg::Event(id, Event::Phase("finished".into())))).await;
            });
            return Task::run(stream, |m| m);
        }
        Msg::Pause(id) => {
            if let Some(d) = app.downloads.get_mut(&id) {
                d.cancel.cancel();
                d.status = "Pausing…".into();
            }
        }
        Msg::Event(id, ev) => {
            use hearth_core::downloads::State;
            let reg = app.downloads.get(&id).map(|d| d.reg);
            match ev {
                Event::Phase(p) if p == "finished" => {
                    if let Some(d) = app.downloads.remove(&id) {
                        // Ended without Done/Failed (should not happen): close it.
                        if app.transfers.get(d.reg).is_some_and(|e| e.state.active()) {
                            app.transfers.set(d.reg, State::Failed("stopped".into()), "");
                        }
                        app.reload();
                    }
                }
                Event::Phase(p) => {
                    if let Some(r) = reg {
                        let st = if p.to_lowercase().contains("verif") || p.to_lowercase().contains("writ") { State::Installing } else { State::Downloading };
                        app.transfers.set(r, st, p.clone());
                    }
                    if let Some(d) = app.downloads.get_mut(&id) {
                        d.status = p;
                    }
                }
                Event::Progress { done, total, downloaded } => {
                    if let Some(d) = app.downloads.get_mut(&id) {
                        (d.done, d.total, d.downloaded) = (done, total, downloaded);
                        let frac = d.fraction();
                        app.transfers.progress(d.reg, Some(frac), Some((done, total)));
                    }
                }
                Event::Done { downloaded } => {
                    if let Some(r) = reg {
                        app.transfers.set(r, State::Done, format!("installed · {:.0} MB downloaded", downloaded as f64 / 1e6));
                    }
                    app.downloads.remove(&id);
                    app.reload();
                    app.sync_note = Some("Install finished.".into());
                }
                Event::Failed(e) => {
                    let paused = app.downloads.get(&id).is_some_and(|d| d.cancel.is_cancelled());
                    if let Some(r) = reg {
                        app.transfers.set(r, if paused { State::Paused } else { State::Failed(e.clone()) }, if paused { "paused: resumes where it stopped" } else { "" });
                    }
                    app.downloads.remove(&id);
                    app.reload();
                    app.launch_error = Some((id, if paused { "Paused. Press Install to continue where it stopped.".into() } else { e }));
                }
            }
        }
    }
    Task::none()
}

/// "just now", "5 min ago", "3 h ago", "2 days ago".
fn ago(t: i64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    match now - t {
        s if s < 60 => "just now".into(),
        s if s < 3600 => format!("{} min ago", s / 60),
        s if s < 172_800 => format!("{} h ago", s / 3600),
        s => format!("{} days ago", s / 86400),
    }
}

/// The Downloads page: what is downloading now (with where it comes from
/// and what it is for), then the history.
pub fn view(app: &App) -> iced::Element<'_, Message> {
    use hearth_core::downloads::{Again, Entry, Kind, State};
    use iced::widget::{button, column, container, progress_bar, row, rule, scrollable, space, text};
    use iced::{Alignment, Length};
    let m = Message::Downloads;
    let shown = |e: &&Entry| app.dl_filter.is_none_or(|k| e.kind == k);
    let mut filters = row![text("Show").size(13)].spacing(6).align_y(Alignment::Center);
    for (label, k) in [("All", None), ("Games", Some(Kind::Game)), ("Mods", Some(Kind::Mod)), ("Tools", Some(Kind::Tool))] {
        filters = filters.push(button(text(label).size(13)).style(if app.dl_filter == k { button::primary } else { button::secondary }).on_press(m(Msg::Filter(k))));
    }
    filters = filters.push(space::horizontal());
    filters = filters.push(button(text("Clear history").size(13)).style(button::secondary).on_press_maybe(app.transfers.history().next().map(|_| m(Msg::ClearHistory))));
    // How hard game downloads go (Steam and Epic).
    let dc = &app.ctx.config.downloads;
    let choice = |label: String, on: bool, msg: Message| button(text(label).size(12)).style(if on { button::primary } else { button::secondary }).on_press(msg);
    let mut speed = row![text("Speed limit").size(13).width(150)].spacing(4).align_y(Alignment::Center);
    for mb in LIMIT_CHOICES {
        speed = speed.push(choice(limit_label(mb), dc.limit_mb == mb, m(Msg::Limit(mb))));
    }
    if !LIMIT_CHOICES.contains(&dc.limit_mb) {
        speed = speed.push(text(format!("({} from config.toml)", limit_label(dc.limit_mb))).size(12));
    }
    let mut at_once = row![text("Pieces at once").size(13).width(150)].spacing(4).align_y(Alignment::Center);
    for n in PARALLEL_CHOICES {
        at_once = at_once.push(choice(n.to_string(), dc.parallel() == n as usize, m(Msg::Parallel(n))));
    }
    at_once = at_once.push(text("fewer is gentler on slow disks and wifi").size(12));
    let gentle = iced::widget::toggler(dc.gentle_disk)
        .label("Gentle on slow disks (wait for the disk every 64 MB, so the system stays responsive)")
        .text_size(13)
        .on_toggle(move |on| m(Msg::Gentle(on)));
    let settings = column![
        speed,
        at_once,
        gentle,
        text("The speed limit applies at once; the other two apply to downloads started after.").size(11),
    ]
    .spacing(6);
    let card = |e: &Entry| -> iced::Element<'_, Message> {
        let for_game = e.game.as_ref().map(|(_, t)| format!("for {t} · ")).unwrap_or_default();
        let detail = if e.detail.is_empty() { String::new() } else { format!(" ({})", e.detail) };
        let mut buttons = row![].spacing(6);
        let steam_live = matches!(&e.again, Some(Again::Steam { game_id } | Again::Epic { game_id }) if app.downloads.contains_key(game_id));
        match &e.state {
            State::Downloading | State::Queued | State::Installing if steam_live => {
                buttons = buttons.push(button(text("Pause").size(12)).style(button::secondary).on_press(m(Msg::PauseEntry(e.id))));
            }
            State::Paused => buttons = buttons.push(button(text("Resume").size(12)).style(button::primary).on_press(m(Msg::Again(e.id)))),
            State::Failed(_) | State::Cancelled if e.again.is_some() => {
                buttons = buttons.push(button(text("Try again").size(12)).style(button::primary).on_press(m(Msg::Again(e.id))));
            }
            _ => {}
        }
        if let Some(url) = &e.url {
            let q = format!("Open {url} in {}?", app.nexus.browser_name());
            let label = if matches!(e.state, State::Waiting(_)) { "Open its download page" } else { "Open its page" };
            buttons = buttons.push(button(text(label).size(12)).style(button::text).on_press(Message::Nexus(super::nexus::Msg::AskOpen(q, url.clone()))));
        }
        if !e.state.active() {
            buttons = buttons.push(button(text("Remove").size(12)).style(button::text).on_press(m(Msg::Remove(e.id))));
        }
        let (status, style): (String, fn(&iced::Theme) -> text::Style) = match &e.state {
            State::Waiting(w) => (format!("Waiting: {w}"), text::warning),
            State::Queued => ("Queued".into(), text::default),
            State::Downloading => ("Downloading".into(), text::default),
            State::Installing => ("Installing".into(), text::default),
            State::Paused => ("Paused".into(), text::warning),
            State::Done => (format!("✓ Done {}", e.ended.map(ago).unwrap_or_default()), text::default),
            State::Failed(why) => (format!("Failed {}: {why}", e.ended.map(ago).unwrap_or_default()), text::danger),
            State::Cancelled => ("Cancelled".into(), text::warning),
        };
        let speed = match &e.again {
            Some(Again::Steam { game_id } | Again::Epic { game_id }) => app.downloads.get(game_id).map(|d| format!(" · {}", d.speed_text())).unwrap_or_default(),
            _ => e.bytes.filter(|(_, t)| *t > 0 && e.state.active()).map(|(d, t)| format!(" · {:.1} of {:.1} MB", d as f64 / 1e6, t as f64 / 1e6)).unwrap_or_default(),
        };
        let pct = e.progress.filter(|_| e.state.active()).map(|p| format!(" · {:.0}%", p * 100.0)).unwrap_or_default();
        let note = if e.note.is_empty() { String::new() } else { format!(" · {}", e.note) };
        let mut col = column![
            row![text(e.kind.label()).size(11).width(80), text(e.title.clone()).size(15).width(Length::Fill), buttons].spacing(8).align_y(Alignment::Center),
            text(format!("{for_game}from {}{detail}", e.source)).size(12),
            text(format!("{status}{pct}{speed}{note}")).size(12).style(style),
        ]
        .spacing(3);
        if e.state.active() && !matches!(e.state, State::Waiting(_) | State::Paused) {
            col = col.push(progress_bar(0.0..=1.0, e.progress.unwrap_or(0.0)).girth(6));
        }
        container(col).padding(10).style(container::rounded_box).width(Length::Fill).into()
    };
    let mut list = column![].spacing(8);
    let active: Vec<&Entry> = app.transfers.active().filter(shown).collect();
    list = list.push(text(format!("Now ({})", active.len())).size(16));
    if active.is_empty() {
        list = list.push(text("Nothing is downloading. Game installs and updates, mods from Nexus Mods and tools (me3, script extenders) show up here.").size(13));
    }
    for e in active {
        list = list.push(card(e));
    }
    let history: Vec<&Entry> = app.transfers.history().filter(shown).take(200).collect();
    if !history.is_empty() {
        list = list.push(space::vertical().height(8));
        list = list.push(text(format!("Finished ({})", history.len())).size(16));
        for e in history {
            list = list.push(card(e));
        }
    }
    column![text("Downloads").size(28), settings, rule::horizontal(1), filters, rule::horizontal(1), scrollable(list.padding([0, 12])).height(Length::Fill)]
        .spacing(10)
        .padding(24)
        .into()
}
