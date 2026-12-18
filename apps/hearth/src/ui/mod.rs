//! The Desktop and Mini windows. Phase 3: Library (grid/list, search,
//! filters, game page, add entry) and Accounts (Steam sign-in, Phase 2).

mod add;
pub mod audio;
pub mod console;
mod downloads;
mod game;
mod play;
mod library;
pub(crate) mod fomod;
pub(crate) mod mods;
pub(crate) mod nexus;
mod steam;
mod epic;
pub(crate) mod tricks;

use crate::context::Context;
use crate::library_sync::{self, Progress, SyncInput};
use hearth_core::db::unix_now;
use hearth_core::library::GameRow;
use hearth_core::models::{AuthState, ProviderId};
use hearth_steam::SteamAuth;
use iced::futures::SinkExt;
use iced::widget::{button, column, container, progress_bar, row, rule, space, text};
use iced::{Element, Length, Task, Theme};
use std::path::PathBuf;
use tokio::sync::mpsc::unbounded_channel;

/// Re-sync the Steam library when the last sync is older than this.
const RESYNC_SECS: i64 = 6 * 3600;

/// Which window Hearth opens with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Desktop,
    Mini,
    /// Fullscreen console shell (`HEARTH_CONSOLE_WINDOWED=1`: in a window,
    /// for development).
    Console,
}

pub fn run(mode: Mode) -> anyhow::Result<()> {
    let windowed = std::env::var_os("HEARTH_CONSOLE_WINDOWED").is_some();
    let window = match mode {
        Mode::Mini => iced::window::Settings { size: iced::Size::new(360.0, 640.0), ..Default::default() },
        // Closing the window asks first while something downloads.
        Mode::Desktop => iced::window::Settings { size: iced::Size::new(1180.0, 760.0), exit_on_close_request: false, ..Default::default() },
        Mode::Console if windowed => {
            // HEARTH_WINDOW=1920x1080: a test window of exactly that size.
            let (w, h) = std::env::var("HEARTH_WINDOW")
                .ok()
                .and_then(|v| v.split_once('x').and_then(|(w, h)| Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?))))
                .unwrap_or((1600.0, 900.0));
            iced::window::Settings { size: iced::Size::new(w, h), exit_on_close_request: false, ..Default::default() }
        }
        Mode::Console => iced::window::Settings { fullscreen: true, decorations: false, exit_on_close_request: false, ..Default::default() },
    };
    iced::application(move || App::boot(mode), App::update, App::view)
        // Settings screen fonts (SIL OFL, licences next to the files). Static
        // files: cosmic-text picks a family only at an exact weight match.
        .font(include_bytes!("../../assets/fonts/Cinzel-Bold.ttf").as_slice())
        .font(include_bytes!("../../assets/fonts/CormorantGaramond-SemiBold.otf").as_slice())
        .font(include_bytes!("../../assets/fonts/CormorantGaramond-Italic.otf").as_slice())
        .font(include_bytes!("../../assets/fonts/Inter-Regular.ttf").as_slice())
        .font(include_bytes!("../../assets/fonts/Inter-Medium.ttf").as_slice())
        .font(include_bytes!("../../assets/fonts/Inter-SemiBold.ttf").as_slice())
        // Use our bundled Inter as the default UI font. The iced/cosmic-text
        // default SansSerif resolves to "Open Sans", which is not installed on
        // this FreeBSD system, so unspecified text would not render.
        .default_font(iced::Font::with_name("Inter"))
        .subscription(App::subscription)
        .title(|app: &App| if app.mini { "Hearth Mini".into() } else { "Hearth".to_string() })
        .theme(|_: &App| Theme::Dark)
        .scale_factor(App::scale)
        .window(window)
        .run()
        .map_err(|e| anyhow::anyhow!("window: {e}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Library,
    Game(i64),
    /// Wine tools (winetricks, winecfg...) of a game's prefix.
    Tricks(i64),
    /// Mods of a game (list, profiles, Nexus Mods).
    Mods(i64),
    /// Every moddable game: mod counts, profiles, downloads.
    ModsHome,
    /// Everything downloading or downloaded (games, mods, tools).
    Downloads,
    Add,
    Accounts,
}

pub struct SyncStatus {
    step: String,
    art: Option<(usize, usize)>,
}

pub struct App {
    ctx: Context,
    auth: SteamAuth,
    mini: bool,
    page: Page,
    steam: steam::Steam,
    epic: epic::Epic,
    /// A sync was asked for while one ran: run again when it ends.
    sync_again: bool,
    /// Entries the player hid (id, title, store), for the Hidden view.
    hidden: Vec<(i64, String, ProviderId)>,
    /// "Uninstall?" asked on this game's page.
    ask_uninstall: Option<i64>,
    games: Vec<GameRow>,
    lib: library::LibraryView,
    add: add::AddForm,
    sync: Option<SyncStatus>,
    /// Last sync result or error, shown under the sidebar.
    sync_note: Option<String>,
    /// Games started from this window that are still running (or waiting).
    running: std::collections::HashMap<i64, play::Running>,
    /// Last launch problem, shown on the game page and in Mini.
    launch_error: Option<(i64, String)>,
    /// Launch settings form of the open game page (local entries).
    settings: Option<game::Settings>,
    /// Steam installs/updates running in Hearth.
    downloads: std::collections::HashMap<i64, downloads::Download>,
    /// Everything downloading or downloaded (games, mods, tools), with
    /// where it came from; the Downloads page shows it.
    pub(crate) transfers: hearth_core::downloads::Downloads,
    /// Downloads page filter (None: everything).
    dl_filter: Option<hearth_core::downloads::Kind>,
    /// The one speed limit every Steam and Epic download shares; its rate
    /// follows `[downloads] limit_mb` (changes apply to running downloads).
    pub(crate) dl_limit: std::sync::Arc<hearth_core::pace::RateLimit>,
    /// Quitting was asked for while downloads run: confirm first.
    pub(crate) quit_ask: bool,
    /// Login session: a power action or the desktop choice waiting for a
    /// confirm in the console menu.
    pub(crate) session_ask: Option<super::ui::console::SessionAsk>,
    /// What the last login-session choice did ("Powering off…", or why
    /// the system said no), shown at the top of the session menu.
    pub(crate) session_note: Option<String>,
    /// Login session: the screens connected (for the main screen choice).
    pub(crate) session_screens: Vec<String>,
    /// Login session: a screens choice on trial (not saved yet; goes back
    /// by itself unless kept).
    pub(crate) screens_trial: Option<super::ui::console::ScreensTrial>,
    /// Library chosen for new installs (None: most free space).
    install_library: Option<PathBuf>,
    /// Steam libraries for the install picker (refreshed on page open).
    libraries: Vec<crate::steam_install::Library>,
    /// Console mode state; `None` in the Desktop/Mini windows.
    console: Option<console::Console>,
    /// Art path -> its greyscale copy, for entries that are not installed
    /// (made in the background by `grey_task`).
    grey: std::collections::HashMap<PathBuf, PathBuf>,
    /// Keeps newly made grey copies loaded until they have been drawn.
    grey_loading: Vec<iced_runtime::image::Allocation>,
    /// Steam library folders and whether each is mounted (last check).
    mounts: Vec<(PathBuf, bool)>,
    /// Console theme (last good one) and why the newest edit was refused.
    theme: hearth_theme::Loaded,
    theme_error: Option<String>,
    /// Hearth's sound: the engine (console mode) and the sound server's state.
    pub(crate) audio: audio::Audio,
    /// Wine tools page state while it is open.
    tricks: Option<tricks::Tricks>,
    /// Nexus Mods account and mod downloads.
    nexus: nexus::Nexus,
    /// FOMOD installers waiting for the player's choices (first is shown).
    fomod: Vec<fomod::Chooser>,
    /// Desktop Mods page state while it is open.
    mods: Option<mods::ModsPage>,
    /// The Desktop window is full screen.
    fullscreen: bool,
}

#[derive(Debug, Clone)]
pub enum Message {
    Nav(Page),
    Steam(steam::Msg),
    Epic(epic::Msg),
    Lib(library::Msg),
    Add(add::Msg),
    Game(game::Msg),
    Sync,
    SyncProgress(Progress),
    SyncDone(Result<(String, Vec<String>), String>),
    /// Hero/logo for a game page arrived (true = something new).
    PageArt(Result<bool, String>),
    /// A file chosen in a picker, for whoever asked.
    Picked(Pick, Option<PathBuf>),
    Play(play::Msg),
    Downloads(downloads::Msg),
    Console(console::Msg),
    Tricks(tricks::Msg),
    Nexus(nexus::Msg),
    Fomod(fomod::Msg),
    Mods(mods::Msg),
    /// Text and icon size: +1 bigger, -1 smaller, 0 back to 100 %.
    Zoom(i8),
    /// Full screen on/off (sidebar button, F11).
    ToggleFullscreen,
    /// Switch this window to console mode (full screen, controller).
    ToConsole,
    /// Ctrl + / Ctrl - / Ctrl 0 in any window.
    ZoomKey(iced::keyboard::Event),
    /// Greyscale copies made: (art, grey copy).
    Grey(Vec<(PathBuf, PathBuf)>),
    /// A new grey copy is loaded by the renderer and can be shown.
    GreyLoaded(PathBuf, PathBuf, Result<iced_runtime::image::Allocation, iced_runtime::image::Error>),
    /// Release the temporary allocations of new grey copies.
    GreyRelease,
    /// Quit Hearth (console quick menu).
    /// Quit (asks first while downloads run).
    Exit,
    /// Screenshot aid: set up the Settings screen (`console-settings…`).
    DebugSettings(String),
    /// Quit even though downloads run.
    ExitAnyway,
    /// Keep Hearth open after all.
    ExitCancel,
    /// Nothing to do (a background task finished).
    Noop,
    /// Every 20 s: which Steam library drives are mounted.
    MountCheck,
    MountState(Vec<(PathBuf, bool)>),
    /// Installs re-read from disk (true = something changed).
    InstallsRefreshed(Result<bool, String>),
    /// A file in the theme folder changed (hot reload).
    ThemeChanged,
    /// Hearth's sound (`audio.rs`).
    Audio(audio::Msg),
    ThemeLoaded(Result<Box<hearth_theme::Loaded>, String>),
    /// Every 30 s: restart the hidden Steam client if it is gone.
    SteamKeepAlive,
    /// Debug: `HEARTH_SCREENSHOT=<file.png>` saves the window and exits.
    Shot,
    ShotTaken(iced::window::Screenshot),
}

/// Who asked for a file picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    AddTarget,
    AddWorkDir,
    Art(i64, hearth_core::models::ArtSlot),
    /// "Run a program" in a game's prefix.
    TricksRun(i64),
    /// A mod archive to install (Desktop Mods page).
    ModArchive(i64),
    /// The folder new Epic installs go into.
    EpicRoot(i64),
    /// A folder that already holds this Epic game.
    EpicLink(i64),
}

impl App {
    fn boot(mode: Mode) -> (Self, Task<Message>) {
        let mini = mode == Mode::Mini;
        let ctx = Context::open().expect("opening Hearth's config, database and secrets");
        let auth = SteamAuth::new(ctx.secrets.clone());
        let games = ctx.db.games().unwrap_or_default();
        // (grey copies already on disk are picked up below, before the first frame)
        let saved = ctx
            .db
            .accounts(ProviderId::Steam)
            .ok()
            .and_then(|v| v.into_iter().find(|a| a.state == AuthState::SignedIn))
            .and_then(|a| a.display_name);
        let mut app = App {
            ctx,
            auth,
            mini,
            page: Page::Library,
            steam: steam::Steam::signed_out(None),
            epic: epic::Epic::SignedOut { error: None },
            sync_again: false,
            hidden: Vec::new(),
            ask_uninstall: None,
            games,
            lib: library::LibraryView::default(),
            add: add::AddForm::default(),
            sync: None,
            sync_note: None,
            running: Default::default(),
            launch_error: None,
            settings: None,
            downloads: Default::default(),
            transfers: hearth_core::downloads::Downloads::in_memory(),
            dl_filter: None,
            dl_limit: Default::default(),
            quit_ask: false,
            session_ask: None,
            session_note: None,
            session_screens: Vec::new(),
            screens_trial: None,
            install_library: None,
            libraries: Vec::new(),
            console: None,
            grey: Default::default(),
            grey_loading: Vec::new(),
            mounts: Vec::new(),
            theme: hearth_theme::Loaded::builtin(),
            theme_error: None,
            audio: Default::default(),
            tricks: None,
            fomod: Vec::new(),
            mods: None,
            fullscreen: false,
            nexus: nexus::Nexus::default(),
        };
        app.nexus = nexus::Nexus::load(&app.ctx.secrets);
        app.epic = epic::Epic::from_db(&app.ctx.db);
        app.transfers = hearth_core::downloads::Downloads::load(&app.ctx.paths.data_dir.join("downloads.json"));
        app.dl_limit.set_mb(app.ctx.config.downloads.limit_mb);
        app.load_theme();
        app.known_grey();
        if mode == Mode::Console {
            app.libraries = crate::steam_install::libraries(&app.ctx.config);
            app.console = Some(console::Console::new(&app));
        }
        let task = match saved {
            // The sync check runs once the saved sign-in finishes.
            Some(account) => app.steam_task(steam::Msg::Resume(account)),
            None => app.maybe_sync(),
        };
        if steam_autostart(&app.ctx.config, crate::session::in_session()) && std::env::var_os("HEARTH_SCREENSHOT").is_none() {
            match crate::launch::start_steam_silently() {
                Ok(true) => tracing::info!("started Steam in the tray"),
                Ok(false) => {}
                Err(e) => tracing::warn!("starting Steam: {e}"),
            }
        }
        let shot = app.debug_screenshot_setup();
        let shot = Task::batch([shot, debug_session_action()]);
        let grey = app.grey_task();
        // The library on disk may have changed since the last sync (games
        // moved, drives mounted): re-read it now, it only takes a moment.
        let mounts = Task::done(Message::MountCheck);
        let nexus_check = Task::done(Message::Nexus(nexus::Msg::Check));
        (app, Task::batch([task, shot, grey, mounts, nexus_check]))
    }

    /// Debug aid for checking the UI without a screenshot tool:
    /// `HEARTH_SCREENSHOT=/tmp/x.png [HEARTH_SCREENSHOT_PAGE=list|game:<appid>|tricks:<appid>|console:<appid>|accounts|accounts-epic|add]`.
    fn debug_screenshot_setup(&mut self) -> Task<Message> {
        if std::env::var_os("HEARTH_SCREENSHOT").is_none() {
            return Task::none();
        }
        // HEARTH_DEBUG_PLAY=<appid or local id>: press Play at start (UI test).
        let play = std::env::var("HEARTH_DEBUG_PLAY")
            .ok()
            .and_then(|q| self.games.iter().find(|g| g.provider_game_id == q).map(|g| g.id))
            .map(|id| Task::done(Message::Play(play::Msg::Play(id))))
            .unwrap_or_else(Task::none);
        let shot = self.debug_screenshot_page();
        Task::batch([play, shot])
    }

    fn debug_screenshot_page(&mut self) -> Task<Message> {
        match std::env::var("HEARTH_SCREENSHOT_PAGE").as_deref() {
            Ok("list") => self.lib = library::LibraryView::list_mode(),
            Ok("list-epic") => self.lib = library::LibraryView::for_store(library::Store::Epic),
            Ok("list-tools") => self.lib = library::LibraryView::showing(library::Show::AppsAndTools),
            Ok("list-hidden") => self.lib = library::LibraryView::showing(library::Show::Hidden),
            Ok("accounts") => self.page = Page::Accounts,
            Ok("accounts-epic") => {
                // Starts a real Epic device sign-in (the browser is not
                // opened in screenshot mode) and shoots the waiting card.
                self.page = Page::Accounts;
                let shot = Task::perform(tokio::time::sleep(std::time::Duration::from_secs(5)), |_| Message::Shot);
                return Task::batch([self.update(Message::Epic(epic::Msg::SignIn)), shot]);
            }
            Ok("modshome") => self.page = Page::ModsHome,
            Ok("toconsole") => {
                let shot = Task::perform(tokio::time::sleep(std::time::Duration::from_secs(8)), |_| Message::Shot);
                return Task::batch([self.update(Message::ToConsole), shot]);
            }
            Ok("fullscreen") => {
                let shot = Task::perform(tokio::time::sleep(std::time::Duration::from_secs(6)), |_| Message::Shot);
                return Task::batch([self.update(Message::ToggleFullscreen), shot]);
            }
            Ok(p) if p.starts_with("fomod:") || p.starts_with("mods:") => {
                // fomod:<appid>:<archive> opens a FOMOD chooser (works in
                // console mode too); mods:<appid> the Desktop Mods page.
                let mut parts = p.splitn(3, ':');
                let kind = parts.next().unwrap_or("");
                let q = parts.next().unwrap_or("");
                if let Some(g) = self.games.iter().find(|g| g.provider_game_id == q).cloned() {
                    let shot = Task::perform(tokio::time::sleep(std::time::Duration::from_secs(8)), |_| Message::Shot);
                    if kind == "mods" {
                        // mods:<appid>[:sort] (sorts: only on a scratch copy!)
                        let open = self.open(Page::Mods(g.id));
                        if parts.next().is_some_and(|x| x == "sort" || x.starts_with("sort:")) {
                            // mods:<appid>:sort[:<plugin>] also opens that plugin's rules.
                            let sort = mods::update(self, mods::Msg::SortPlugins);
                            let rules = match p.splitn(4, ':').nth(3) {
                                // mods:<appid>:sort:@filters opens the Filters panel.
                                Some("@filters") => mods::update(self, mods::Msg::ToggleFilters),
                                Some("@groups") => mods::update(self, mods::Msg::ToggleGroups),
                                Some(pl) => Task::batch([mods::update(self, mods::Msg::EditRules(Some(pl.to_owned()))), mods::update(self, mods::Msg::Filter(pl.to_owned()))]),
                                None => Task::none(),
                            };
                            let shot = Task::perform(tokio::time::sleep(std::time::Duration::from_secs(25)), |_| Message::Shot);
                            return Task::batch([open, sort, rules, shot]);
                        }
                        return Task::batch([open, shot]);
                    }
                    if let Ok((store, layout)) = crate::mods::for_game(&mut self.ctx.db, &self.ctx.paths, &self.ctx.config, &g) {
                        let archive = PathBuf::from(parts.next().unwrap_or(""));
                        let t = fomod::unpack_task(g.id, store.dir, layout, archive, None, None, fomod::Origin::Desktop, false, false);
                        return Task::batch([t, shot]);
                    }
                }
            }
            Ok("add") => self.page = Page::Add,
            Ok(p) if p.starts_with("downloads") => {
                // downloads[:me3] (starts a real me3 download: scratch data only)
                // console-downloads is under console-manage's neighbour below.
                self.page = Page::Downloads;
                // downloads:me3:quit also presses the window's close button.
                let start = if p.starts_with("downloads:me3") { downloads::me3_install(self) } else { Task::none() };
                let quit = if p.ends_with(":quit") { Task::perform(tokio::time::sleep(std::time::Duration::from_secs(2)), |_| Message::Exit) } else { Task::none() };
                let wait = std::env::var("HEARTH_SCREENSHOT_WAIT").ok().and_then(|w| w.parse().ok()).unwrap_or(if p.starts_with("downloads:me3") { 4 } else { 6 });
                return Task::batch([start, quit, Task::perform(tokio::time::sleep(std::time::Duration::from_secs(wait)), |_| Message::Shot)]);
            }
            Ok(p) if p.starts_with("console-settings") => {
                // console-settings[:<page 1-10>][:glowoff][:row<N>][:pick]: the
                // Settings screen, circle or a page (set up once console mode is
                // up). glowoff changes the glow in memory only (nothing saved).
                let to = self.update(Message::ToConsole);
                let spec = p.to_owned();
                let setup = Task::perform(tokio::time::sleep(std::time::Duration::from_secs(2)), move |_| Message::DebugSettings(spec.clone()));
                return Task::batch([to, setup, Task::perform(tokio::time::sleep(std::time::Duration::from_secs(7)), |_| Message::Shot)]);
            }
            Ok("console-downloads") => {
                let to = self.update(Message::ToConsole);
                let open = Task::done(Message::Console(console::Msg::OpenDownloads));
                return Task::batch([to, open, Task::perform(tokio::time::sleep(std::time::Duration::from_secs(8)), |_| Message::Shot)]);
            }
            Ok(p) if p.starts_with("console-manage:") => {
                // console-manage:<id>[:mods|wine|runner]
                let mut parts = p["console-manage:".len()..].split(':');
                let q = parts.next().unwrap_or("");
                let section = parts.next().unwrap_or("mods");
                if let Some(id) = self.games.iter().find(|g| g.provider_game_id == q).map(|g| g.id) {
                    let t = console::hub::open(self, id);
                    let steps = match section {
                        "wine" => 1,
                        "runner" => 2,
                        _ => 0,
                    };
                    for _ in 0..steps {
                        let _ = console::update(self, console::Msg::Action(console::Action::Right));
                    }
                    let page = match parts.next() {
                        Some("browse") => Some(console::hub::Page::Browse { query: String::new(), offset: 0, total: 0, mods: Vec::new(), loading: true }),
                        Some("signin") => Some(console::hub::Page::SignIn),
                        Some("collections") => Some(console::hub::Page::Collections(None)),
                        Some("profiles") => Some(console::hub::Page::Profiles),
                        Some("loadorder") => Some(console::hub::Page::LoadOrder),
                        _ => None,
                    };
                    if parts.next() == Some("osk") {
                        let o = console::update(self, console::Msg::OpenOsk(console::osk::For::NexusSearch, "SkyU".into()));
                        let p = console::update(self, console::Msg::Hub(console::hub::HubMsg::Push(page.unwrap_or(console::hub::Page::Profiles))));
                        return Task::batch([t, p, o, Task::perform(tokio::time::sleep(std::time::Duration::from_secs(8)), |_| Message::Shot)]);
                    }
                    if let Some(plugin) = p.strip_prefix(&format!("console-manage:{q}:mods:plugin:")) {
                        let a = console::update(self, console::Msg::Hub(console::hub::HubMsg::Push(console::hub::Page::LoadOrder)));
                        let b = console::update(self, console::Msg::Hub(console::hub::HubMsg::SortPlugins));
                        let c = console::update(self, console::Msg::Hub(console::hub::HubMsg::Push(console::hub::Page::Plugin(plugin.to_owned()))));
                        return Task::batch([t, a, b, c, Task::perform(tokio::time::sleep(std::time::Duration::from_secs(10)), |_| Message::Shot)]);
                    }
                    if let Some(page) = page {
                        let sort = matches!(page, console::hub::Page::LoadOrder);
                        let mut p = console::update(self, console::Msg::Hub(console::hub::HubMsg::Push(page)));
                        if sort {
                            p = Task::batch([p, console::update(self, console::Msg::Hub(console::hub::HubMsg::SortPlugins))]);
                        }
                        return Task::batch([t, p, Task::perform(tokio::time::sleep(std::time::Duration::from_secs(12)), |_| Message::Shot)]);
                    }
                    return Task::batch([t, Task::perform(tokio::time::sleep(std::time::Duration::from_secs(12)), |_| Message::Shot)]);
                }
            }
            Ok(p) if p.starts_with("console:") || p.starts_with("console-library:") => {
                // Focus one game in console mode (by appid/local id), on the
                // home row or in the library grid.
                let (library, q) = match p.strip_prefix("console-library:") {
                    Some(q) => (true, q),
                    None => (false, &p[8..]),
                };
                if let Some(id) = self.games.iter().find(|g| g.provider_game_id == q).map(|g| g.id) {
                    let mut t = console::update(self, console::Msg::Select(id));
                    if library {
                        t = Task::batch([t, console::update(self, console::Msg::Action(console::Action::Library))]);
                    }
                    return Task::batch([t, Task::perform(tokio::time::sleep(std::time::Duration::from_secs(20)), |_| Message::Shot)]);
                }
            }
            Ok(p) if p.starts_with("tricks:") => {
                if let Some(id) = self.games.iter().find(|g| g.provider_game_id == p[7..]).map(|g| g.id) {
                    let t = self.open(Page::Tricks(id));
                    return Task::batch([t, Task::perform(tokio::time::sleep(std::time::Duration::from_secs(10)), |_| Message::Shot)]);
                }
            }
            Ok(p) if p.starts_with("game:") => {
                if let Some(g) = self.games.iter().find(|g| g.provider_game_id == p[5..]) {
                    let id = g.id;
                    let t = self.open(Page::Game(id));
                    return Task::batch([t, Task::perform(tokio::time::sleep(std::time::Duration::from_secs(12)), |_| Message::Shot)]);
                }
            }
            _ => {}
        }
        Task::perform(tokio::time::sleep(std::time::Duration::from_secs(12)), |_| Message::Shot)
    }

    fn steam_task(&mut self, m: steam::Msg) -> Task<Message> {
        steam::update(self, m)
    }

    /// Reads the configured theme; a broken one leaves the built-in theme
    /// in place and the reason on screen.
    fn load_theme(&mut self) {
        let console = &self.ctx.config.console;
        match hearth_theme::load(&self.ctx.paths.data_dir, &console.theme) {
            Ok(t) => self.theme = t,
            Err(e) => {
                tracing::warn!("theme: {e}");
                self.theme_error = Some(e.to_string());
            }
        }
    }

    fn reload(&mut self) {
        match self.ctx.db.games() {
            Ok(g) => self.games = g,
            Err(e) => tracing::warn!("reading library: {e}"),
        }
        self.hidden = self.ctx.db.hidden_games().unwrap_or_default();
        self.known_grey();
        console::refresh(self);
    }

    /// Uses grey copies already on disk from the first frame. iced loads
    /// images on a worker thread and does not redraw by itself when one
    /// finishes, so swapping a picture later can leave an empty tile until
    /// the next event; this avoids the swap for everything made earlier.
    fn known_grey(&mut self) {
        let fresh = |art: &std::path::Path, grey: &std::path::Path| {
            let m = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
            matches!((m(art), m(grey)), (Some(a), Some(g)) if g >= a)
        };
        let found: Vec<(PathBuf, PathBuf)> = self
            .games
            .iter()
            .filter(|g| !g.installed_here())
            .flat_map(|g| [&g.art.capsule, &g.art.hero, &g.art.logo, &g.art.icon])
            .flatten()
            .filter(|p| !self.grey.contains_key(*p))
            .map(|p| (p.clone(), hearth_art::greyscale_path(p)))
            .filter(|(a, g)| fresh(a, g))
            .collect();
        self.grey.extend(found);
    }

    /// Makes greyscale copies of the art of entries that are not installed
    /// (capsule, hero, logo, icon) that are not known yet, in the background.
    fn grey_task(&self) -> Task<Message> {
        let todo: Vec<PathBuf> = self
            .games
            .iter()
            .filter(|g| !g.installed_here())
            .flat_map(|g| [&g.art.capsule, &g.art.hero, &g.art.logo, &g.art.icon])
            .flatten()
            .filter(|p| !self.grey.contains_key(*p))
            .cloned()
            .collect();
        if todo.is_empty() {
            return Task::none();
        }
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    todo.into_iter()
                        .filter_map(|p| match hearth_art::greyscale(&p) {
                            Ok(g) => Some((p, g)),
                            Err(e) => {
                                tracing::debug!("greyscale: {e}");
                                None
                            }
                        })
                        .collect::<Vec<_>>()
                })
                .await
                .unwrap_or_default()
            },
            Message::Grey,
        )
    }

    /// Art for an entry: colour when installed, else the grey copy (or the
    /// colour art faded until the copy exists). Returns (path, opacity).
    pub fn art_for(&self, g: &GameRow, path: &std::path::Path) -> (PathBuf, f32) {
        console::art(self, g, &path.to_path_buf())
    }

    fn game(&self, id: i64) -> Option<&GameRow> {
        self.games.iter().find(|g| g.id == id)
    }

    /// Starts a sync if none ran recently.
    fn maybe_sync(&mut self) -> Task<Message> {
        let last = self.ctx.db.last_sync(ProviderId::Steam).ok().flatten();
        if self.games.is_empty() || last.is_none_or(|t| unix_now() - t > RESYNC_SECS) {
            self.start_sync()
        } else {
            Task::none()
        }
    }

    fn start_sync(&mut self) -> Task<Message> {
        if self.sync.is_some() {
            self.sync_again = true;
            return Task::none();
        }
        self.sync = Some(SyncStatus { step: "Starting…".into(), art: None });
        let input = SyncInput { paths: self.ctx.paths.clone(), config: self.ctx.config.clone(), secrets: self.ctx.secrets.clone() };
        let stream = iced::stream::channel(32, async move |mut out: iced::futures::channel::mpsc::Sender<Message>| {
            let (tx, mut rx) = unbounded_channel();
            let work = library_sync::run(input, tx);
            tokio::pin!(work);
            loop {
                tokio::select! {
                    Some(p) = rx.recv() => { let _ = out.send(Message::SyncProgress(p)).await; }
                    r = &mut work => {
                        while let Ok(p) = rx.try_recv() {
                            let _ = out.send(Message::SyncProgress(p)).await;
                        }
                        let r = r.map(|r| (r.to_string(), r.warnings.clone())).map_err(|e| format!("{e:#}"));
                        let _ = out.send(Message::SyncDone(r)).await;
                        break;
                    }
                }
            }
        });
        Task::run(stream, |m| m)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Nav(page) => return self.open(page),
            Message::Steam(m) => return steam::update(self, m),
            Message::Epic(m) => return epic::update(self, m),
            Message::Lib(m) => return library::update(self, m),
            Message::Add(m) => return add::update(self, m),
            Message::Game(m) => return game::update(self, m),
            Message::Play(m) => return play::update(self, m),
            Message::Downloads(m) => return downloads::update(self, m),
            Message::Console(m) => return console::update(self, m),
            Message::Tricks(m) => return tricks::update(self, m),
            Message::Nexus(m) => return nexus::update(self, m),
            Message::Fomod(m) => return fomod::update(self, m),
            Message::Mods(m) => return mods::update(self, m),
            Message::ToConsole => {
                self.libraries = crate::steam_install::libraries(&self.ctx.config);
                self.load_theme();
                self.console = Some(console::Console::new(self));
                self.fullscreen = false;
                // Same as `hearth --console`, unless testing in a window.
                if std::env::var_os("HEARTH_CONSOLE_WINDOWED").is_some() {
                    return Task::none();
                }
                return iced::window::latest().and_then(|id| iced::window::set_mode(id, iced::window::Mode::Fullscreen));
            }
            Message::ToggleFullscreen => {
                self.fullscreen = !self.fullscreen;
                let mode = if self.fullscreen { iced::window::Mode::Fullscreen } else { iced::window::Mode::Windowed };
                return iced::window::latest().and_then(move |id| iced::window::set_mode(id, mode));
            }
            Message::ZoomKey(e) => {
                use iced::keyboard::{Event, Key, key::Named};
                if let Event::KeyPressed { key: Key::Named(Named::F11), .. } = &e
                    && self.console.is_none()
                {
                    return self.update(Message::ToggleFullscreen);
                }
                if let Event::KeyPressed { key: Key::Character(c), modifiers, .. } = e
                    && modifiers.command()
                {
                    let step = match c.as_str() {
                        "+" | "=" => 1,
                        "-" => -1,
                        "0" => 0,
                        _ => return Task::none(),
                    };
                    return self.update(Message::Zoom(step));
                }
            }
            Message::Zoom(step) => {
                let s = self.ctx.config.ui.scale;
                // 10 % steps between 50 % and 300 %.
                let new = if step == 0 { 1.0 } else { ((s * 10.0).round() + step as f32).clamp(5.0, 30.0) / 10.0 };
                if (new - s).abs() > f32::EPSILON {
                    self.ctx.config.ui.scale = new;
                    if let Err(e) = self.ctx.save_config() {
                        tracing::warn!("saving the text size: {e}");
                    }
                }
            }
            Message::Grey(pairs) => {
                // iced loads pictures on a worker thread and, rendering
                // reactively, does not redraw when one finishes: a swapped
                // tile would stay empty until the next input. Small pictures
                // (capsules, icons) are loaded first with `image::allocate`,
                // which guarantees they draw on the next frame, and only then
                // swapped in. Heroes/logos are swapped at once (console mode
                // redraws them with its clock and crossfade anyway).
                let (small, big): (Vec<_>, Vec<_>) = pairs.into_iter().partition(|(a, _)| {
                    a.file_stem().is_some_and(|s| s == "capsule" || s == "icon")
                });
                tracing::debug!(small = small.len(), big = big.len(), "grey copies made");
                self.grey.extend(big);
                console::refresh(self);
                let loads = small.into_iter().map(|(art, grey)| {
                    iced_runtime::image::allocate(iced::widget::image::Handle::from_path(&grey))
                        .map(move |r| Message::GreyLoaded(art.clone(), grey.clone(), r))
                });
                return Task::batch(loads);
            }
            Message::GreyLoaded(art, grey, r) => {
                match r {
                    Ok(a) => {
                        tracing::debug!("grey copy loaded: {}", grey.display());
                        self.grey_loading.push(a);
                        self.grey.insert(art, grey);
                    }
                    Err(e) => tracing::debug!("grey copy {}: {e}", grey.display()),
                }
                if self.grey_loading.len() == 1 {
                    // Drop the allocations once these have been drawn.
                    return Task::perform(tokio::time::sleep(std::time::Duration::from_secs(5)), |_| Message::GreyRelease);
                }
            }
            Message::GreyRelease => self.grey_loading.clear(),
            Message::Exit => {
                // Work that would be lost: downloading, queued or installing.
                use hearth_core::downloads::State;
                let running = self.transfers.active().filter(|e| matches!(e.state, State::Downloading | State::Queued | State::Installing)).count();
                if running == 0 || self.quit_ask {
                    return quit();
                }
                self.quit_ask = true;
                if let Some(c) = self.console.as_mut() {
                    c.focus = console::Focus::Menu(0);
                }
            }
            Message::ExitAnyway => return quit(),
            Message::ExitCancel => self.quit_ask = false,
            Message::Noop => {}
            Message::MountCheck => {
                let config = self.ctx.config.clone();
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || library_sync::library_mount_state(&config))
                            .await
                            .unwrap_or_default()
                    },
                    Message::MountState,
                );
            }
            Message::MountState(m) => {
                if m == self.mounts {
                    return Task::none();
                }
                self.mounts = m;
                let (paths, config) = (self.ctx.paths.clone(), self.ctx.config.clone());
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || library_sync::refresh_installs(&paths, &config))
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|r| r.map_err(|e| e.to_string()))
                    },
                    Message::InstallsRefreshed,
                );
            }
            Message::Audio(m) => return audio::update(self, m),
            Message::ThemeChanged => {
                // Editors save in several steps; read once things settle.
                let (data, name) = (self.ctx.paths.data_dir.clone(), self.ctx.config.console.theme.clone());
                return Task::perform(
                    async move {
                        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                        hearth_theme::load(&data, &name).map(Box::new).map_err(|e| e.to_string())
                    },
                    Message::ThemeLoaded,
                );
            }
            Message::ThemeLoaded(r) => {
                match r {
                    Ok(t) => {
                        if *t != self.theme {
                            tracing::info!("theme reloaded");
                        }
                        self.theme = *t;
                        self.theme_error = None;
                    }
                    Err(e) => {
                        tracing::warn!("theme: {e}");
                        self.theme_error = Some(e);
                    }
                }
                console::refresh(self);
                return audio::theme_changed(self);
            }
            Message::InstallsRefreshed(r) => match r {
                Ok(true) => {
                    tracing::info!("installed games changed on disk; library updated");
                    self.reload();
                    return self.grey_task();
                }
                Ok(false) => {}
                Err(e) => tracing::warn!("re-reading installed games: {e}"),
            },
            Message::SteamKeepAlive => {
                return Task::perform(
                    async { tokio::task::spawn_blocking(crate::launch::start_steam_silently).await.ok().and_then(Result::ok) },
                    |started| {
                        if started == Some(true) {
                            tracing::info!("Steam was not running; started it in the tray");
                        }
                        Message::Noop
                    },
                );
            }
            Message::Sync => return self.start_sync(),
            Message::SyncProgress(p) => {
                let reload = matches!(p, Progress::Art { done, total } if done % 24 == 0 || done == total);
                if let Some(s) = &mut self.sync {
                    match p {
                        Progress::Step(t) => {
                            s.step = t;
                            // New owned list/installs are in the database now.
                            self.reload();
                        }
                        Progress::Art { done, total } => s.art = Some((done, total)),
                    }
                }
                if reload {
                    self.reload();
                }
            }
            Message::SyncDone(r) => {
                self.sync = None;
                self.reload();
                epic::after_sync(self);
                let grey = self.grey_task();
                self.sync_note = Some(match r {
                    Ok((summary, warnings)) => {
                        for w in &warnings {
                            tracing::warn!("sync: {w}");
                        }
                        summary
                    }
                    Err(e) => format!("Sync failed: {e}"),
                });
                if std::mem::take(&mut self.sync_again) {
                    return Task::batch([grey, self.start_sync()]);
                }
                return grey;
            }
            Message::PageArt(r) => match r {
                Ok(true) => {
                    self.reload();
                    return self.grey_task();
                }
                Ok(false) => {}
                Err(e) => tracing::warn!("page art: {e}"),
            },
            Message::DebugSettings(p) => {
                let mut parts = p.split(':').skip(1);
                let page = parts.clone().find_map(|x| x.parse::<usize>().ok()).filter(|n| (1..=10).contains(n));
                if parts.any(|x| x == "glowoff") {
                    self.ctx.config.runes.glow = Some(false);
                }
                let row = p.split(':').find_map(|x| x.strip_prefix("row").and_then(|n| n.parse::<usize>().ok()));
                let pick = p.split(':').any(|x| x == "pick");
                let test = p.split(':').any(|x| x == "test");
                let fake = p.split(':').any(|x| x == "fakeaxes");
                let open = console::runes::open(self);
                if let Some(c) = self.console.as_mut()
                    && fake
                {
                    {
                        c.pads = vec![(1, "Xbox One S Controller (sample)".into(), hearth_input::PadKind::Xbox)];
                        c.axes = vec![(1, (9_000, -2_500), (-14_000, 21_000), (6_000, 27_000))];
                        c.last_button = Some("South".into());
                        c.last_input = Some(hearth_input::PadKind::Xbox);
                    }
                }
                if let Some(r) = self.console.as_mut().and_then(|c| c.runes.as_mut()) {
                    r.trans = None;
                    if let Some(n) = page {
                        r.focus = n - 1;
                        r.view = console::runes::View::Book;
                        r.row = row.unwrap_or(0);
                        if pick {
                            r.picker = Some((r.row, 0));
                        }
                        r.test = test;
                        hearth_input::report_axes(test);
                        // :eq / :mic: the Audio page's sub-pages.
                        if p.split(':').any(|x| x == "eq") {
                            r.sub = Some(console::runes::Sub::Eq);
                        } else if p.split(':').any(|x| x == "mic") {
                            r.sub = Some(console::runes::Sub::Mic);
                        }
                        if p.split(':').any(|x| x == "saved") {
                            r.note = Some("Saved".into());
                            r.note_at = Some(std::time::Instant::now() + std::time::Duration::from_secs(10));
                            r.changed = Some((r.focus, r.row, std::time::Instant::now() - std::time::Duration::from_secs(1)));
                        }
                    } else if let Some(n) = row {
                        r.focus = n;
                    }
                }
                return open;
            }
            Message::Shot => {
                return iced::window::latest()
                    .and_then(iced::window::screenshot)
                    .map(Message::ShotTaken);
            }
            Message::ShotTaken(shot) => {
                if let Some(path) = std::env::var_os("HEARTH_SCREENSHOT") {
                    let saved = image::RgbaImage::from_raw(shot.size.width, shot.size.height, shot.rgba.to_vec())
                        .map(|img| img.save(&path));
                    eprintln!("screenshot {}: {saved:?}", std::path::Path::new(&path).display());
                }
                return iced::exit();
            }
            Message::Picked(who, path) => {
                let Some(path) = path else { return Task::none() };
                match who {
                    Pick::AddTarget | Pick::AddWorkDir => return add::update(self, add::Msg::Picked(who, path)),
                    Pick::Art(id, slot) => return game::update(self, game::Msg::ArtPicked(id, slot, path)),
                    Pick::TricksRun(id) => return tricks::picked(self, id, path),
                    Pick::ModArchive(id) => return mods::picked(self, id, path),
                    Pick::EpicRoot(_) => {
                        self.ctx.config.epic.install_root = Some(path);
                        if let Err(e) = self.ctx.save_config() {
                            tracing::warn!("saving config: {e}");
                        }
                    }
                    Pick::EpicLink(id) => return downloads::update(self, downloads::Msg::EpicStart(id, crate::epic_install::Mode::Link { dir: path })),
                }
            }
        }
        Task::none()
    }

    fn open(&mut self, page: Page) -> Task<Message> {
        self.page = page;
        if let Page::Mods(id) = page {
            if self.mods.as_ref().is_none_or(|p| p.game_id != id) {
                return mods::open(self, id);
            }
            return Task::none();
        }
        if let Page::Tricks(id) = page {
            // A job keeps running on its own; reopening shows a fresh page.
            if self.tricks.as_ref().is_none_or(|t| t.game_id != id) {
                return tricks::open(self, id);
            }
            return Task::none();
        }
        if let Page::Game(id) = page
            && self.game(id).is_some_and(|g| g.provider == ProviderId::Steam)
        {
            self.libraries = crate::steam_install::libraries(&self.ctx.config);
        }
        self.settings = match page {
            Page::Game(id) if self.game(id).is_some_and(|g| matches!(g.provider, ProviderId::Local | ProviderId::Epic)) => Some(game::Settings::load(self, id)),
            _ => None,
        };
        if let Page::Game(id) = page
            && let Some(g) = self.game(id)
            && g.provider == ProviderId::Steam
            && (g.art.hero.is_none() || g.art.logo.is_none())
        {
            let paths = self.ctx.paths.clone();
            return Task::perform(
                async move { library_sync::fetch_page_art(paths, id).await.map_err(|e| e.to_string()) },
                Message::PageArt,
            );
        }
        Task::none()
    }

    /// Keeps the hidden Steam client running while the option is on.
    fn subscription(&self) -> iced::Subscription<Message> {
        let keep_alive = if steam_autostart(&self.ctx.config, crate::session::in_session()) {
            iced::time::every(std::time::Duration::from_secs(30)).map(|_| Message::SteamKeepAlive)
        } else {
            iced::Subscription::none()
        };
        let mounts = iced::time::every(std::time::Duration::from_secs(20)).map(|_| Message::MountCheck);
        // Hot reload of the console theme (only its own folder is watched).
        let theme = match (&self.console, &self.theme.dir) {
            (Some(_), Some(dir)) => iced::Subscription::run_with(dir.clone(), watch_theme).map(|_| Message::ThemeChanged),
            _ => iced::Subscription::none(),
        };
        // nxm:// links from the browser (`hearth --nxm` hands them over).
        let links = iced::Subscription::run_with(crate::nexus::socket_path(&self.ctx.paths), nexus::listen).map(|l| Message::Nexus(nexus::Msg::Link(l)));
        // Ctrl +/-/0: text size, in every window.
        let zoom = iced::keyboard::listen().map(Message::ZoomKey);
        // The window's close button goes through Exit (asks while downloading).
        let close = iced::window::close_requests().map(|_| Message::Exit);
        iced::Subscription::batch([keep_alive, mounts, theme, links, zoom, close, console::subscription(self)])
    }

    /// Text/icon size: `HEARTH_SCALE`, else `[ui] scale` (both on top of
    /// the monitor's own scale).
    fn scale(&self) -> f32 {
        std::env::var("HEARTH_SCALE").ok().and_then(|v| v.parse::<f32>().ok()).filter(|v| (0.25..=4.0).contains(v)).unwrap_or(self.ctx.config.ui.scale.clamp(0.5, 3.0))
    }

    fn view(&self) -> Element<'_, Message> {
        if let Some(c) = &self.console {
            return console::view(self, c);
        }
        if self.mini {
            return library::mini(self);
        }
        let body: Element<'_, Message> = match self.page {
            Page::Library => library::view(self),
            Page::Game(id) => match self.game(id) {
                Some(g) => game::view(self, g),
                None => library::view(self),
            },
            Page::ModsHome => mods::home(self),
            Page::Downloads => downloads::view(self),
            Page::Mods(_) => match &self.mods {
                Some(p) => mods::view(self, p),
                None => library::view(self),
            },
            Page::Tricks(_) => match &self.tricks {
                Some(t) => tricks::view(self, t),
                None => library::view(self),
            },
            Page::Add => add::view(&self.add),
            Page::Accounts => steam::view(self),
        };
        // A FOMOD installer waiting for choices comes before any page.
        let body: Element<'_, Message> = match self.fomod.first() {
            Some(c) => fomod::view(self, c),
            None => body,
        };
        let body: Element<'_, Message> = if self.quit_ask {
            use hearth_core::downloads::State;
            let n = self.transfers.active().filter(|e| matches!(e.state, State::Downloading | State::Queued | State::Installing)).count();
            let ask = row![
                text(format!("{} still running. Quitting stops {} (Steam installs resume later from where they stopped; mod downloads start over).", if n == 1 { "1 download is".to_owned() } else { format!("{n} downloads are") }, if n == 1 { "it" } else { "them" })).size(14).width(Length::Fill),
                button(text("Keep Hearth open").size(14)).style(button::primary).on_press(Message::ExitCancel),
                button(text("Quit anyway").size(14)).style(button::danger).on_press(Message::ExitAnyway),
            ]
            .spacing(10)
            .align_y(iced::Alignment::Center);
            column![container(ask).padding([8, 16]).style(container::rounded_box), body].into()
        } else {
            body
        };
        let body: Element<'_, Message> = match nexus::banner(self) {
            Some(b) => column![container(b).padding([8, 16]), body].into(),
            None => body,
        };
        row![self.sidebar(), rule::vertical(1), container(body).width(Length::Fill).height(Length::Fill)].into()
    }

    fn sidebar(&self) -> Element<'_, Message> {
        let busy = self.transfers.active().count();
        let downloads_label: &'static str = if busy > 0 { "Downloads •" } else { "Downloads" };
        let nav = |label: &'static str, page: Page| {
            let active = self.page == page || (page == Page::Library && matches!(self.page, Page::Game(_) | Page::Tricks(_))) || (page == Page::ModsHome && matches!(self.page, Page::Mods(_)));
            button(text(label).size(16))
                .width(Length::Fill)
                .style(if active { button::primary } else { button::text })
                .on_press(Message::Nav(page))
        };
        let mut col = column![
            text("Hearth").size(26),
            space::vertical().height(12),
            nav("Library", Page::Library),
            nav("Mods", Page::ModsHome),
            nav(downloads_label, Page::Downloads),
            nav("Add game or app", Page::Add),
            nav("Accounts", Page::Accounts),
            space::vertical().height(Length::Fill),
        ]
        .spacing(6)
        .padding(16)
        .width(200);
        // What is downloading (all kinds); the Downloads page has the rest.
        let active: Vec<_> = self.transfers.active().collect();
        for e in active.iter().take(3) {
            col = col.push(button(text(format!("⬇ {}", e.title)).size(12)).padding(0).style(button::text).on_press(Message::Nav(Page::Downloads)));
            if let Some(p) = e.progress {
                col = col.push(progress_bar(0.0..=1.0, p).girth(6));
            }
            let speed = match &e.again {
                Some(hearth_core::downloads::Again::Steam { game_id } | hearth_core::downloads::Again::Epic { game_id }) => {
                    self.downloads.get(game_id).map(|d| d.speed_text()).unwrap_or_default()
                }
                _ => String::new(),
            };
            let pct = e.progress.map(|p| format!("{:.0}%  ", p * 100.0)).unwrap_or_default();
            col = col.push(text(format!("{pct}{speed}")).size(11));
        }
        if active.len() > 3 {
            col = col.push(text(format!("and {} more", active.len() - 3)).size(11));
        }
        match &self.sync {
            Some(s) => {
                col = col.push(text(&s.step).size(12));
                if let Some((done, total)) = s.art {
                    col = col.push(progress_bar(0.0..=total.max(1) as f32, done as f32).girth(6));
                    col = col.push(text(format!("{done} / {total}")).size(11));
                }
            }
            None => {
                if let Some(note) = &self.sync_note {
                    col = col.push(text(note).size(11));
                }
                col = col.push(button(text("Refresh library").size(13)).style(button::secondary).on_press(Message::Sync));
                col = col.push(
                    row![
                        button(text(if self.fullscreen { "Leave full screen" } else { "Full screen" }).size(13)).style(button::secondary).on_press(Message::ToggleFullscreen),
                        button(text("Console mode").size(13)).style(button::primary).on_press(Message::ToConsole),
                    ]
                    .spacing(6),
                );
                // Text and icon size (Ctrl +/- too).
                col = col.push(
                    row![
                        text(format!("Text size {:.0}%", self.scale() * 100.0)).size(11).width(Length::Fill),
                        button(text("−").size(12)).padding([0, 8]).style(button::secondary).on_press(Message::Zoom(-1)),
                        button(text("+").size(12)).padding([0, 8]).style(button::secondary).on_press(Message::Zoom(1)),
                    ]
                    .spacing(4)
                    .align_y(iced::Alignment::Center),
                );
            }
        }
        col.into()
    }
}

/// Closes Hearth. In the login session the process ends here, at once:
/// leaving through iced waits for background work to wind down (measured
/// 8 s of black screen with a cursor after Log out), and the session is
/// waiting for this process to end. Nothing is lost: settings and the
/// hand-over file are written before this is called, and a running game's
/// files in the runtime folder are replaced at the next start.
pub(crate) fn quit() -> Task<Message> {
    if crate::session::in_session() {
        tracing::warn!("session: Hearth closing now");
        std::process::exit(0);
    }
    iced::exit()
}

/// Whether Hearth keeps Valve's Steam client running in the tray: only
/// when the owner turned it on, and never in the login session (there
/// Hearth is the console; Steam starts only when a game needs it).
pub(crate) fn steam_autostart(config: &hearth_core::Config, in_session: bool) -> bool {
    config.steam.start_with_hearth && !in_session
}

/// Test hook: `HEARTH_DEBUG_SESSION=logout|switch:<id>|poweroff|restart|screens|extend`
/// picks that login-session choice a few seconds after start, as if chosen
/// from the console menu (nested session tests; no controller needed).
fn debug_session_action() -> Task<Message> {
    use console::{Action, Msg, SessionAsk};
    let Ok(what) = std::env::var("HEARTH_DEBUG_SESSION") else { return Task::none() };
    let menu = |ask: Option<SessionAsk>| {
        let mut v = vec![Message::Console(Msg::Action(Action::Menu))];
        v.extend(ask.map(|a| Message::Console(Msg::SessionAsk(a))));
        v
    };
    let msgs: Vec<Message> = match what.as_str() {
        "logout" => vec![Message::Exit],
        "poweroff" => vec![Message::Console(Msg::PowerNow(crate::session::Power::Off))],
        "restart" => vec![Message::Console(Msg::PowerNow(crate::session::Power::Restart))],
        "menu" => menu(None),
        "screens" => menu(Some(SessionAsk::Screens)),
        "extend" => [menu(Some(SessionAsk::Screens)), vec![Message::Console(Msg::SetScreens(crate::session::Screens::Extend))]].concat(),
        s => match s.strip_prefix("switch:") {
            Some(id) => vec![Message::Console(Msg::SwitchDesktop(id.to_owned()))],
            None => return Task::none(),
        },
    };
    tracing::warn!("debug: session choice {what} in 4 s");
    let mut t = Task::perform(tokio::time::sleep(std::time::Duration::from_secs(4)), |_| Message::Noop);
    for m in msgs {
        t = t.chain(Task::done(m));
    }
    t
}

/// Change events from a theme folder (kqueue on FreeBSD through `notify`).
/// The watcher lives as long as the stream: dropped when console mode or
/// the theme folder changes.
#[allow(clippy::ptr_arg)] // Subscription::run_with hands over `&PathBuf`.
fn watch_theme(dir: &PathBuf) -> impl iced::futures::Stream<Item = ()> + use<> {
    use iced::futures::{SinkExt, StreamExt};
    let dir = dir.clone();
    iced::stream::channel(8, async move |mut out: iced::futures::channel::mpsc::Sender<()>| {
        let (tx, mut rx) = iced::futures::channel::mpsc::unbounded();
        let _watcher = match hearth_theme::watch(&dir, move || {
            let _ = tx.unbounded_send(());
        }) {
            Ok(w) => w,
            Err(e) => {
                tracing::warn!("watching {}: {e}", dir.display());
                return;
            }
        };
        while rx.next().await.is_some() {
            // Several events per save: pass one on, drop the burst.
            while rx.try_recv().is_ok() {}
            if out.send(()).await.is_err() {
                break;
            }
        }
    })
}

#[cfg(test)]
mod session_steam_tests {
    use super::steam_autostart;

    #[test]
    fn steam_never_starts_in_the_login_session() {
        let mut c = hearth_core::Config::default();
        assert!(!c.steam.start_with_hearth, "off by default");
        assert!(!steam_autostart(&c, false));
        c.steam.start_with_hearth = true;
        assert!(steam_autostart(&c, false), "desktop window: the owner's choice");
        assert!(!steam_autostart(&c, true), "login session: never, even when turned on");
    }
}
