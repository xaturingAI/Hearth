//! Console "Manage game" screen: everything for one game without leaving
//! full screen. Three sections, all controller-driven:
//! - **Mods**: enable/disable (deploys at once), priority (shoulders),
//!   install an archive from Downloads, back to the vanilla game.
//! - **Wine tools**: winecfg/regedit/... and common winetricks verbs (the
//!   same jobs as the Desktop page; output shown here).
//! - **Runner**: which Proton/Wine build the game uses, and FreeBSD
//!   builds to download from the configured sources.

use super::*;
use iced::widget::{column, row, stack};
use hearth_core::models::RunnerRecord;
use hearth_mods::{GameLayout, Mod, ModStore};
use hearth_runners::catalog::Candidate;
use hearth_runners::tricks::Tool;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Mods,
    Wine,
    Runner,
}

pub const SECTIONS: [Section; 3] = [Section::Mods, Section::Wine, Section::Runner];

impl Section {
    fn label(self) -> &'static str {
        match self {
            Section::Mods => "Mods",
            Section::Wine => "Wine tools",
            Section::Runner => "Runner",
        }
    }
}

/// Winetricks verbs offered in console mode (the full list is on the
/// Desktop page); the ones games ask for most.
const COMMON_VERBS: &[&str] = &["vcrun2022", "vcrun2019", "vcrun2010", "vcrun2008", "d3dx9", "d3dcompiler_47", "xact", "corefonts", "dotnet48", "physx", "mfc140", "faudio"];

/// Sub-pages of the Mods section.
#[derive(Debug, Clone)]
pub enum Page {
    SignIn,
    Browse { query: String, offset: u64, total: u64, mods: Vec<hearth_nexus::api::ModInfo>, loading: bool },
    Files { info: hearth_nexus::api::ModInfo, files: Option<Vec<hearth_nexus::api::FileInfo>> },
    Collections(Option<Vec<hearth_nexus::api::CollectionSummary>>),
    Collection(Option<hearth_nexus::api::Collection>),
    Profiles,
    Archives(Vec<PathBuf>),
    /// The sorted load order with LOOT's messages.
    LoadOrder,
    /// One plugin: on/off, details, group, rules and messages.
    Plugin(String),
    /// Plugins that share records or archive files with this one.
    Conflicts(String),
    PickGroup(String),
    /// Choose a plugin for a rule (load after, requires, incompatible).
    PickPlugin(String, RuleKind),
    /// Choose the kind of note before typing it.
    PickLevel(String),
    Groups,
    /// A new group's name is known: choose what it loads after.
    PickGroupAfter(String),
    /// Where the masterlist comes from.
    Source,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleKind {
    After,
    Req,
    Inc,
}

/// What the on-screen keyboard's text is for.
#[derive(Debug, Clone)]
pub enum Pending {
    Note(String, hearth_mods::loot::masterlist::Level),
    Tag(String),
    File(String, RuleKind),
    GroupName,
    /// Cleaning tool (and counts) for a plugin version: dirty?
    Cleaning(String, u32, bool),
    Link(String),
    GroupDescription(String),
    Source,
}

const PAGE_SIZE: u64 = 20;

pub struct Hub {
    pub game_id: i64,
    pub section: Section,
    pub index: usize,
    /// Mod store folder and where its mods go, or why mods are not possible.
    mods_at: Result<(PathBuf, GameLayout), String>,
    mods: Vec<Mod>,
    /// Sub-pages of the Mods section (Back pops one); empty = the list.
    pages: Vec<Page>,
    /// Nexus game (numeric id, domain) for this game, once looked up.
    nexus_game: Option<Result<(u64, String), String>>,
    runners: Vec<(i64, RunnerRecord)>,
    runner: Option<i64>,
    steam: bool,
    candidates: Vec<Candidate>,
    pub(crate) busy: Option<String>,
    note: Option<Result<String, String>>,
    report: Option<hearth_mods::loot::Report>,
    /// The report is a sort not applied yet.
    preview: bool,
    pending: Option<Pending>,
    /// Which plugins the load order list shows (LOOT's filters):
    /// 0 all, 1 only with messages, 2 only active.
    lo_view: u8,
    /// The game's script extender, read when the hub opens and after
    /// changes (reading the game exe's version is not free).
    loader: Option<crate::loaders::Info>,
    /// (appid, Hearth's data folder, Steam home) for re-reading it.
    loader_ctx: Option<(u32, PathBuf, Option<PathBuf>)>,
}

impl Hub {
    fn reread_loader(&mut self) {
        self.loader = match (&self.loader_ctx, self.mods_at.as_ref()) {
            (Some((appid, data, sh)), Ok((_, l))) => crate::loaders::info(sh.as_deref(), data, *appid, &l.game_dir),
            _ => None,
        };
    }
}

#[derive(Debug, Clone)]
pub enum HubMsg {
    /// Mouse/touch: a row was clicked (focus it and confirm).
    Click(usize),
    /// Mouse/touch: a section button was clicked.
    Section(Section),
    ToggleMod(String),
    Push(Page),
    NexusGame(Result<(u64, String), String>),
    Search,
    Mods(u64, Result<(Vec<hearth_nexus::api::ModInfo>, u64), String>),
    Files(u64, Result<Vec<hearth_nexus::api::FileInfo>, String>),
    Collections(Result<Vec<hearth_nexus::api::CollectionSummary>, String>),
    OpenCollection(String),
    CollectionLoaded(Result<hearth_nexus::api::Collection, String>),
    InstallCollection,
    Profile(String),
    NewProfile,
    AllOff,
    AllOn,
    SortPlugins,
    UpdateMasterlist,
    UndoSort,
    Sorted(Result<Box<hearth_mods::loot::Report>, String>),
    ApplySort,
    DiscardSort,
    /// Next load order filter (all / with messages / active).
    CycleView,
    /// Play starts the script extender (true) or the game.
    LoaderOn(bool),
    /// Download and install the extender build for this game.
    LoaderGet,
    /// me3: download its latest release / Play starts it.
    Me3Install,
    Me3On(bool),
    LoaderPicked(Result<(String, u64, u64, String), String>),
    /// Copy text to the clipboard; the note says what was copied.
    Copy(String, String),
    SetGroup(String, Option<String>),
    Rule(String, hearth_mods::loot::RuleEdit),
    TogglePlugin(String, bool),
    /// Ask for text on the on-screen keyboard for this.
    Type(Pending),
    OskText(String),
    NewGroup(String, Option<String>),
    RemoveGroup(String),
    /// Masterlist source: Some(web address or file) or None = LOOT's.
    SetSource(Option<String>),
    /// Text from the on-screen keyboard for the search box.
    SetQuery(String),
    More,
    MoveMod(String, bool),
    ShowArchives,
    InstallArchive(PathBuf),
    ModsDone(Result<String, String>),
    Verb(String),
    SetRunner(Option<i64>),
    Candidates(Vec<Candidate>),
    InstallRunner(String),
    RunnerProgress(String),
    RunnerDone(Result<RunnerRecord, String>),
}

struct Item {
    label: String,
    detail: String,
    on: Option<Message>,
}

fn hub_msg(m: HubMsg) -> Message {
    Message::Console(Msg::Hub(m))
}

/// Opens the screen for `id` (focus moves to it).
pub fn open(app: &mut App, id: i64) -> Task<Message> {
    let Some(g) = app.game(id).cloned() else { return Task::none() };
    let mods_at = crate::mods::for_game(&mut app.ctx.db, &app.ctx.paths, &app.ctx.config, &g)
        .map(|(s, l)| (s.dir, l))
        .map_err(|e| e.to_string());
    let mods = mods_at.as_ref().ok().and_then(|(d, _)| ModStore::open(d.clone()).ok()).map(|s| s.mods()).unwrap_or_default();
    let runners = crate::launch::runners(&mut app.ctx.db, &app.ctx.config).unwrap_or_default();
    let runner = app.ctx.db.launch_config(id).ok().and_then(|c| c.runner_id);
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let steam_home = hearth_steam::local::find_steam_home(&home, app.ctx.config.steam.home.as_deref());
    let loader_ctx = crate::nexus_cli::steam_appid(&g).or_else(|| mods_at.as_ref().ok().and_then(|(_, l)| l.appid)).map(|a| (a, app.ctx.paths.data_dir.clone(), steam_home));
    let mut hub = Hub {
        game_id: id,
        section: Section::Mods,
        index: 0,
        mods_at,
        mods,
        pages: Vec::new(),
        nexus_game: None,
        runners,
        runner,
        steam: g.provider == ProviderId::Steam,
        candidates: Vec::new(),
        busy: None,
        note: None,
        report: None,
        preview: false,
        lo_view: 0,
        pending: None,
        loader: None,
        loader_ctx,
    };
    hub.reread_loader();
    let backdrop = backdrop_for(app, &g);
    if let Some(c) = app.console.as_mut() {
        c.hub = Some(hub);
        c.focus = Focus::Hub;
        set_backdrop(c, backdrop);
    }
    // Wine tools state (shared with the Desktop page) and runner downloads.
    let tricks = crate::ui::tricks::open(app, id);
    let (paths, secrets, title) = (app.ctx.paths.clone(), app.ctx.secrets.clone(), g.title.clone());
    let appid = crate::nexus_cli::steam_appid(&g);
    let nexus_game = Task::perform(
        async move {
            let c = crate::nexus::client(&secrets).map_err(|e| e.to_string())?;
            crate::nexus::game_for(&paths, &c, id, &title, appid).await
        },
        |r| hub_msg(HubMsg::NexusGame(r)),
    );
    let (repos, cache) = (app.ctx.config.runners.repos.clone(), app.ctx.paths.cache_dir.clone());
    let cands = Task::perform(async move { crate::runners_cli::available_from(&repos, &cache).await.0 }, |c| hub_msg(HubMsg::Candidates(c)));
    Task::batch([tricks, cands, nexus_game])
}

fn items(app: &App, h: &Hub) -> Vec<Item> {
    let mut v = Vec::new();
    match h.section {
        Section::Mods => mods_items(app, h, &mut v),
        Section::Wine => match app.tricks.as_ref().filter(|t| t.game_id == h.game_id).map(|t| (t, t.wine())) {
            Some((_, Err(e))) => v.push(Item { label: "Wine tools are not available".into(), detail: e.to_owned(), on: None }),
            None => v.push(Item { label: "Loading…".into(), detail: String::new(), on: None }),
            Some((t, Ok(w))) => {
                use crate::ui::tricks::Msg as T;
                for tool in [Tool::Winecfg, Tool::Regedit, Tool::Control, Tool::Explorer, Tool::Kill] {
                    v.push(Item { label: tool.label().into(), detail: String::new(), on: Some(Message::Tricks(T::Tool(tool))) });
                }
                let ready = w.exists() || !w.proton;
                for verb in COMMON_VERBS {
                    let done = t.installed().iter().any(|x| x == verb);
                    v.push(Item {
                        label: format!("{} {verb}", if done { "✓" } else { "+" }),
                        detail: if done {
                            "installed".into()
                        } else if ready {
                            "winetricks".into()
                        } else {
                            "start the game once first: Proton creates its prefix on the first run".into()
                        },
                        on: (!done && (w.exists() || !w.proton)).then(|| hub_msg(HubMsg::Verb(verb.to_string()))),
                    });
                }
            }
        },
        Section::Runner => {
            let usable = |r: &RunnerRecord| !h.steam || r.path.join("proton").is_file();
            let auto = if h.steam { "Automatic (system proton-cachyos)" } else { "Automatic" };
            v.push(Item { label: format!("{} {auto}", if h.runner.is_none() { "●" } else { "○" }), detail: String::new(), on: Some(hub_msg(HubMsg::SetRunner(None))) });
            for (id, r) in h.runners.iter().filter(|(_, r)| usable(r)) {
                v.push(Item {
                    label: format!("{} {}", if h.runner == Some(*id) { "●" } else { "○" }, r.name),
                    detail: r.path.display().to_string(),
                    on: Some(hub_msg(HubMsg::SetRunner(Some(*id)))),
                });
            }
            if app.ctx.config.runners.repos.is_empty() {
                v.push(Item {
                    label: "No download sources".into(),
                    detail: "add repos = [\"<FreeBSD pkg repo URL or folder>\"] under [runners] in ~/.config/hearth/config.toml".into(),
                    on: None,
                });
            }
            for c in &h.candidates {
                let installed = h.runners.iter().any(|(_, r)| r.path.file_name().is_some_and(|n| n.to_string_lossy() == c.dir_name()));
                if installed {
                    continue;
                }
                v.push(Item {
                    label: format!("⬇ Download {}", c.dir_name()),
                    detail: c.unfit.clone().unwrap_or_else(|| format!("{} build", c.info.abi)),
                    on: c.unfit.is_none().then(|| hub_msg(HubMsg::InstallRunner(c.dir_name()))),
                });
            }
        }
    }
    v
}

fn open_page(question: String, url: String) -> Option<Message> {
    Some(Message::Nexus(crate::ui::nexus::Msg::AskOpen(question, url)))
}

/// The Mods section: its sub-page if one is open, else the home list.
fn mods_items(app: &App, h: &Hub, v: &mut Vec<Item>) {
    use crate::ui::nexus::Msg as N;
    let nx = &app.nexus;
    let browser = nx.browser_name().to_owned();
    // Questions and downloads come first on every page.
    if let Some((q, _)) = &nx.ask_open {
        v.push(Item { label: format!("Yes, open {browser}"), detail: q.clone(), on: Some(Message::Nexus(N::OpenConfirmed)) });
        v.push(Item { label: "No".into(), detail: String::new(), on: Some(Message::Nexus(N::OpenCancelled)) });
        return;
    }
    for d in nx.downloads.iter().filter(|d| d.game_id == h.game_id) {
        use crate::ui::nexus::DlState as S;
        let (label, detail) = match &d.state {
            S::Browser => (format!("◌ {}", d.label), format!("waiting for \"Mod Manager Download\" in {browser}")),
            S::Queued => (format!("◌ {}", d.label), "queued".into()),
            S::Downloading(p) => (format!("⬇ {}  {p}%", d.label), "downloading from Nexus Mods".into()),
            S::Installing => (format!("⬇ {}", d.label), "unpacking and turning it on…".into()),
            S::Done(m) => (format!("✓ {}", d.label), m.clone()),
            S::Failed(e) => (format!("✗ {}", d.label), e.clone()),
        };
        v.push(Item { label, detail, on: None });
    }
    if nx.downloads.iter().any(|d| d.game_id == h.game_id && matches!(d.state, crate::ui::nexus::DlState::Done(_) | crate::ui::nexus::DlState::Failed(_))) {
        v.push(Item { label: "Clear finished downloads".into(), detail: String::new(), on: Some(Message::Nexus(N::ClearFinished)) });
    }
    let domain = h.nexus_game.as_ref().and_then(|r| r.as_ref().ok()).map(|(_, d)| d.clone());
    match h.pages.last() {
        Some(Page::SignIn) => {
            if !app.ctx.config.nexus.sso_application.is_empty() {
                v.push(Item { label: "Sign in with Nexus Mods".into(), detail: format!("opens {browser}; approve Hearth there"), on: Some(Message::Nexus(N::Sso)) });
            }
            v.push(Item {
                label: "1. Get my API key".into(),
                detail: format!("opens the API Access page on nexusmods.com in {browser}; copy your Personal API Key"),
                on: open_page(format!("Open nexusmods.com in {browser} to sign in and copy your API key?"), hearth_nexus::urls::API_KEY_PAGE.into()),
            });
            v.push(Item { label: "2. Paste the key from the clipboard".into(), detail: "Hearth checks it and keeps it in its secret store".into(), on: Some(Message::Nexus(N::PasteKey)) });
            v.push(Item {
                label: format!("{} Let Hearth catch \"Mod Manager Download\" buttons", if nx.handler { "✓" } else { "3." }),
                detail: if nx.handler { "done: downloads from the website come straight into Hearth".into() } else { "needed for free accounts".into() },
                on: (!nx.handler).then(|| Message::Nexus(N::RegisterHandler)),
            });
            if nx.has_key {
                v.push(Item { label: "Sign out of Nexus Mods".into(), detail: String::new(), on: Some(Message::Nexus(N::SignOut)) });
            }
        }
        Some(Page::Browse { query, offset, total, mods, loading }) => {
            v.push(Item {
                label: if query.is_empty() { "Search…".into() } else { format!("Search: {query}") },
                detail: "press A: on-screen keyboard (a keyboard works too)".into(),
                on: Some(Message::Console(Msg::OpenOsk(osk::For::NexusSearch, query.clone()))),
            });
            if *loading {
                v.push(Item { label: "Loading…".into(), detail: String::new(), on: None });
            }
            for mo in mods {
                v.push(Item {
                    label: mo.name.clone(),
                    detail: format!("{} · {} endorsements · {}", mo.author.clone().unwrap_or_default(), mo.endorsements, mo.summary.clone().unwrap_or_default()),
                    on: Some(hub_msg(HubMsg::Push(Page::Files { info: mo.clone(), files: None }))),
                });
            }
            if offset + PAGE_SIZE < *total {
                v.push(Item { label: "More…".into(), detail: format!("{} of {total}", offset + PAGE_SIZE), on: Some(hub_msg(HubMsg::More)) });
            }
        }
        Some(Page::Files { info, files }) => match files {
            None => v.push(Item { label: "Loading files…".into(), detail: String::new(), on: None }),
            Some(files) => {
                for f in files.iter().filter(|f| f.category.as_deref() != Some("ARCHIVED")) {
                    let on = match (&domain, nx.account.is_some()) {
                        (Some(d), true) => Some(Message::Nexus(N::Download(h.game_id, d.clone(), info.mod_id, f.file_id, format!("{} ({})", info.name, f.name)))),
                        _ => Some(hub_msg(HubMsg::Push(Page::SignIn))),
                    };
                    v.push(Item {
                        label: format!("{}  {}", f.name, f.version.clone().unwrap_or_default()),
                        detail: format!("{} · {:.1} MB{}", f.category.clone().unwrap_or_default().to_lowercase(), f.size as f64 / 1024.0, if nx.account.is_none() { " · sign in to download" } else { "" }),
                        on,
                    });
                }
            }
        },
        Some(Page::Collections(list)) => match list {
            None => v.push(Item { label: "Loading collections…".into(), detail: String::new(), on: None }),
            Some(list) => {
                for c in list {
                    v.push(Item { label: c.name.clone(), detail: c.slug.clone(), on: Some(hub_msg(HubMsg::OpenCollection(c.slug.clone()))) });
                }
            }
        },
        Some(Page::Collection(c)) => match c {
            None => v.push(Item { label: "Loading the collection…".into(), detail: String::new(), on: None }),
            Some(c) => {
                let needed = c.files.iter().filter(|f| !f.optional).count();
                let how = if nx.premium() { "downloads every file".to_owned() } else { format!("opens each file's page in {browser}, one at a time; press \"Mod Manager Download\" on each") };
                v.push(Item {
                    label: format!("Install this collection ({needed} mods)"),
                    detail: how,
                    on: if nx.account.is_some() { Some(hub_msg(HubMsg::InstallCollection)) } else { Some(hub_msg(HubMsg::Push(Page::SignIn))) },
                });
                for f in &c.files {
                    v.push(Item { label: format!("{}{}", f.mod_name, if f.optional { "  (optional)" } else { "" }), detail: f.archive.clone(), on: None });
                }
            }
        },
        Some(Page::Profiles) => {
            let p = h.mods_at.as_ref().ok().and_then(|(d, _)| ModStore::open(d.clone()).ok()).map(|s| s.profiles());
            if let Some(p) = p {
                for pr in &p.profiles {
                    let on = pr.name == p.active;
                    v.push(Item {
                        label: format!("{} {}", if on { "●" } else { "○" }, pr.name),
                        detail: format!("{} mods on", pr.enabled.len()),
                        on: (!on).then(|| hub_msg(HubMsg::Profile(pr.name.clone()))),
                    });
                }
            }
            v.push(Item { label: "New profile".into(), detail: "name it on the keyboard; starts with every mod off".into(), on: Some(hub_msg(HubMsg::NewProfile)) });
        }
        Some(Page::LoadOrder) => {
            use hearth_mods::loot::masterlist::Level;
            if h.preview && let Some(r) = &h.report {
                v.push(Item { label: format!("Apply the sorted order ({} plugins move)", r.moved), detail: "writes it to the game; \"Undo last sort\" puts the old one back".into(), on: Some(hub_msg(HubMsg::ApplySort)) });
                v.push(Item { label: "Discard the sorted order".into(), detail: "nothing changes".into(), on: Some(hub_msg(HubMsg::DiscardSort)) });
            }
            v.push(Item { label: "Sort now".into(), detail: "shows the sorted order first; you apply it".into(), on: Some(hub_msg(HubMsg::SortPlugins)) });
            let saved = h.mods_at.as_ref().ok().and_then(|(d, _)| ModStore::open(d.clone()).ok()).map_or(0, |s| s.sort_history().len());
            v.push(Item {
                label: if saved > 0 { format!("Undo last sort ({saved} saved)") } else { "Undo last sort".into() },
                detail: "puts back the order from before the last applied sort; again for the one before".into(),
                on: (saved > 0).then(|| hub_msg(HubMsg::UndoSort)),
            });
            v.push(Item { label: "Groups…".into(), detail: "your own groups of plugins".into(), on: Some(hub_msg(HubMsg::Push(Page::Groups))) });
            if let Some(repo) = h.mods_at.as_ref().ok().and_then(|(_, l)| crate::loot::repo_for(app.game(h.game_id).and_then(crate::nexus_cli::steam_appid), l)) {
                v.push(Item { label: "Masterlist source…".into(), detail: crate::loot::source_of(repo, &app.ctx.config.loot), on: Some(hub_msg(HubMsg::Push(Page::Source))) });
            }
            v.push(Item {
                label: "Update masterlist".into(),
                detail: h.report.as_ref().and_then(|r| r.masterlist.clone()).unwrap_or_else(|| "LOOT's community masterlist (downloaded at most once a day)".into()),
                on: Some(hub_msg(HubMsg::UpdateMasterlist)),
            });
            match &h.report {
                None => v.push(Item { label: "Not sorted yet".into(), detail: "press A on \"Sort now\"".into(), on: None }),
                Some(r) => {
                    v.push(Item {
                        label: format!("{} plugins, {} active · {} errors, {} warnings, {} notes", r.order.len(), r.order.len() - r.off.len(), r.count(Level::Error), r.count(Level::Warn), r.count(Level::Say)),
                        detail: "press A to copy the whole report (load order, messages, plugin details)".into(),
                        on: Some(hub_msg(HubMsg::Copy(hearth_mods::loot::report_text(r), "Report copied".into()))),
                    });
                    v.push(Item {
                        label: format!("Show: {}", ["all plugins", "only plugins with messages", "only active plugins"][h.lo_view as usize % 3]),
                        detail: "press A for the next filter".into(),
                        on: Some(hub_msg(HubMsg::CycleView)),
                    });
                    if let Some(c) = &r.cycle {
                        v.push(Item { label: "Not sorted: rules contradict each other".into(), detail: c.clone(), on: None });
                    }
                    for n in r.notes.iter().filter(|n| n.plugin.is_none()) {
                        let mark = match n.level {
                            Level::Error => "✗ ",
                            Level::Warn => "! ",
                            Level::Say => "",
                        };
                        v.push(Item { label: format!("{mark}{}", n.text), detail: String::new(), on: None });
                    }
                    for (i, p) in r.order.iter().enumerate() {
                        let notes: Vec<_> = r.notes.iter().filter(|n| n.plugin.as_deref() == Some(p.as_str())).collect();
                        if (h.lo_view == 1 && notes.is_empty()) || (h.lo_view == 2 && r.off.contains(p)) {
                            continue;
                        }
                        let worst = notes.iter().map(|n| n.level).max();
                        let mark = match worst {
                            Some(Level::Error) => "✗ ",
                            Some(Level::Warn) => "! ",
                            _ => "",
                        };
                        let group = r.groups.get(p).cloned().unwrap_or_default();
                        let detail = match notes.first() {
                            Some(n) => format!("{group} · {}", n.text),
                            None => group,
                        };
                        let off = if r.off.contains(p) { "  (off)" } else { "" };
                        v.push(Item { label: format!("{i:>3}  {mark}{p}{off}"), detail, on: Some(hub_msg(HubMsg::Push(Page::Plugin(p.clone())))) });
                    }
                }
            }
        }
        Some(Page::Plugin(name)) => {
            use hearth_mods::loot::RuleEdit as E;
            use hearth_mods::loot::masterlist::Level;
            let rules = h.mods_at.as_ref().ok().and_then(|(d, _)| ModStore::open(d.clone()).ok()).map(|s| s.user_rules()).unwrap_or_default();
            let mine = rules.plugins.get(name).cloned().unwrap_or_default();
            let r = h.report.as_ref();
            let fixed = h.mods_at.as_ref().ok().is_some_and(|(_, l)| l.present_base().iter().chain(l.implicit_plugins().iter()).any(|b| b.eq_ignore_ascii_case(name)));
            let on = !r.is_some_and(|r| r.off.contains(name));
            if fixed {
                v.push(Item { label: "On (part of the game)".into(), detail: "the game always loads it".into(), on: None });
            } else {
                v.push(Item { label: if on { "On: press A to turn it off".into() } else { "Off: press A to turn it on".into() }, detail: String::new(), on: Some(hub_msg(HubMsg::TogglePlugin(name.clone(), !on))) });
            }
            if let Some(i) = r.and_then(|r| r.info.get(name)) {
                let kind = match (i.master, i.light) {
                    (true, true) => "light master",
                    (true, false) => "master",
                    (false, true) => "light plugin",
                    _ => "plugin",
                };
                let detail = [
                    i.empty.then(|| "empty plugin".to_owned()),
                    i.archives.then(|| "loads archive".to_owned()),
                    i.version.clone().map(|v| format!("version {v}")),
                    i.crc.map(|c| format!("CRC {c:08X}")),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
                v.push(Item { label: kind.into(), detail, on: None });
                if !i.current_tags.is_empty() {
                    v.push(Item { label: "Bash Tags in the plugin".into(), detail: i.current_tags.join(", "), on: None });
                }
            }
            if let Some(c) = r.and_then(|r| r.overlaps.get(name)) {
                v.push(Item { label: format!("Conflicts with {} plugins…", c.len()), detail: "plugins that change the same records or archive files".into(), on: Some(hub_msg(HubMsg::Push(Page::Conflicts(name.clone())))) });
            }
            if let Some(y) = r.and_then(|r| r.metadata.get(name)) {
                v.push(Item { label: "Copy metadata".into(), detail: "this plugin's masterlist and your rules, as LOOT YAML".into(), on: Some(hub_msg(HubMsg::Copy(y.clone(), format!("Metadata of {name} copied")))) });
            }
            let group = r.and_then(|r| r.groups.get(name).cloned()).unwrap_or_else(|| "default".into());
            v.push(Item { label: format!("Group: {group}"), detail: "press A to choose another group".into(), on: Some(hub_msg(HubMsg::Push(Page::PickGroup(name.clone())))) });
            v.push(Item { label: "Load after…".into(), detail: "a plugin this one must load after".into(), on: Some(hub_msg(HubMsg::Push(Page::PickPlugin(name.clone(), RuleKind::After)))) });
            v.push(Item { label: "Requires…".into(), detail: "a file this one needs (a warning when it is missing)".into(), on: Some(hub_msg(HubMsg::Push(Page::PickPlugin(name.clone(), RuleKind::Req)))) });
            v.push(Item { label: "Incompatible with…".into(), detail: "a file that must not be used with this one".into(), on: Some(hub_msg(HubMsg::Push(Page::PickPlugin(name.clone(), RuleKind::Inc)))) });
            v.push(Item { label: "Add a note…".into(), detail: "your own message for this plugin".into(), on: Some(hub_msg(HubMsg::Push(Page::PickLevel(name.clone())))) });
            v.push(Item { label: "Add a Bash Tag…".into(), detail: "type the tag; start with - to remove one".into(), on: Some(hub_msg(HubMsg::Type(Pending::Tag(name.clone())))) });
            if let Some(crc) = r.and_then(|r| r.info.get(name)).and_then(|i| i.crc) {
                v.push(Item { label: format!("Mark this version dirty (CRC {crc:08X})…"), detail: "type the tool and counts, e.g. SSEEdit 4.1.5 itm 3 udr 2 nav 0".into(), on: Some(hub_msg(HubMsg::Type(Pending::Cleaning(name.clone(), crc, true)))) });
                v.push(Item { label: format!("Mark this version clean (CRC {crc:08X})…"), detail: "type the tool you checked it with".into(), on: Some(hub_msg(HubMsg::Type(Pending::Cleaning(name.clone(), crc, false)))) });
            }
            v.push(Item { label: "Add a download link…".into(), detail: "https://... then an optional name".into(), on: Some(hub_msg(HubMsg::Type(Pending::Link(name.clone())))) });
            let rm = |label: String, e: E| Item { label, detail: "press A to remove this rule".into(), on: Some(hub_msg(HubMsg::Rule(name.clone(), e))) };
            if let Some(g) = &mine.group {
                v.push(rm(format!("Your group: {g}"), E::SetGroup(None)));
            }
            for x in &mine.after {
                v.push(rm(format!("Loads after {x}"), E::RemoveAfter(x.clone())));
            }
            for x in &mine.req {
                v.push(rm(format!("Requires {x}"), E::RemoveReq(x.clone())));
            }
            for x in &mine.inc {
                v.push(rm(format!("Incompatible with {x}"), E::RemoveInc(x.clone())));
            }
            for (i, (l, t)) in mine.msgs.iter().enumerate() {
                v.push(rm(format!("Your {l}: {t}"), E::RemoveMessage(i)));
            }
            for t in &mine.tags {
                v.push(rm(format!("Bash Tag {t}"), E::RemoveTag(t.clone())));
            }
            for (i, c) in mine.dirty.iter().enumerate() {
                v.push(rm(format!("Dirty: CRC {:08X} ({})", c.crc, c.util), E::RemoveDirty(i)));
            }
            for (i, c) in mine.clean.iter().enumerate() {
                v.push(rm(format!("Verified clean: CRC {:08X} ({})", c.crc, c.util), E::RemoveClean(i)));
            }
            for (link, label) in &mine.urls {
                v.push(rm(format!("Link: {}", if label.is_empty() { link } else { label }), E::RemoveUrl(link.clone())));
            }
            if !mine.is_empty() {
                v.push(Item { label: "Clear all my rules for this plugin".into(), detail: String::new(), on: Some(hub_msg(HubMsg::Rule(name.clone(), E::Clear))) });
            }
            if let Some(t) = r.and_then(|r| r.tags.get(name)) {
                v.push(Item { label: "Bash Tags suggested".into(), detail: format!("for Wrye Bash: {}", t.join(", ")), on: None });
            }
            for n in r.iter().flat_map(|r| r.notes.iter()).filter(|n| n.plugin.as_deref() == Some(name.as_str())) {
                // A missing requirement on Nexus: press A to get it here.
                let get = hearth_nexus::urls::mod_link(&n.text).filter(|_| n.text.contains(" requires "));
                v.push(Item {
                    label: if get.is_some() { "Get the missing mod from Nexus".into() } else { n.level.to_string() },
                    detail: n.text.clone(),
                    on: get.map(|(_, id)| hub_msg(HubMsg::Push(Page::Files { info: hearth_nexus::api::ModInfo::by_id(id, &format!("mod {id}")), files: None }))),
                });
            }
            for (link, label) in r.iter().flat_map(|r| r.urls.get(name)).flatten() {
                let on = match hearth_nexus::urls::mod_link(link) {
                    Some((_, id)) => Some(hub_msg(HubMsg::Push(Page::Files { info: hearth_nexus::api::ModInfo::by_id(id, name), files: None }))),
                    None => Some(Message::Nexus(crate::ui::nexus::Msg::AskOpen(format!("Open {link} in {}?", app.nexus.browser_name()), link.clone()))),
                };
                v.push(Item { label: if label.is_empty() { "Where to get it".into() } else { label.clone() }, detail: link.clone(), on });
            }
            let _ = Level::Say;
        }
        Some(Page::Conflicts(name)) => {
            for c in h.report.iter().flat_map(|r| r.overlaps.get(name)).flatten() {
                v.push(Item { label: c.clone(), detail: h.report.as_ref().and_then(|r| r.groups.get(c).cloned()).unwrap_or_default(), on: Some(hub_msg(HubMsg::Push(Page::Plugin(c.clone())))) });
            }
        }
        Some(Page::PickGroup(name)) => {
            for g in h.report.iter().flat_map(|r| r.group_names.iter()) {
                v.push(Item { label: g.clone(), detail: String::new(), on: Some(hub_msg(HubMsg::SetGroup(name.clone(), Some(g.clone())))) });
            }
        }
        Some(Page::PickPlugin(name, kind)) => {
            use hearth_mods::loot::RuleEdit as E;
            if *kind != RuleKind::After {
                v.push(Item { label: "Type a file name…".into(), detail: "for a file that is not installed".into(), on: Some(hub_msg(HubMsg::Type(Pending::File(name.clone(), *kind)))) });
            }
            for p in h.report.iter().flat_map(|r| r.order.iter()).filter(|p| *p != name) {
                let e = match kind {
                    RuleKind::After => E::AddAfter(p.clone()),
                    RuleKind::Req => E::AddReq(p.clone()),
                    RuleKind::Inc => E::AddInc(p.clone()),
                };
                v.push(Item { label: p.clone(), detail: String::new(), on: Some(hub_msg(HubMsg::Rule(name.clone(), e))) });
            }
        }
        Some(Page::PickLevel(name)) => {
            use hearth_mods::loot::masterlist::Level;
            for (l, d) in [(Level::Say, "a note"), (Level::Warn, "a warning"), (Level::Error, "an error")] {
                v.push(Item { label: format!("Add {d}…"), detail: "then type it".into(), on: Some(hub_msg(HubMsg::Type(Pending::Note(name.clone(), l)))) });
            }
        }
        Some(Page::Groups) => {
            let rules = h.mods_at.as_ref().ok().and_then(|(d, _)| ModStore::open(d.clone()).ok()).map(|s| s.user_rules()).unwrap_or_default();
            v.push(Item { label: "New group…".into(), detail: "name it, then choose what it loads after".into(), on: Some(hub_msg(HubMsg::Type(Pending::GroupName))) });
            for g in &rules.groups {
                v.push(Item {
                    label: format!("Remove group {}", g.name),
                    detail: format!("loads after {}", if g.after.is_empty() { "nothing".to_owned() } else { g.after.join(", ") }),
                    on: Some(hub_msg(HubMsg::RemoveGroup(g.name.clone()))),
                });
            }
            for (g, (desc, after)) in h.report.iter().flat_map(|r| r.group_info.iter()) {
                v.push(Item {
                    label: format!("Describe {g}…"),
                    detail: format!("after {}{}", if after.is_empty() { "nothing".to_owned() } else { after.join(", ") }, if desc.is_empty() { String::new() } else { format!(" · {desc}") }),
                    on: Some(hub_msg(HubMsg::Type(Pending::GroupDescription(g.clone())))),
                });
            }
            if rules.groups.is_empty() {
                v.push(Item { label: "You have no groups of your own yet".into(), detail: "masterlist groups are offered on each plugin".into(), on: None });
            }
        }
        Some(Page::Source) => {
            v.push(Item { label: "Use LOOT's masterlist".into(), detail: "the default, downloaded at most once a day".into(), on: Some(hub_msg(HubMsg::SetSource(None))) });
            v.push(Item { label: "Type a web address or file…".into(), detail: "https://.../masterlist.yaml or /path/to/masterlist.yaml".into(), on: Some(hub_msg(HubMsg::Type(Pending::Source))) });
        }
        Some(Page::PickGroupAfter(new)) => {
            v.push(Item { label: "Nothing (no order of its own)".into(), detail: String::new(), on: Some(hub_msg(HubMsg::NewGroup(new.clone(), None))) });
            for g in h.report.iter().flat_map(|r| r.group_names.iter()) {
                v.push(Item { label: format!("After {g}"), detail: String::new(), on: Some(hub_msg(HubMsg::NewGroup(new.clone(), Some(g.clone())))) });
            }
        }
        Some(Page::Archives(list)) => {
            for p in list {
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                v.push(Item { label: format!("Install {name}"), detail: p.parent().map(|d| d.display().to_string()).unwrap_or_default(), on: Some(hub_msg(HubMsg::InstallArchive(p.clone()))) });
            }
            if list.is_empty() {
                v.push(Item { label: "No mod archives found".into(), detail: "Put .zip/.7z/.rar files in ~/Downloads".into(), on: None });
            }
        }
        None => match &h.mods_at {
            Err(e) => v.push(Item { label: "Mods are not available".into(), detail: e.clone(), on: None }),
            Ok((dir, layout)) => {
                let account = match (&nx.account, nx.checking) {
                    (Some(a), _) => (format!("Nexus Mods: {}{}", a.name, if a.is_premium { " (Premium)" } else { "" }), "account, sign out, download buttons".to_owned()),
                    (None, true) => ("Nexus Mods: checking…".into(), String::new()),
                    (None, false) => ("Sign in to Nexus Mods".into(), format!("uses {browser}; you never leave Hearth for anything else")),
                };
                v.push(Item { label: account.0, detail: account.1, on: Some(hub_msg(HubMsg::Push(Page::SignIn))) });
                match &h.nexus_game {
                    Some(Ok((_, d))) => {
                        v.push(Item { label: "Browse mods on Nexus".into(), detail: format!("most endorsed first · nexusmods.com/{d}"), on: Some(hub_msg(HubMsg::Push(Page::Browse { query: String::new(), offset: 0, total: 0, mods: Vec::new(), loading: true }))) });
                        v.push(Item { label: "Collections on Nexus".into(), detail: "curated mod lists, installed in one go".into(), on: Some(hub_msg(HubMsg::Push(Page::Collections(None)))) });
                    }
                    Some(Err(e)) => v.push(Item { label: "Not on Nexus Mods".into(), detail: e.clone(), on: None }),
                    None => v.push(Item { label: "Looking this game up on Nexus Mods…".into(), detail: String::new(), on: None }),
                }
                let profiles = ModStore::open(dir.clone()).map(|s| s.profiles()).ok();
                if let Some(p) = &profiles {
                    v.push(Item { label: format!("Profile: {}", p.active), detail: format!("{} profiles · each has its own mods on/off", p.profiles.len()), on: Some(hub_msg(HubMsg::Push(Page::Profiles))) });
                }
                if h.mods.iter().any(|m| m.enabled) {
                    v.push(Item { label: "Turn all mods off".into(), detail: "plays the vanilla game; \"turn back on\" restores this set".into(), on: Some(hub_msg(HubMsg::AllOff)) });
                } else if profiles.as_ref().is_some_and(|p| p.suspended.is_some()) {
                    v.push(Item { label: "Turn mods back on".into(), detail: "the mods that were on before".into(), on: Some(hub_msg(HubMsg::AllOn)) });
                }
                if layout.is_bethesda() {
                    v.push(Item {
                        label: "Load order".into(),
                        detail: "sort with LOOT's community masterlist and your own rules; see LOOT's warnings".into(),
                        on: Some(hub_msg(HubMsg::Push(Page::LoadOrder))),
                    });
                }
                if let Some(info) = &h.loader {
                    let st = &info.status;
                    if st.installed() {
                        let mark = if info.on { "●" } else { "○" };
                        v.push(Item {
                            label: format!("{mark}  Play starts {}", info.loader.loader_exe),
                            detail: st.summary(),
                            on: Some(hub_msg(HubMsg::LoaderOn(!info.on))),
                        });
                    }
                    if let Some((_, id)) = info.loader.nexus
                        && (!st.installed() || st.matches_game() == Some(false))
                    {
                        let _ = id;
                        v.push(Item {
                            label: format!("Download and install {}", info.loader.name),
                            detail: format!("{} Hearth picks the build for your game from Nexus Mods.", st.summary()),
                            on: Some(hub_msg(HubMsg::LoaderGet)),
                        });
                    }
                }
                if let Some((appid, data, _)) = &h.loader_ctx
                    && hearth_mods::me3::for_appid(*appid).is_some()
                {
                    match crate::me3::installed(data) {
                        None => v.push(Item { label: "Download and install me3".into(), detail: "the mod loader for this game; Hearth writes its profile from your mods".into(), on: Some(hub_msg(HubMsg::Me3Install)) }),
                        Some((tag, _)) => {
                            let on = crate::me3::is_on(data, *appid);
                            v.push(Item {
                                label: format!("{}  Play starts me3", if on { "●" } else { "○" }),
                                detail: format!("me3 {tag}: loads your enabled mods, keeps the game off the official servers"),
                                on: Some(hub_msg(HubMsg::Me3On(!on))),
                            });
                        }
                    }
                }
                v.push(Item { label: "Install a mod from Downloads…".into(), detail: format!("goes into {}", layout.target.display()), on: Some(hub_msg(HubMsg::ShowArchives)) });
                for mo in &h.mods {
                    let mark = if mo.enabled { "●" } else { "○" };
                    let detail = if mo.plugins.is_empty() { mo.source.clone() } else { format!("plugins: {}", mo.plugins.join(", ")) };
                    v.push(Item { label: format!("{mark}  {}", mo.name), detail, on: Some(hub_msg(HubMsg::ToggleMod(mo.id.clone()))) });
                }
            }
        },
    }
}

/// Reloads the mod list after a download installed something.
/// A line for the player from elsewhere (a finished download).
pub fn set_note(app: &mut App, n: Result<String, String>) {
    if let Some(h) = app.console.as_mut().and_then(|c| c.hub.as_mut()) {
        h.note = Some(n);
    }
}

pub fn mods_changed(app: &mut App) {
    if let Some(h) = app.console.as_mut().and_then(|c| c.hub.as_mut())
        && let Ok((dir, _)) = &h.mods_at
        && let Ok(s) = ModStore::open(dir.clone())
    {
        h.mods = s.mods();
        h.reread_loader();
    }
}

/// Loads what a newly opened page shows.
fn load_page(app: &mut App) -> Task<Message> {
    let Some(h) = app.console.as_ref().and_then(|c| c.hub.as_ref()) else { return Task::none() };
    let Some(Ok((game_num, domain))) = h.nexus_game.clone() else { return Task::none() };
    let secrets = app.ctx.secrets.clone();
    match h.pages.last() {
        Some(Page::Browse { query, offset, .. }) => {
            let (q, off) = (query.clone(), *offset);
            Task::perform(
                async move {
                    let c = crate::nexus::client(&secrets).map_err(|e| e.to_string())?;
                    c.search_mods(&domain, Some(&q), off, PAGE_SIZE).await.map_err(|e| e.to_string())
                },
                move |r| hub_msg(HubMsg::Mods(off, r)),
            )
        }
        Some(Page::Files { info, files: None }) => {
            let mod_id = info.mod_id;
            Task::perform(
                async move {
                    let c = crate::nexus::client(&secrets).map_err(|e| e.to_string())?;
                    c.mod_files(game_num, mod_id).await.map_err(|e| e.to_string())
                },
                move |r| hub_msg(HubMsg::Files(mod_id, r)),
            )
        }
        Some(Page::Collections(None)) => Task::perform(
            async move {
                let c = crate::nexus::client(&secrets).map_err(|e| e.to_string())?;
                c.search_collections(&domain, 30).await.map_err(|e| e.to_string())
            },
            |r| hub_msg(HubMsg::Collections(r)),
        ),
        _ => Task::none(),
    }
}

/// Moves and confirms inside the screen.
pub fn act(app: &mut App, a: Action) -> Task<Message> {
    let Some(h) = app.console.as_ref().and_then(|c| c.hub.as_ref()) else { return Task::none() };
    let list = items(app, h);
    let (section, index) = (h.section, h.index.min(list.len().saturating_sub(1)));
    // On a sub-page, ←→ and the shoulders stay inside it.
    let picking = section == Section::Mods && (!h.pages.is_empty() || app.nexus.ask_open.is_some());
    fn hub(app: &mut App) -> Option<&mut Hub> {
        app.console.as_mut().and_then(|c| c.hub.as_mut())
    }
    match a {
        Action::Up => {
            if let Some(h) = hub(app) {
                h.index = index.saturating_sub(1);
            }
        }
        Action::Down => {
            if let Some(h) = hub(app) {
                h.index = (index + 1).min(list.len().saturating_sub(1));
            }
        }
        Action::Left | Action::Right if !picking => {
            let i = SECTIONS.iter().position(|s| *s == section).unwrap_or(0);
            let j = if a == Action::Left { i.saturating_sub(1) } else { (i + 1).min(SECTIONS.len() - 1) };
            if let Some(h) = hub(app) {
                h.section = SECTIONS[j];
                h.index = 0;
            }
        }
        Action::PageLeft | Action::PageRight if section == Section::Mods && !picking => {
            // Priority: the focused mod moves up/down the list.
            let id = app.console.as_ref().and_then(|c| c.hub.as_ref()).and_then(|h| h.mods.get(index)).map(|m| m.id.clone());
            if let Some(id) = id {
                if let Some(h) = hub(app) {
                    h.index = if a == Action::PageRight { (index + 1).min(h.mods.len() - 1) } else { index.saturating_sub(1) };
                }
                return update(app, HubMsg::MoveMod(id, a == Action::PageRight));
            }
        }
        Action::Confirm => {
            if let Some(m) = list.into_iter().nth(index).and_then(|i| i.on) {
                return Task::done(m);
            }
        }
        Action::Back => {
            if app.nexus.ask_open.is_some() && section == Section::Mods {
                return Task::done(Message::Nexus(crate::ui::nexus::Msg::OpenCancelled));
            }
            if picking {
                if let Some(h) = hub(app) {
                    h.pages.pop();
                    h.index = 0;
                }
            } else if let Some(c) = app.console.as_mut() {
                c.hub = None;
                c.focus = Focus::Tiles;
            }
        }
        _ => {}
    }
    Task::none()
}

/// Loads, changes and saves the user's load order rules.
fn edit_rules(h: &mut Hub, f: impl FnOnce(&mut hearth_mods::loot::UserRules)) {
    let Ok((dir, _)) = &h.mods_at else { return };
    let Ok(s) = ModStore::open(dir.clone()) else { return };
    let mut rules = s.user_rules();
    f(&mut rules);
    if let Err(e) = s.set_user_rules(&rules) {
        h.note = Some(Err(e.to_string()));
    }
}

/// Runs a mod operation off the UI thread, then reloads the list.
fn mods_job(app: &mut App, what: &str, job: impl FnOnce(&ModStore, &GameLayout) -> Result<String, hearth_mods::ModError> + Send + 'static) -> Task<Message> {
    let Some(h) = app.console.as_mut().and_then(|c| c.hub.as_mut()) else { return Task::none() };
    let Ok((dir, layout)) = h.mods_at.clone() else { return Task::none() };
    if h.busy.is_some() {
        return Task::none();
    }
    h.busy = Some(what.to_owned());
    h.note = None;
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || {
                let store = ModStore::open(dir).map_err(|e| e.to_string())?;
                job(&store, &layout).map_err(|e| e.to_string())
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()))
        },
        |r| hub_msg(HubMsg::ModsDone(r)),
    )
}

pub fn update(app: &mut App, m: HubMsg) -> Task<Message> {
    let appid = app.console.as_ref().and_then(|c| c.hub.as_ref()).and_then(|h| app.game(h.game_id)).and_then(crate::nexus_cli::steam_appid);
    let game_running = app.console.as_ref().and_then(|c| c.hub.as_ref()).is_some_and(|h| app.running.contains_key(&h.game_id));
    let Some(h) = app.console.as_mut().and_then(|c| c.hub.as_mut()) else { return Task::none() };
    let changes_game = matches!(m, HubMsg::ToggleMod(_) | HubMsg::MoveMod(..) | HubMsg::AllOff | HubMsg::AllOn | HubMsg::Profile(_) | HubMsg::SortPlugins | HubMsg::UpdateMasterlist | HubMsg::ApplySort | HubMsg::TogglePlugin(..) | HubMsg::NewGroup(..) | HubMsg::RemoveGroup(_) | HubMsg::Rule(..) | HubMsg::UndoSort | HubMsg::SetGroup(..));
    if changes_game && game_running {
        h.note = Some(Err("The game is running. Quit it before changing its mods.".into()));
        return Task::none();
    }
    match m {
        HubMsg::Click(i) => {
            h.index = i;
            return act(app, Action::Confirm);
        }
        HubMsg::Section(sec) => {
            h.section = sec;
            h.index = 0;
            h.pages.clear();
        }
        HubMsg::ToggleMod(id) => {
            return mods_job(app, "Applying mods…", move |s, l| {
                let on = !s.mods().iter().any(|m| m.id == id && m.enabled);
                s.set_enabled(&id, on)?;
                let n = s.deploy(l)?;
                Ok(format!("Mods applied: {n} files in the game"))
            });
        }
        HubMsg::MoveMod(id, later) => {
            return mods_job(app, "Reordering…", move |s, l| {
                s.reorder(&id, later)?;
                let n = if s.mods().iter().any(|m| m.enabled) { s.deploy(l)? } else { 0 };
                Ok(format!("Order changed ({n} files deployed)"))
            });
        }
        HubMsg::ShowArchives => {
            let dirs = crate::mods::download_dirs(&app.ctx.paths, h.game_id);
            h.pages.push(Page::Archives(dirs.iter().flat_map(|d| hearth_mods::archives_in(d)).collect()));
            h.index = 0;
        }
        HubMsg::InstallArchive(p) => {
            h.pages.pop();
            h.index = 0;
            let Ok((dir, layout)) = h.mods_at.clone() else { return Task::none() };
            if h.busy.is_some() {
                return Task::none();
            }
            h.busy = Some("Unpacking the mod…".into());
            h.note = None;
            let id = h.game_id;
            return crate::ui::fomod::unpack_task(id, dir, layout, p, None, None, crate::ui::fomod::Origin::Hub, false, game_running);
        }
        HubMsg::Push(page) => {
            h.pages.push(page);
            h.index = 0;
            return load_page(app);
        }
        HubMsg::NexusGame(r) => {
            h.nexus_game = Some(r);
            // A page opened before the lookup finished loads now.
            return load_page(app);
        }
        HubMsg::Search | HubMsg::More => {
            let more = matches!(m, HubMsg::More);
            if let Some(Page::Browse { offset, mods, loading, .. }) = h.pages.last_mut() {
                if more {
                    *offset += PAGE_SIZE;
                } else {
                    *offset = 0;
                    mods.clear();
                    h.index = 0;
                }
                *loading = true;
            }
            return load_page(app);
        }
        HubMsg::Mods(off, r) => {
            if let Some(Page::Browse { offset, total, mods, loading, .. }) = h.pages.last_mut()
                && *offset == off
            {
                *loading = false;
                match r {
                    Ok((list, t)) => {
                        mods.extend(list);
                        *total = t;
                    }
                    Err(e) => h.note = Some(Err(e)),
                }
            }
        }
        HubMsg::Files(mod_id, r) => {
            if let Some(Page::Files { info, files }) = h.pages.last_mut()
                && info.mod_id == mod_id
            {
                match r {
                    Ok(f) => *files = Some(f),
                    Err(e) => {
                        *files = Some(Vec::new());
                        h.note = Some(Err(e));
                    }
                }
            }
        }
        HubMsg::Collections(r) => {
            if let Some(Page::Collections(list)) = h.pages.last_mut() {
                match r {
                    Ok(l) => *list = Some(l),
                    Err(e) => {
                        *list = Some(Vec::new());
                        h.note = Some(Err(e));
                    }
                }
            }
        }
        HubMsg::OpenCollection(slug) => {
            h.pages.push(Page::Collection(None));
            h.index = 0;
            let Some(Ok((_, domain))) = h.nexus_game.clone() else { return Task::none() };
            let secrets = app.ctx.secrets.clone();
            return Task::perform(
                async move {
                    let c = crate::nexus::client(&secrets).map_err(|e| e.to_string())?;
                    c.collection(&domain, &slug, None).await.map_err(|e| e.to_string())
                },
                |r| hub_msg(HubMsg::CollectionLoaded(r)),
            );
        }
        HubMsg::CollectionLoaded(r) => {
            if let Some(Page::Collection(c)) = h.pages.last_mut() {
                match r {
                    Ok(x) => *c = Some(x),
                    Err(e) => h.note = Some(Err(e)),
                }
            }
        }
        HubMsg::InstallCollection => {
            let Some(Page::Collection(Some(c))) = h.pages.last() else { return Task::none() };
            let Some(Ok((_, domain))) = h.nexus_game.clone() else { return Task::none() };
            let c = c.clone();
            h.note = Some(Ok(format!("Collection {}: reading its install instructions…", c.slug)));
            let id = h.game_id;
            h.pages.clear();
            h.index = 0;
            return Task::done(Message::Nexus(crate::ui::nexus::Msg::InstallCollection(id, domain, c)));
        }
        HubMsg::Profile(name) => {
            return mods_job(app, "Switching profile…", move |s, l| {
                s.switch_profile(&name)?;
                let n = s.deploy(l)?;
                Ok(format!("Profile {name}: {n} files in the game"))
            });
        }
        HubMsg::NewProfile => {
            let n = h.mods_at.as_ref().ok().and_then(|(d, _)| ModStore::open(d.clone()).ok()).map_or(1, |s| s.profiles().profiles.len() + 1);
            return Task::done(Message::Console(Msg::OpenOsk(osk::For::NewProfile, format!("Profile {n}"))));
        }
        HubMsg::AllOff => {
            return mods_job(app, "Turning mods off…", |s, l| {
                let n = s.suspend_all()?;
                s.undeploy(l)?;
                Ok(format!("{n} mods off: vanilla game"))
            });
        }
        HubMsg::SortPlugins => {
            let Ok((dir, layout)) = h.mods_at.clone() else { return Task::none() };
            if h.busy.is_some() {
                return Task::none();
            }
            h.busy = Some("Sorting plugins (checking LOOT's masterlist)…".into());
            h.note = None;
            return Task::perform(crate::ui::mods::sort_task(app.ctx.paths.clone(), app.ctx.config.loot.clone(), appid, dir, layout, false, false), |r| hub_msg(HubMsg::Sorted(r)));
        }
        HubMsg::UndoSort => {
            return mods_job(app, "Putting back the order from before the sort…", |s, l| {
                Ok(if s.undo_sort(l)? { "Load order from before the last sort is back".into() } else { "Nothing to undo".into() })
            });
        }
        HubMsg::UpdateMasterlist => {
            let Ok((dir, layout)) = h.mods_at.clone() else { return Task::none() };
            if h.busy.is_some() {
                return Task::none();
            }
            h.busy = Some("Downloading LOOT's masterlist, then sorting…".into());
            h.note = None;
            return Task::perform(crate::ui::mods::sort_task(app.ctx.paths.clone(), app.ctx.config.loot.clone(), appid, dir, layout, false, true), |r| hub_msg(HubMsg::Sorted(r)));
        }
        HubMsg::Sorted(r) => {
            h.busy = None;
            match r {
                Ok(rep) => {
                    h.note = Some(if rep.cycle.is_some() { Err(crate::loot::summary(&rep, false)) } else { Ok(crate::loot::summary(&rep, false)) });
                    h.preview = rep.cycle.is_none() && rep.moved > 0;
                    h.report = Some(*rep);
                }
                Err(e) => h.note = Some(Err(e)),
            }
            if let Ok((dir, _)) = &h.mods_at
                && let Ok(s) = ModStore::open(dir.clone())
            {
                h.mods = s.mods();
            }
        }
        HubMsg::ApplySort => {
            let Some(order) = h.report.as_ref().map(|r| r.order.clone()) else { return Task::none() };
            h.preview = false;
            if let Some(r) = h.report.as_mut() {
                r.moved = 0;
            }
            h.index = 0;
            return mods_job(app, "Applying the sorted load order…", move |s, l| {
                s.apply_order(l, &order)?;
                Ok("Sorted load order applied".into())
            });
        }
        HubMsg::LoaderOn(on) => {
            let (Some(info), Some((appid, data, sh)), Ok((_, l))) = (h.loader.clone(), h.loader_ctx.clone(), h.mods_at.as_ref()) else { return Task::none() };
            let r = crate::loaders::set_on(&data, appid, info.loader, &l.game_dir, on);
            let mut note = match &r {
                Ok(()) if on => format!("Play now starts {}", info.loader.loader_exe),
                Ok(()) => format!("Play now starts the game without {}", info.loader.name),
                Err(e) => e.to_string(),
            };
            if r.is_ok() && on && info.hooked != crate::loaders::Hooked::Yes
                && let Some(Err(e)) = sh.as_deref().map(|h| crate::loaders::set_hook(h, &data, appid, true))
            {
                note.push_str(&format!(" (Steam launch options: {e}; Hearth tries again at Play)"));
            }
            h.note = Some(if r.is_ok() { Ok(note) } else { Err(note) });
            h.reread_loader();
        }
        HubMsg::Me3Install => {
            h.note = Some(Ok("Downloading me3 (see Downloads)…".into()));
            return crate::ui::downloads::me3_install(app);
        }
        HubMsg::Me3On(on) => {
            let Some((appid, data, sh)) = h.loader_ctx.clone() else { return Task::none() };
            let Some(game) = hearth_mods::me3::for_appid(appid) else { return Task::none() };
            let Ok((dir, l)) = h.mods_at.as_mut() else { return Task::none() };
            let r = (|| -> anyhow::Result<String> {
                crate::me3::set_on(&data, game, &l.game_dir, on)?;
                l.loader_reads_mods = on;
                ModStore::open(dir.clone())?.deploy(l)?;
                if !on {
                    return Ok("Play now starts the game without me3".into());
                }
                crate::me3::write_profile(&data, appid, dir)?;
                if let Some(Err(e)) = sh.as_deref().map(|hh| crate::loaders::set_hook(hh, &data, appid, true)) {
                    return Ok(format!("Play now starts me3 (Steam launch options: {e}; Hearth tries again at Play)"));
                }
                Ok("Play now starts me3 with your enabled mods".into())
            })();
            h.note = Some(r.map_err(|e| e.to_string()));
        }
        HubMsg::LoaderGet => {
            let Some(info) = h.loader.clone() else { return Task::none() };
            if app.nexus.account.is_none() {
                h.note = Some(Err(format!("{} is published on Nexus Mods: sign in to Nexus Mods first", info.loader.name)));
                return Task::none();
            }
            h.note = Some(Ok(format!("Finding the {} build for your game…", info.loader.name)));
            let secrets = app.ctx.secrets.clone();
            let gv = info.status.game_version.clone();
            return Task::perform(
                async move {
                    let c = crate::nexus::client(&secrets).map_err(|e| e.to_string())?;
                    crate::loaders::pick_download(&c, info.loader, gv).await
                },
                |r| hub_msg(HubMsg::LoaderPicked(r)),
            );
        }
        HubMsg::LoaderPicked(r) => match r {
            Ok((domain, mod_id, file_id, label)) => {
                h.note = Some(Ok(format!("{label}: downloading; Hearth installs and turns it on")));
                return Task::done(Message::Nexus(crate::ui::nexus::Msg::Download(h.game_id, domain, mod_id, file_id, label)));
            }
            Err(e) => h.note = Some(Err(e)),
        },
        HubMsg::CycleView => {
            h.lo_view = (h.lo_view + 1) % 3;
        }
        HubMsg::Copy(t, what) => {
            h.note = Some(Ok(what));
            return iced::clipboard::write(t);
        }
        HubMsg::DiscardSort => {
            h.preview = false;
            h.report = None;
            h.index = 0;
            h.note = Some(Ok("Sorted order discarded; nothing changed".into()));
        }
        HubMsg::TogglePlugin(name, on) => {
            let Ok((dir, layout)) = h.mods_at.clone() else { return Task::none() };
            let r = ModStore::open(dir).and_then(|s| s.set_plugin_active(&layout, &name, on));
            h.note = Some(r.map(|_| format!("{name} {}", if on { "on" } else { "off" })).map_err(|e| e.to_string()));
            return update(app, HubMsg::SortPlugins);
        }
        HubMsg::Type(p) => {
            let purpose = if matches!(p, Pending::GroupName) { osk::For::NewGroup } else { osk::For::Rule };
            // A source being changed starts from the current one.
            let start = match &p {
                Pending::Source => h.mods_at.as_ref().ok().and_then(|(_, l)| crate::loot::repo_for(appid, l)).and_then(|r| app.ctx.config.loot.masterlists.get(r).cloned()).unwrap_or_default(),
                _ => String::new(),
            };
            let h = app.console.as_mut().and_then(|c| c.hub.as_mut()).expect("hub is open");
            h.pending = Some(p);
            return Task::done(Message::Console(Msg::OpenOsk(purpose, start)));
        }
        HubMsg::OskText(t) => {
            use hearth_mods::loot::RuleEdit as E;
            let Some(p) = h.pending.take() else { return Task::none() };
            if t.trim().is_empty() {
                return Task::none();
            }
            return match p {
                Pending::Note(name, l) => update(app, HubMsg::Rule(name, E::AddMessage(l, t))),
                Pending::Tag(name) => update(app, HubMsg::Rule(name, E::AddTag(t))),
                Pending::File(name, RuleKind::Req) => update(app, HubMsg::Rule(name, E::AddReq(t))),
                Pending::File(name, _) => update(app, HubMsg::Rule(name, E::AddInc(t))),
                Pending::GroupName => {
                    h.pages.push(Page::PickGroupAfter(t));
                    h.index = 0;
                    Task::none()
                }
                Pending::Cleaning(name, crc, dirty) => {
                    let c = hearth_mods::loot::parse_cleaning(crc, &t);
                    update(app, HubMsg::Rule(name, if dirty { E::AddDirty(c) } else { E::AddClean(c) }))
                }
                Pending::Link(name) => match hearth_mods::loot::parse_location(&t) {
                    Some((l, n)) => update(app, HubMsg::Rule(name, E::AddUrl(l, n))),
                    None => {
                        h.note = Some(Err("A link starts with https:// or http://".into()));
                        Task::none()
                    }
                },
                Pending::GroupDescription(g) => {
                    edit_rules(h, |r| r.describe_group(&g, &t));
                    update(app, HubMsg::SortPlugins)
                }
                Pending::Source => update(app, HubMsg::SetSource(Some(t))),
            };
        }
        HubMsg::NewGroup(name, after) => {
            edit_rules(h, |r| r.set_group(&name, after.into_iter().collect()));
            while matches!(h.pages.last(), Some(Page::PickGroupAfter(_))) {
                h.pages.pop();
            }
            h.index = 0;
            return update(app, HubMsg::SortPlugins);
        }
        HubMsg::SetSource(src) => {
            let Some(repo) = h.mods_at.as_ref().ok().and_then(|(_, l)| crate::loot::repo_for(appid, l)) else { return Task::none() };
            match src.map(|x| x.trim().to_owned()).filter(|x| !x.is_empty()) {
                Some(x) if !(x.starts_with("https://") || x.starts_with("http://") || std::path::Path::new(&x).is_file()) => {
                    h.note = Some(Err(format!("{x}: not a web address (https://...) or an existing file")));
                    return Task::none();
                }
                Some(x) => {
                    app.ctx.config.loot.masterlists.insert(repo.into(), x);
                }
                None => {
                    app.ctx.config.loot.masterlists.remove(repo);
                }
            }
            let saved = app.ctx.save_config();
            let h = app.console.as_mut().and_then(|c| c.hub.as_mut()).expect("hub is open");
            if let Err(e) = saved {
                h.note = Some(Err(e.to_string()));
                return Task::none();
            }
            if matches!(h.pages.last(), Some(Page::Source)) {
                h.pages.pop();
            }
            h.index = 0;
            return update(app, HubMsg::UpdateMasterlist);
        }
        HubMsg::RemoveGroup(g) => {
            edit_rules(h, |r| r.remove_group(&g));
            h.index = 0;
            return update(app, HubMsg::SortPlugins);
        }
        HubMsg::SetGroup(..) | HubMsg::Rule(..) => {
            use hearth_mods::loot::RuleEdit as E;
            let (plugin, e) = match m {
                HubMsg::SetGroup(p, g) => (p, E::SetGroup(g)),
                HubMsg::Rule(p, e) => (p, e),
                _ => return Task::none(),
            };
            edit_rules(h, |r| r.edit(&plugin, e));
            // Back to the plugin page, then sort (preview) with the change.
            while matches!(h.pages.last(), Some(Page::PickGroup(_) | Page::PickPlugin(..) | Page::PickLevel(_))) {
                h.pages.pop();
            }
            h.index = 0;
            return update(app, HubMsg::SortPlugins);
        }
        HubMsg::AllOn => {
            return mods_job(app, "Turning mods back on…", |s, l| {
                let n = s.resume_all()?;
                let f = s.deploy(l)?;
                Ok(format!("{n} mods back on ({f} files)"))
            });
        }
        HubMsg::SetQuery(q) => {
            if let Some(Page::Browse { query, .. }) = h.pages.last_mut() {
                *query = q;
            }
            return update(app, HubMsg::Search);
        }
        HubMsg::ModsDone(r) => {
            h.busy = None;
            h.note = Some(r);
            h.reread_loader();
            if let Ok((dir, _)) = &h.mods_at
                && let Ok(s) = ModStore::open(dir.clone())
            {
                h.mods = s.mods();
            }
        }
        HubMsg::Verb(v) => {
            use crate::ui::tricks::Msg as T;
            let a = crate::ui::tricks::update(app, T::Toggle(v, true));
            let b = crate::ui::tricks::update(app, T::Install);
            return Task::batch([a, b]);
        }
        HubMsg::SetRunner(id) => {
            let game = h.game_id;
            h.runner = id;
            let mut cfg = app.ctx.db.launch_config(game).unwrap_or_default();
            cfg.runner_id = id;
            let r = app.ctx.db.save_launch_config(game, &cfg);
            let h = app.console.as_mut().and_then(|c| c.hub.as_mut()).expect("hub is open");
            h.note = Some(match r {
                Ok(()) if h.steam => Ok("Saved. Used when Hearth starts the game itself; through Steam, Steam's own choice applies.".into()),
                Ok(()) => Ok("Saved for this game.".into()),
                Err(e) => Err(e.to_string()),
            });
            // Wine tools follow the runner.
            return crate::ui::tricks::open(app, game);
        }
        HubMsg::Candidates(c) => h.candidates = c,
        HubMsg::InstallRunner(name) => {
            if h.busy.is_some() {
                return Task::none();
            }
            let Some(c) = h.candidates.iter().find(|c| c.dir_name() == name).cloned() else { return Task::none() };
            h.busy = Some(format!("Downloading {name}…"));
            h.note = None;
            let dir = app.ctx.paths.data_dir.join("runners");
            let stream = iced::stream::channel(16, async move |mut out: iced::futures::channel::mpsc::Sender<Message>| {
                use iced::futures::SinkExt;
                let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
                let mut last = 0u64;
                let mut progress = move |done: u64, total: Option<u64>| {
                    let pct = total.map_or(0, |t| done * 100 / t.max(1));
                    if pct != last {
                        last = pct;
                        let _ = tx.send(format!("Downloading {name}: {pct}%"));
                    }
                };
                let work = crate::runners_cli::fetch_and_unpack(&dir, &c, &mut progress);
                tokio::pin!(work);
                let r = loop {
                    tokio::select! {
                        Some(l) = rx.recv() => { let _ = out.send(hub_msg(HubMsg::RunnerProgress(l))).await; }
                        r = &mut work => break r,
                    }
                };
                let _ = out.send(hub_msg(HubMsg::RunnerDone(r))).await;
            });
            return Task::run(stream, |m| m);
        }
        HubMsg::RunnerProgress(l) => {
            // Unpacking starts after the download's 100 %.
            h.busy = Some(if l.ends_with("100%") { "Unpacking (checking it is a FreeBSD build)…".into() } else { l });
        }
        HubMsg::RunnerDone(r) => {
            h.busy = None;
            match r {
                Ok(rec) => {
                    let name = rec.name.clone();
                    let saved = app.ctx.db.upsert_runners(std::slice::from_ref(&rec));
                    let runners = app.ctx.db.runners().unwrap_or_default();
                    let h = app.console.as_mut().and_then(|c| c.hub.as_mut()).expect("hub is open");
                    h.runners = runners;
                    h.note = Some(saved.map(|_| format!("{name} installed. Choose it above to use it.")).map_err(|e| e.to_string()));
                }
                Err(e) => h.note = Some(Err(e)),
            }
        }
    }
    Task::none()
}

pub(super) fn view<'a>(app: &'a App, look: Look, c: &'a Console, h: &'a Hub, back: iced::widget::Stack<'a, Message>) -> Element<'a, Message> {
    let title = app.game(h.game_id).map(|g| g.title.as_str()).unwrap_or("Game");
    let mut sections = column![].spacing(10).width(220);
    for s in SECTIONS {
        sections = sections.push(pill(look, s.label(), s == h.section, Some(hub_msg(HubMsg::Section(s)))));
    }
    let list = items(app, h);
    let index = h.index.min(list.len().saturating_sub(1));
    // A window of rows around the focus.
    const ROWS: usize = 9;
    let start = index.saturating_sub(ROWS / 2).min(list.len().saturating_sub(ROWS));
    let mut rows = column![].spacing(6);
    for (i, it) in list.iter().enumerate().skip(start).take(ROWS) {
        let focused = i == index;
        let label = text(it.label.clone()).size(look.sz(20.0)).color(if focused { look.button_text_focused } else if it.on.is_some() { look.text } else { look.text_dim });
        let detail = text(it.detail.clone()).size(look.sz(13.0)).color(if focused { look.button_text_focused } else { look.text_dim });
        // Mouse/touch: a click focuses the row and does what A does.
        let row_el = button(column![label, detail].spacing(2)).padding([8, 16]).width(Length::Fill).on_press(hub_msg(HubMsg::Click(i))).style(move |_, status| {
            let hover = matches!(status, button::Status::Hovered);
            button::Style {
                background: Some(Background::Color(if focused {
                    look.button_focused
                } else if hover {
                    Color { a: (look.button.a * 2.0).min(1.0), ..look.button }
                } else {
                    look.button
                })),
                border: Border { radius: 12.0.into(), ..Border::default() },
                text_color: look.text,
                ..button::Style::default()
            }
        });
        rows = rows.push(row_el);
    }
    let panel = container(rows).width(Length::Fill).padding(16).style(panel_style(look, 1.0));
    let mut body = column![].spacing(10);
    if app.theme.theme.console.show_top_bar {
        body = body.push(top_bar(app, look, c));
    }
    body = body.push(container(text(format!("Manage: {title}")).size(look.sz(30.0))).padding([0, 40]));
    body = body.push(container(row![sections, panel].spacing(24)).padding([10, 40]));
    body = body.push(space::vertical().height(Length::Fill));
    // Status: our own job, else the Wine tools job and its newest output.
    let mut status = column![].spacing(4);
    if let Some(b) = &h.busy {
        status = status.push(text(b.clone()).size(look.sz(18.0)).color(look.accent));
    }
    if h.section == Section::Mods
        && let Some(e) = &app.nexus.error
    {
        status = status.push(text(e.clone()).size(look.sz(16.0)).color(col(app.theme.theme.colors.error)));
    }
    if h.section == Section::Mods
        && let Some(n) = &app.nexus.note
    {
        status = status.push(text(n.clone()).size(look.sz(14.0)).color(look.text_dim));
    }
    match &h.note {
        Some(Ok(m)) => status = status.push(text(m.clone()).size(look.sz(16.0))),
        Some(Err(m)) => status = status.push(text(m.clone()).size(look.sz(16.0)).color(col(app.theme.theme.colors.error))),
        None => {}
    }
    if h.section == Section::Wine
        && let Some(t) = app.tricks.as_ref().filter(|t| t.game_id == h.game_id)
    {
        let (running, result, output) = t.status();
        if let Some(r) = running {
            status = status.push(text(format!("Running {r}…")).size(look.sz(18.0)).color(look.accent));
        }
        match result {
            Some(Ok(m)) => status = status.push(text(m.clone()).size(look.sz(16.0))),
            Some(Err(m)) => status = status.push(text(m.clone()).size(look.sz(16.0)).color(col(app.theme.theme.colors.error))),
            None => {}
        }
        for l in output.iter().rev().take(3).rev() {
            status = status.push(text(l.clone()).size(look.sz(12.0)).font(iced::Font::MONOSPACE).color(look.text_dim));
        }
    }
    body = body.push(container(status).padding([0, 40]));
    if app.theme.theme.console.show_hints {
        let hint = match c.last_input {
            None => "↑↓ choose   ←→ section   Enter select   PgUp/PgDn move mod   Esc back",
            Some(PadKind::PlayStation) => "✕ select   ◀▶ section   L1/R1 move mod   ○ back",
            Some(_) => "A select   ◀▶ section   LB/RB move mod   B back",
        };
        body = body.push(container(text(hint).size(look.sz(14.0)).color(look.text_dim)).padding([24, 40]));
    }
    let mut screen = stack![back, body].width(Length::Fill).height(Length::Fill);
    if let Some(o) = &c.osk {
        screen = screen.push(osk_view(look, o, c.last_input));
    }
    if matches!(c.focus, Focus::Menu(_)) {
        screen = screen.push(quick_menu(app, look, c));
    }
    container(screen).style(move |_| container::Style { text_color: Some(look.text), ..container::Style::default() }).into()
}
