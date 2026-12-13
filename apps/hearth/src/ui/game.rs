//! Game page: hero backdrop, logo, facts, Play/Stop, favorite, custom art,
//! and launch settings (runner, arguments, environment) for local entries.

use super::library::{self, playtime};
use super::{App, Message, Page, Pick};
use hearth_core::library::GameRow;
use hearth_core::models::{ArtSlot, ProviderId};
use iced::widget::{button, column, container, image, pick_list, row, scrollable, space, stack, text, text_editor, text_input};
use iced::{Alignment, Background, Color, ContentFit, Element, Length, Task};
use std::path::PathBuf;

/// A runner choice in the picker; `None` = automatic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerChoice {
    id: Option<i64>,
    label: String,
}

impl std::fmt::Display for RunnerChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

/// Launch settings form for a local entry.
pub struct Settings {
    game_id: i64,
    runners: Vec<RunnerChoice>,
    runner: RunnerChoice,
    args: String,
    env: text_editor::Content,
    workdir: String,
    note: Option<Result<String, String>>,
}

impl Settings {
    pub fn load(app: &mut App, game_id: i64) -> Self {
        let cfg = app.ctx.db.launch_config(game_id).unwrap_or_default();
        let rs = crate::launch::runners(&mut app.ctx.db, &app.ctx.config).unwrap_or_default();
        let auto = hearth_runners::launch::pick_runner(&rs, None, app.ctx.config.runners.default.as_deref())
            .map(|(_, r)| format!("Automatic ({})", r.name))
            .unwrap_or_else(|| "Automatic (no Windows runner found)".into());
        let mut runners = vec![RunnerChoice { id: None, label: auto }];
        runners.extend(rs.iter().map(|(id, r)| RunnerChoice {
            id: Some(*id),
            label: format!("{} {}", r.name, r.version.clone().unwrap_or_default()).trim().to_owned(),
        }));
        let runner = runners.iter().find(|c| c.id == cfg.runner_id).cloned().unwrap_or_else(|| runners[0].clone());
        let env: String = cfg.env.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
        let args = cfg.args.iter().map(|a| if a.contains(' ') { format!("\"{a}\"") } else { a.clone() }).collect::<Vec<_>>().join(" ");
        Settings {
            game_id,
            runners,
            runner,
            args,
            env: text_editor::Content::with_text(&env),
            workdir: cfg.working_dir.map(|p| p.display().to_string()).unwrap_or_default(),
            note: None,
        }
    }
}

/// How a Steam game starts (stored in launch_configs.steam_mode).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteamMode {
    Auto,
    Steam,
    Direct,
}

impl SteamMode {
    const ALL: [SteamMode; 3] = [SteamMode::Auto, SteamMode::Steam, SteamMode::Direct];
    fn key(self) -> Option<String> {
        match self {
            SteamMode::Auto => None,
            SteamMode::Steam => Some("steam".into()),
            SteamMode::Direct => Some("direct".into()),
        }
    }
    fn from_key(k: Option<&str>) -> Self {
        match k {
            Some("steam") => SteamMode::Steam,
            Some("direct") => SteamMode::Direct,
            _ => SteamMode::Auto,
        }
    }
}

impl std::fmt::Display for SteamMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            SteamMode::Auto => "Automatic",
            SteamMode::Steam => "Through Steam",
            SteamMode::Direct => "Through Hearth (no Steam client)",
        })
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    SteamMode(i64, SteamMode),
    Runner(RunnerChoice),
    Args(String),
    Env(text_editor::Action),
    WorkDir(String),
    Save,
    ChooseArt(i64, ArtSlot),
    ArtPicked(i64, ArtSlot, PathBuf),
    OpenStore(String),
    OpenFolder(PathBuf),
    Remove(i64),
    /// Hide the entry from the library (nothing is deleted).
    Hide(i64),
    EpicChooseRoot(i64),
    EpicChooseLink(i64),
    /// Ask before deleting an Epic game's files.
    EpicAskUninstall(i64),
    EpicUninstall(i64),
    EpicKeep,
}

pub fn update(app: &mut App, m: Msg) -> Task<Message> {
    match m {
        Msg::SteamMode(id, mode) => {
            let mut cfg = app.ctx.db.launch_config(id).unwrap_or_default();
            cfg.steam_mode = mode.key();
            if let Err(e) = app.ctx.db.save_launch_config(id, &cfg) {
                tracing::warn!("saving launch mode: {e}");
            }
        }
        Msg::Runner(c) => {
            if let Some(s) = &mut app.settings {
                s.runner = c;
            }
        }
        Msg::Args(v) => {
            if let Some(s) = &mut app.settings {
                s.args = v;
            }
        }
        Msg::Env(a) => {
            if let Some(s) = &mut app.settings {
                s.env.perform(a);
            }
        }
        Msg::WorkDir(v) => {
            if let Some(s) = &mut app.settings {
                s.workdir = v;
            }
        }
        Msg::Save => {
            let Some(s) = &mut app.settings else { return Task::none() };
            let parsed = super::add::split_args(&s.args)
                .map_err(|e| format!("Arguments: {e}."))
                .and_then(|args| hearth_runners::launch::parse_env(&s.env.text()).map(|env| (args, env)).map_err(|e| format!("Environment: {e}")));
            s.note = Some(match parsed {
                Ok((args, env)) => {
                    let mut cfg = app.ctx.db.launch_config(s.game_id).unwrap_or_default();
                    cfg.runner_id = s.runner.id;
                    cfg.args = args;
                    cfg.env = env;
                    cfg.working_dir = Some(s.workdir.trim()).filter(|w| !w.is_empty()).map(PathBuf::from);
                    app.ctx.db.save_launch_config(s.game_id, &cfg).map(|_| "Saved.".to_owned()).map_err(|e| e.to_string())
                }
                Err(e) => Err(e),
            });
        }
        Msg::ChooseArt(id, slot) => {
            return Task::perform(
                async {
                    rfd::AsyncFileDialog::new()
                        .set_title("Choose an image")
                        .add_filter("Images", &["png", "jpg", "jpeg"])
                        .pick_file()
                        .await
                        .map(|f| f.path().to_path_buf())
                },
                move |p| Message::Picked(Pick::Art(id, slot), p),
            );
        }
        Msg::ArtPicked(id, slot, path) => {
            if let Err(e) = app.ctx.db.set_user_art(id, slot, &path) {
                tracing::warn!("custom art: {e}");
            }
            app.reload();
        }
        Msg::OpenStore(url) => open(&url),
        Msg::OpenFolder(p) => open(&p.to_string_lossy()),
        Msg::Hide(id) => {
            if let Err(e) = app.ctx.db.set_hidden(id, true) {
                tracing::warn!("hide: {e}");
            }
            app.reload();
            app.page = Page::Library;
        }
        Msg::EpicChooseRoot(id) => {
            let start = crate::epic_install::default_root(&app.ctx.config);
            return Task::perform(
                async move {
                    let _ = std::fs::create_dir_all(&start);
                    rfd::AsyncFileDialog::new().set_title("Install Epic games into…").set_directory(&start).pick_folder().await.map(|f| f.path().to_path_buf())
                },
                move |p| Message::Picked(Pick::EpicRoot(id), p),
            );
        }
        Msg::EpicChooseLink(id) => {
            return Task::perform(
                async { rfd::AsyncFileDialog::new().set_title("The folder that holds the game").pick_folder().await.map(|f| f.path().to_path_buf()) },
                move |p| Message::Picked(Pick::EpicLink(id), p),
            );
        }
        Msg::EpicAskUninstall(id) => app.ask_uninstall = Some(id),
        Msg::EpicKeep => app.ask_uninstall = None,
        Msg::EpicUninstall(id) => {
            app.ask_uninstall = None;
            if let Some(g) = app.game(id).cloned() {
                match crate::epic_install::uninstall(&app.ctx.paths, &mut app.ctx.db, &g.provider_game_id) {
                    Ok(freed) => app.sync_note = Some(format!("{} uninstalled ({:.1} GB freed; its saves are kept).", g.title, freed as f64 / 1e9)),
                    Err(e) => app.launch_error = Some((id, format!("Uninstall: {e}"))),
                }
                app.reload();
            }
        }
        Msg::Remove(id) => {
            if let Err(e) = app.ctx.db.remove_local(id) {
                tracing::warn!("remove: {e}");
            }
            app.reload();
            app.page = Page::Library;
        }
    }
    Task::none()
}

/// Opens a URL or folder in the desktop's default program.
fn open(target: &str) {
    if let Err(e) = std::process::Command::new("xdg-open").arg(target).spawn() {
        tracing::warn!("xdg-open {target}: {e}");
    }
}

fn size_text(bytes: u64) -> String {
    let gb = bytes as f64 / 1e9;
    if gb >= 1.0 { format!("{gb:.1} GB") } else { format!("{:.0} MB", bytes as f64 / 1e6) }
}

/// "today", "3 days ago", ... (also used by console mode).
pub fn ago(t: i64) -> String {
    last_played_text(t)
}

fn last_played_text(t: i64) -> String {
    let days = (hearth_core::db::unix_now() - t) / 86_400;
    match days {
        d if d <= 0 => "today".into(),
        1 => "yesterday".into(),
        d if d < 60 => format!("{d} days ago"),
        d if d < 730 => format!("{} months ago", d / 30),
        d => format!("{} years ago", d / 365),
    }
}

/// Play, Install, Running/Stop, depending on the entry and its state.
fn play_button<'a>(app: &'a App, g: &'a GameRow) -> Element<'a, Message> {
    use super::play::Msg as P;
    if let Some(r) = app.running.get(&g.id) {
        let mut col = row![button(text(&r.status).size(16)).padding([10, 20]).style(button::success)].spacing(8);
        if r.pgid.is_some() {
            col = col.push(button("Stop").padding([10, 16]).style(button::danger).on_press(Message::Play(P::Stop(g.id))));
        }
        return col.align_y(Alignment::Center).into();
    }
    if let Some(d) = app.downloads.get(&g.id) {
        use super::downloads::Msg as D;
        return column![
            row![
                text(&d.status).size(14).width(Length::Fill),
                button("Pause").style(button::secondary).on_press(Message::Downloads(D::Pause(g.id))),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
            iced::widget::progress_bar(0.0..=1.0, d.fraction()).girth(8),
            text(format!("{:.0}% · {}", d.fraction() * 100.0, d.speed_text())).size(12).style(text::secondary),
        ]
        .spacing(6)
        .max_width(520)
        .into();
    }
    if g.provider == ProviderId::Epic && g.install.is_none() {
        let root = crate::epic_install::default_root(&app.ctx.config);
        return column![
            row![
                button(text("Install").size(18))
                    .padding([10, 28])
                    .on_press(Message::Downloads(super::downloads::Msg::EpicStart(g.id, crate::epic_install::Mode::Install { root: root.clone() }))),
                text("to").style(text::secondary),
                text(match root.ancestors().find(|a| a.is_dir()).and_then(crate::steam_install::free_space) {
                    Some(f) => format!("{} ({:.0} GB free)", root.display(), f as f64 / 1e9),
                    None => root.display().to_string(),
                })
                .size(14),
                button("Change…").style(button::text).on_press(Message::Game(Msg::EpicChooseRoot(g.id))),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
            button("I already have it on a drive…").style(button::text).on_press(Message::Game(Msg::EpicChooseLink(g.id))),
        ]
        .spacing(6)
        .into();
    }
    if g.provider == ProviderId::Steam && g.install.is_none() {
        use super::downloads::Msg as D;
        let chosen = app
            .install_library
            .as_ref()
            .and_then(|p| app.libraries.iter().find(|l| &l.path == p))
            .or_else(|| app.libraries.first())
            .cloned();
        let mut r = row![button(text("Install").size(18)).padding([10, 28]).on_press(Message::Downloads(D::Start(g.id)))]
            .spacing(10)
            .align_y(Alignment::Center);
        if !app.libraries.is_empty() {
            r = r.push(text("to").style(text::secondary));
            r = r.push(pick_list(app.libraries.clone(), chosen, |l| Message::Downloads(D::Library(l))));
        }
        return r.into();
    }
    let (label, enabled) = match (&g.provider, &g.install) {
        (ProviderId::Steam, Some(i)) if i.offline => ("Drive offline", false),
        (ProviderId::Steam, Some(_)) => ("Play", true),
        (ProviderId::Epic, Some(i)) if i.offline => ("Drive offline", false),
        (ProviderId::Epic, Some(_)) => ("Play", true),
        (ProviderId::Epic, None) => ("Not installed", false),
        _ => ("Play", g.target.is_some()),
    };
    let b = button(text(label).size(18)).padding([10, 28]);
    if enabled { b.on_press(Message::Play(P::Play(g.id))).into() } else { b.into() }
}

fn settings_view(s: &Settings) -> Element<'_, Message> {
    let m = Message::Game;
    let mut col = column![
        text("Launch settings").size(18),
        row![text("Runner (Windows programs)").width(200).style(text::secondary), pick_list(s.runners.clone(), Some(s.runner.clone()), move |c| m(Msg::Runner(c)))]
            .align_y(Alignment::Center),
        row![text("Arguments").width(200).style(text::secondary), text_input("e.g. -windowed", &s.args).on_input(move |v| m(Msg::Args(v)))]
            .align_y(Alignment::Center),
        row![
            text("Working folder").width(200).style(text::secondary),
            text_input("default: the program's folder", &s.workdir).on_input(move |v| m(Msg::WorkDir(v)))
        ]
        .align_y(Alignment::Center),
        column![
            text("Environment, one KEY=value per line (e.g. DXVK_HUD=fps, PROTON_LOG=1)").style(text::secondary),
            text_editor(&s.env).on_action(move |a| m(Msg::Env(a))).height(90),
        ]
        .spacing(4),
        button("Save settings").on_press(m(Msg::Save)),
    ]
    .spacing(10)
    .max_width(720);
    match &s.note {
        Some(Ok(t)) => col = col.push(text(t).style(text::success)),
        Some(Err(e)) => col = col.push(text(e).style(text::danger)),
        None => {}
    }
    container(col).padding(16).style(container::rounded_box).into()
}

pub fn view<'a>(app: &'a App, g: &'a GameRow) -> Element<'a, Message> {
    let hero: Element<'a, Message> = match g.art.hero.as_ref().or(g.art.header.as_ref()) {
        Some(p) => image(image::Handle::from_path(p)).width(Length::Fill).height(Length::Fill).content_fit(ContentFit::Cover).into(),
        None => container(space::horizontal()).width(Length::Fill).height(Length::Fill).style(container::dark).into(),
    };
    let logo: Element<'a, Message> = match &g.art.logo {
        Some(p) => image(image::Handle::from_path(p)).height(110).content_fit(ContentFit::Contain).into(),
        None => text(&g.title).size(34).color(Color::WHITE).into(),
    };
    let shade = container(space::horizontal()).width(Length::Fill).height(Length::Fill).style(|_| container::Style {
        background: Some(Background::Gradient(
            iced::gradient::Linear::new(iced::Radians(std::f32::consts::PI))
                .add_stop(0.45, Color::TRANSPARENT)
                .add_stop(1.0, Color::from_rgba(0.0, 0.0, 0.0, 0.75))
                .into(),
        )),
        ..container::Style::default()
    });
    let banner = stack![
        hero,
        shade,
        container(logo).align_bottom(Length::Fill).align_left(Length::Fill).padding(24),
    ]
    .width(Length::Fill)
    .height(300);

    let play = play_button(app, g);
    let fav = button(if g.favorite { "★ Favorite" } else { "☆ Add to favorites" })
        .style(button::secondary)
        .on_press(Message::Lib(library::Msg::Favorite(g.id, !g.favorite)));
    let mut actions = row![play, fav].spacing(12).align_y(Alignment::Center);
    if g.provider == ProviderId::Steam {
        actions = actions.push(
            button("Store page")
                .style(button::secondary)
                .on_press(Message::Game(Msg::OpenStore(format!("https://store.steampowered.com/app/{}/", g.provider_game_id)))),
        );
    }
    if g.provider == ProviderId::Steam
        && let Some(i) = &g.install
        && !i.offline
        && !app.downloads.contains_key(&g.id)
        && let Ok(appid) = g.provider_game_id.parse::<u32>()
    {
        use super::downloads::Msg as D;
        if crate::steam_install::update_available(&app.ctx.db, appid, &i.path) {
            actions = actions.push(button("Update").style(button::success).on_press(Message::Downloads(D::Start(g.id))));
        }
        actions = actions.push(button("Verify files").style(button::secondary).on_press(Message::Downloads(D::Start(g.id))));
    }
    if g.provider == ProviderId::Epic
        && let Some(i) = &g.install
        && !i.offline
        && !app.downloads.contains_key(&g.id)
    {
        use super::downloads::Msg as D;
        use crate::epic_install::Mode;
        let row = app.ctx.db.epic_rows().ok().and_then(|v| v.into_iter().find(|r| r.app_name == g.provider_game_id));
        let installed = app.ctx.db.epic_install(&g.provider_game_id).ok().flatten();
        if let (Some(r), Some(inst)) = (&row, &installed)
            && r.windows_build.as_deref().is_some_and(|b| b != inst.build)
        {
            actions = actions.push(button("Update").style(button::success).on_press(Message::Downloads(D::EpicStart(g.id, Mode::Update))));
        }
        actions = actions.push(button("Verify files").style(button::secondary).on_press(Message::Downloads(D::EpicStart(g.id, Mode::Verify))));
        actions = actions.push(button("Uninstall…").style(button::secondary).on_press(Message::Game(Msg::EpicAskUninstall(g.id))));
    }
    // Wine tools: Steam games (Proton prefix) and local Windows programs.
    let windows_local = g.provider == ProviderId::Local
        && g.target.as_deref().is_some_and(|t| hearth_runners::pe::is_windows_program(std::path::Path::new(t)));
    if windows_local || (matches!(g.provider, ProviderId::Steam | ProviderId::Epic) && g.installed_here()) {
        actions = actions.push(button("Wine tools").style(button::secondary).on_press(Message::Nav(Page::Tricks(g.id))));
    }
    if g.provider == ProviderId::Local || (g.provider == ProviderId::Steam && g.installed_here()) {
        actions = actions.push(button("Mods").style(button::secondary).on_press(Message::Nav(Page::Mods(g.id))));
    }
    if let Some(i) = &g.install
        && !i.offline
    {
        actions = actions.push(button("Open folder").style(button::secondary).on_press(Message::Game(Msg::OpenFolder(i.path.clone()))));
    }

    let mut list: Vec<(&'static str, String)> = Vec::new();
    let mut fact = |k: &'static str, v: String| list.push((k, v));
    fact("Store", format!("{} {}", match g.provider { ProviderId::Steam => "Steam app", ProviderId::Epic => "Epic Games", ProviderId::Local => "Local entry", p => p.as_str() }, if g.provider == ProviderId::Local { String::new() } else { g.provider_game_id.clone() }));
    fact("Category", g.category.as_str().to_owned());
    let pt = playtime(g.playtime_minutes);
    fact("Playtime", if pt.is_empty() { "never played".into() } else { pt });
    if let Some(t) = g.last_played {
        fact("Last played", last_played_text(t));
    }
    match &g.install {
        Some(i) => {
            fact("Installed in", i.path.display().to_string());
            if let Some(s) = i.size_bytes {
                fact("Size", size_text(s));
            }
            if i.offline {
                fact("Drive", "not mounted right now".into());
            }
        }
        None if g.provider == ProviderId::Steam => fact("Installed", "no".into()),
        None if g.provider == ProviderId::Epic => fact("Installed", "no".into()),
        None => {}
    }
    if let Some(t) = &g.target {
        fact("Starts", t.clone());
    }
    if !g.owned && g.provider == ProviderId::Steam {
        fact("Owned", "not by this account (found on disk)".into());
    }

    let facts = column(list.into_iter().map(|(k, v)| row![text(k).width(130).style(text::secondary), text(v)].into())).spacing(6);

    let art_buttons = row![
        text("Artwork:").style(text::secondary),
        button("Cover…").style(button::text).on_press(Message::Game(Msg::ChooseArt(g.id, ArtSlot::Capsule))),
        button("Background…").style(button::text).on_press(Message::Game(Msg::ChooseArt(g.id, ArtSlot::Hero))),
        button("Logo…").style(button::text).on_press(Message::Game(Msg::ChooseArt(g.id, ArtSlot::Logo))),
        button("Icon…").style(button::text).on_press(Message::Game(Msg::ChooseArt(g.id, ArtSlot::Icon))),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let mut body = column![
        button("‹ Library").style(button::text).on_press(Message::Nav(Page::Library)),
        text(&g.title).size(28),
        actions,
    ]
    .spacing(16)
    .padding([16, 24]);
    if let Some((id, e)) = &app.launch_error
        && *id == g.id
    {
        body = body.push(text(e).style(text::danger));
    }
    if g.provider == ProviderId::Steam
        && let Some(i) = &g.install
        && !i.offline
        && let Ok(appid) = g.provider_game_id.parse::<u32>()
    {
        let mode = SteamMode::from_key(app.ctx.db.launch_config(g.id).ok().and_then(|c| c.steam_mode).as_deref());
        let direct = crate::launch::no_steam_status(&app.ctx.db, g.id, appid, &i.path);
        let how = match (mode, &direct) {
            (SteamMode::Steam, _) => "Starts through your Steam client (set below).".to_owned(),
            (_, Ok(crate::launch::NoSteam::Plain)) => "Starts directly with proton-cachyos: no Steam client needed. \
                            Steam's own launch options are not used; set options in Hearth."
                .to_owned(),
            (_, Ok(crate::launch::NoSteam::HearthClient)) => "Starts on Hearth's own Steam client: no Steam client needed. \
                            Ownership, stats and achievements come from Valve for your account."
                .to_owned(),
            (SteamMode::Direct, Err(why)) => format!("Cannot start without Steam: {why}."),
            (SteamMode::Auto, Err(why)) => format!("Starts through your Steam client: {why}."),
        };
        let id = g.id;
        body = body.push(
            column![
                text(how).size(13).style(text::secondary),
                row![
                    text("How to start").style(text::secondary),
                    pick_list(SteamMode::ALL, Some(mode), move |m| Message::Game(Msg::SteamMode(id, m))),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            ]
            .spacing(8),
        );
    }
    body = body.push(facts);
    if let Some(s) = app.settings.as_ref().filter(|s| s.game_id == g.id) {
        body = body.push(settings_view(s));
        let prefix = crate::launch::prefix_dir(&app.ctx.paths, g.id);
        let log = crate::launch::log_file(g.id);
        let mut tools = row![].spacing(8);
        if prefix.exists() {
            tools = tools.push(button("Open prefix folder").style(button::secondary).on_press(Message::Game(Msg::OpenFolder(prefix))));
        }
        if log.exists() {
            tools = tools.push(button("Open last log").style(button::secondary).on_press(Message::Game(Msg::OpenFolder(log))));
        }
        body = body.push(tools);
    }
    if app.ask_uninstall == Some(g.id) {
        let size = g.install.as_ref().and_then(|i| i.size_bytes).map(|s| format!("{:.1} GB of ", s as f64 / 1e9)).unwrap_or_default();
        body = body.push(
            container(
                column![
                    text(format!("Delete {size}{} game files from {}?", g.title, g.install.as_ref().map(|i| i.path.display().to_string()).unwrap_or_default())),
                    text("Only the files Epic's build lists are deleted. Your saves (in the Wine prefix) and anything else in that folder stay.").size(13),
                    row![
                        button("Delete game files").style(button::danger).on_press(Message::Game(Msg::EpicUninstall(g.id))),
                        button("Keep").style(button::secondary).on_press(Message::Game(Msg::EpicKeep)),
                    ]
                    .spacing(10),
                ]
                .spacing(8),
            )
            .padding(12)
            .style(container::rounded_box),
        );
    }
    body = body.push(art_buttons);
    if g.provider != ProviderId::Local {
        body = body.push(
            button("Hide from library")
                .style(button::text)
                .on_press(Message::Game(Msg::Hide(g.id))),
        );
    }
    if g.provider == ProviderId::Local {
        body = body.push(button("Hide from library").style(button::text).on_press(Message::Game(Msg::Hide(g.id))));
        body = body.push(button("Remove from library").style(button::danger).on_press(Message::Game(Msg::Remove(g.id))));
    }
    scrollable(column![banner, body]).into()
}
