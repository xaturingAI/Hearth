//! Desktop Mods page for one game: the installed mods (on/off, priority,
//! remove), profiles, all off / back on, install from a file, and Nexus
//! Mods (search, files, collections) without leaving Hearth. Console mode
//! has the same features in Manage → Mods (`console_hub.rs`).

use super::{App, Message, Page, Pick};
use hearth_mods::{GameLayout, Mod, ModStore, Profiles};
use hearth_nexus::api::{Collection, CollectionSummary, FileInfo, ModInfo};
use iced::widget::{button, checkbox, column, container, pick_list, row, rule, scrollable, space, text, text_input};
use iced::{Alignment, Element, Length, Task};
use std::path::PathBuf;

const PAGE_SIZE: u64 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Installed,
    LoadOrder,
    Nexus,
    Collections,
}

pub struct ModsPage {
    pub game_id: i64,
    at: Result<(PathBuf, GameLayout), String>,
    mods: Vec<Mod>,
    profiles: Option<Profiles>,
    new_profile: String,
    busy: Option<String>,
    note: Option<Result<String, String>>,
    tab: Tab,
    nexus_game: Option<Result<(u64, String), String>>,
    query: String,
    results: Vec<ModInfo>,
    total: u64,
    offset: u64,
    searching: bool,
    files: Option<(ModInfo, Option<Vec<FileInfo>>)>,
    collections: Option<Vec<CollectionSummary>>,
    collection: Option<Option<Collection>>,
    /// Last sort (load order, groups, messages).
    report: Option<hearth_mods::loot::Report>,
    /// The report is a sort that is not applied yet (Apply / Discard).
    preview: bool,
    rules: hearth_mods::loot::UserRules,
    filter: String,
    /// Plugin whose rule editor is open.
    editing: Option<String>,
    rule_text: String,
    rule_level: hearth_mods::loot::masterlist::Level,
    groups_open: bool,
    new_group: String,
    new_group_after: Option<String>,
    group_desc: String,
    /// Masterlist source being typed (web address or file).
    source_input: String,
    source_open: bool,
    /// Re-check the load order after the running job.
    resort: bool,
    /// Earlier load orders kept for undo.
    history: usize,
    /// LOOT's filter options for the plugin list.
    filters_open: bool,
    hide: Hide,
    /// Only plugins that share records/assets with this one.
    conflicts: Option<String>,
    /// "Clear all my rules" was pressed once; the next press clears.
    confirm_clear: bool,
    /// The game's script extender (SKSE64, F4SE...), when Hearth knows one.
    loader: Option<crate::loaders::Info>,
    /// The official page's current build: (build, game version).
    loader_latest: Option<Result<(String, String), String>>,
    /// (appid, Hearth's data folder, Steam home) for re-reading `loader`.
    loader_ctx: Option<(u32, PathBuf, Option<PathBuf>)>,
}

impl ModsPage {
    /// A line for the player from elsewhere (a finished download).
    pub fn set_note(&mut self, n: Result<String, String>) {
        self.note = Some(n);
    }
}

/// The game's appid for loaders (Steam games, or a Bethesda game found
/// by its exe).
fn loader_appid(app: &App, p: &ModsPage) -> Option<u32> {
    app.game(p.game_id).and_then(crate::nexus_cli::steam_appid).or_else(|| p.at.as_ref().ok().and_then(|(_, l)| l.appid))
}

/// Turns the game's script extender on/off for Play (and puts Hearth's
/// hook into Steam's launch options when Steam is closed).
fn loader_on(app: &mut App, on: bool) -> Task<Message> {
    let Some(mut p) = app.mods.take() else { return Task::none() };
    if let (Some(appid), Some(info), Ok((_, l))) = (loader_appid(app, &p), p.loader.clone(), p.at.as_ref()) {
        let data = app.ctx.paths.data_dir.clone();
        let r = crate::loaders::set_on(&data, appid, info.loader, &l.game_dir, on);
        let mut note = match &r {
            Ok(()) if on => format!("Play now starts {} (through Steam).", info.loader.loader_exe),
            Ok(()) => format!("Play now starts the game without {}.", info.loader.name),
            Err(e) => e.to_string(),
        };
        if r.is_ok() && on && info.hooked != crate::loaders::Hooked::Yes {
            let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
            match hearth_steam::local::find_steam_home(&home, app.ctx.config.steam.home.as_deref()).map(|h| crate::loaders::set_hook(&h, &data, appid, true)) {
                Some(Ok(())) => note.push_str(" Hearth's hook was added to the game's Steam launch options."),
                Some(Err(e)) => note.push_str(&format!(" Steam launch options: {e} (Hearth tries again at Play).")),
                None => {}
            }
        }
        p.note = Some(if r.is_ok() { Ok(note) } else { Err(note) });
        refresh_loader(app, &mut p);
    }
    app.mods = Some(p);
    Task::none()
}

/// Turns me3 on/off for the game: the hook, where mods go (me3's profile
/// or the game folder), and Steam's launch options.
fn me3_on(app: &mut App, on: bool) -> Task<Message> {
    let Some(mut p) = app.mods.take() else { return Task::none() };
    let data = app.ctx.paths.data_dir.clone();
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let steam_home = hearth_steam::local::find_steam_home(&home, app.ctx.config.steam.home.as_deref());
    if let (Some(appid), Ok((dir, l))) = (loader_appid(app, &p), p.at.as_mut())
        && let Some(game) = hearth_mods::me3::for_appid(appid)
    {
        let r = (|| -> anyhow::Result<String> {
            crate::me3::set_on(&data, game, &l.game_dir, on)?;
            l.loader_reads_mods = on;
            let store = ModStore::open(dir.clone())?;
            let n = store.deploy(l)?;
            if !on {
                return Ok(format!("Play now starts the game without me3; {n} mod files are in the game folder again."));
            }
            crate::me3::write_profile(&data, appid, dir)?;
            let hook = match steam_home.as_deref().map(|h| crate::loaders::set_hook(h, &data, appid, true)) {
                Some(Ok(())) => " Hearth's hook is in the game's Steam launch options.".to_owned(),
                Some(Err(e)) => format!(" Steam launch options: {e} (Hearth tries again at Play)."),
                None => String::new(),
            };
            Ok(format!("Play now starts me3 with your enabled mods (it keeps the game off the official servers).{hook}"))
        })();
        p.note = Some(r.map_err(|e| e.to_string()));
    }
    app.mods = Some(p);
    Task::none()
}

/// me3 (FromSoftware games): installed or not, on/off for Play.
fn me3_box<'a>(data: &'a std::path::Path, appid: u32, busy: bool) -> Element<'a, Message> {
    let installed = crate::me3::installed(data);
    let on = crate::me3::is_on(data, appid);
    let line = match &installed {
        Some((tag, _)) => format!("me3 {tag} is installed. With it on, Play starts me3, which loads your enabled mods from Hearth (nothing is copied into the game) and keeps the game off the official servers."),
        None => "me3 loads mods into FromSoftware games without changing the game's files. Hearth downloads its official release (MIT/Apache-2.0) and writes its profile from your mod list.".to_owned(),
    };
    let mut r = row![text("me3 (mod loader)").size(15).width(Length::Fill)].spacing(12).align_y(Alignment::Center);
    if installed.is_some() {
        r = r.push(checkbox(on).label("Play starts me3").text_size(13).on_toggle_maybe((!busy).then_some(|v| m(Msg::Me3On(v)))));
    }
    r = r.push(button(text(if installed.is_some() { "Update me3" } else { "Download and install me3" }).size(12)).style(if installed.is_some() { button::secondary } else { button::primary }).on_press_maybe((!busy).then(|| m(Msg::Me3Install))));
    container(column![r, text(line).size(12)].spacing(4)).padding(10).style(container::rounded_box).into()
}

fn refresh_loader(app: &App, p: &mut ModsPage) {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let steam_home = hearth_steam::local::find_steam_home(&home, app.ctx.config.steam.home.as_deref());
    p.loader_ctx = loader_appid(app, p).map(|a| (a, app.ctx.paths.data_dir.clone(), steam_home));
    reread_loader(p);
}

fn reread_loader(p: &mut ModsPage) {
    p.loader = match (&p.loader_ctx, p.at.as_ref()) {
        (Some((appid, data, sh)), Ok((_, l))) => crate::loaders::info(sh.as_deref(), data, *appid, &l.game_dir),
        _ => None,
    };
}

/// What the plugin list hides (LOOT's filters).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Hide {
    pub inactive: bool,
    pub messageless: bool,
    pub versions: bool,
    pub crcs: bool,
    pub tags: bool,
    pub notes: bool,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Tab(Tab),
    Toggle(String, bool),
    Move(String, bool),
    Remove(String),
    Profile(String),
    NewProfileName(String),
    CreateProfile,
    DeleteProfile,
    AllOff,
    AllOn,
    SortPlugins,
    /// Download the masterlist now, then sort.
    UpdateMasterlist,
    Sorted(Result<Box<hearth_mods::loot::Report>, String>),
    ApplySort,
    DiscardSort,
    CopyLoadOrder,
    /// Your own rule for a plugin: group (None = masterlist's).
    SetGroup(String, Option<String>),
    Rule(String, hearth_mods::loot::RuleEdit),
    EditRules(Option<String>),
    RuleText(String),
    RuleLevel(hearth_mods::loot::masterlist::Level),
    TogglePlugin(String, bool),
    Filter(String),
    ToggleFilters,
    SetHide(Hide),
    /// Show only plugins that conflict with this one (None = all).
    ConflictsWith(Option<String>),
    /// Copy the whole report (LOOT "Copy content").
    CopyReport,
    /// Copy one plugin's metadata as LOOT YAML.
    CopyMetadata(String),
    /// Clear the user's rules for every plugin (asks once).
    ClearAllRules,
    /// Play starts the script extender (true) or the game (false).
    LoaderOn(bool),
    /// Read the extender's official page for its current build.
    LoaderCheck,
    LoaderChecked(Result<(String, String), String>),
    /// Download and install the build for this game (Nexus).
    LoaderGet,
    /// Download and install the latest me3 (GitHub release).
    Me3Install,
    /// Play starts me3 with the enabled mods (true) or the game.
    Me3On(bool),
    /// What to download: (domain, mod id, file id, label).
    LoaderPicked(Result<(String, u64, u64, String), String>),
    ToggleGroups,
    NewGroupName(String),
    NewGroupAfter(String),
    AddGroup,
    RemoveGroup(String),
    GroupDesc(String),
    DescribeGroup(String),
    ToggleSource,
    SourceInput(String),
    /// Save the typed masterlist source (None = back to LOOT's).
    SaveSource(Option<String>),
    UndoSort,
    /// Open a Nexus mod (from a masterlist link) on the Nexus tab.
    NexusMod(u64, String),
    InstallFile,
    Done(Result<String, String>),
    NexusGame(Result<(u64, String), String>),
    Query(String),
    Search,
    More,
    Results(u64, Result<(Vec<ModInfo>, u64), String>),
    OpenMod(ModInfo),
    CloseMod,
    Files(u64, Result<Vec<FileInfo>, String>),
    Download(u64, String),
    Collections(Result<Vec<CollectionSummary>, String>),
    OpenCollection(String),
    CollectionLoaded(Result<Collection, String>),
    CloseCollection,
    InstallCollection,
}

fn m(x: Msg) -> Message {
    Message::Mods(x)
}

pub fn open(app: &mut App, id: i64) -> Task<Message> {
    let Some(g) = app.game(id).cloned() else { return Task::none() };
    let at = crate::mods::for_game(&mut app.ctx.db, &app.ctx.paths, &app.ctx.config, &g).map(|(s, l)| (s.dir, l)).map_err(|e| e.to_string());
    let mut page = ModsPage {
        game_id: id,
        at,
        mods: Vec::new(),
        profiles: None,
        new_profile: String::new(),
        busy: None,
        note: None,
        tab: Tab::Installed,
        nexus_game: None,
        query: String::new(),
        results: Vec::new(),
        total: 0,
        offset: 0,
        searching: false,
        files: None,
        collections: None,
        collection: None,
        report: None,
        preview: false,
        rules: Default::default(),
        filter: String::new(),
        editing: None,
        rule_text: String::new(),
        rule_level: hearth_mods::loot::masterlist::Level::Say,
        groups_open: false,
        new_group: String::new(),
        new_group_after: None,
        group_desc: String::new(),
        source_input: String::new(),
        source_open: false,
        resort: false,
        history: 0,
        filters_open: false,
        hide: Hide::default(),
        conflicts: None,
        confirm_clear: false,
        loader: None,
        loader_latest: None,
        loader_ctx: None,
    };
    reload(&mut page);
    refresh_loader(app, &mut page);
    app.mods = Some(page);
    let (paths, secrets, title) = (app.ctx.paths.clone(), app.ctx.secrets.clone(), g.title.clone());
    let appid = crate::nexus_cli::steam_appid(&g);
    Task::perform(
        async move {
            let c = crate::nexus::client(&secrets).map_err(|e| e.to_string())?;
            crate::nexus::game_for(&paths, &c, id, &title, appid).await
        },
        |r| m(Msg::NexusGame(r)),
    )
}

fn reload(p: &mut ModsPage) {
    if let Ok((dir, _)) = &p.at
        && let Ok(s) = ModStore::open(dir.clone())
    {
        p.mods = s.mods();
        p.profiles = Some(s.profiles());
        p.rules = s.user_rules();
        p.history = s.sort_history().len();
    }
}

/// Saves the page's rules and sorts again with them.
fn save_rules_and_sort(app: &mut App) -> Task<Message> {
    let Some(p) = app.mods.as_mut() else { return Task::none() };
    if let Ok((dir, _)) = &p.at
        && let Ok(s) = ModStore::open(dir.clone())
        && let Err(e) = s.set_user_rules(&p.rules)
    {
        p.note = Some(Err(e.to_string()));
        return Task::none();
    }
    update(app, Msg::SortPlugins)
}

/// Fetches (or reuses) LOOT's masterlist for the game, then sorts on a
/// worker thread. Shared with console mode.
#[allow(clippy::too_many_arguments)]
pub async fn sort_task(paths: hearth_core::Paths, sources: hearth_core::config::LootConfig, appid: Option<u32>, dir: PathBuf, layout: GameLayout, apply: bool, force: bool) -> Result<Box<hearth_mods::loot::Report>, String> {
    let repo = crate::loot::repo_for(appid, &layout);
    let files = match repo {
        Some(repo) => Some(crate::loot::files(&paths, repo, force, &sources).await?),
        None => None,
    };
    tokio::task::spawn_blocking(move || {
        let meta = match &files {
            Some((ml, pre, _)) => Some(crate::loot::parse(ml, pre)?),
            None => None,
        };
        let store = ModStore::open(dir).map_err(|e| e.to_string())?;
        let mut r = store.sort_plugins_with(&layout, meta.as_ref(), apply).map_err(|e| e.to_string())?;
        r.masterlist = match (repo, &files) {
            (Some(repo), Some((ml, _, _))) => Some(crate::loot::status(repo, ml, &sources)),
            _ => Some("No LOOT masterlist for this game: plugin data and your rules only".into()),
        };
        if let Some((_, _, Some(note))) = files {
            // A failed download is a warning, and the masterlist line says so too.
            if let Some(m) = r.masterlist.as_mut() {
                m.push_str(" · update failed, saved copy used");
            }
            r.notes.insert(0, hearth_mods::loot::Note { plugin: None, level: hearth_mods::loot::masterlist::Level::Warn, text: note });
        }
        Ok(Box::new(r))
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()))
}

/// Reloads the list after a download or chooser installed something.
pub fn mods_changed(app: &mut App) {
    if let Some(p) = app.mods.as_mut() {
        reload(p);
    }
}

/// A mod operation off the UI thread; the result lands in `Msg::Done`.
fn job(app: &mut App, what: &str, f: impl FnOnce(&ModStore, &GameLayout) -> Result<String, hearth_mods::ModError> + Send + 'static) -> Task<Message> {
    let running = app.mods.as_ref().is_some_and(|p| app.running.contains_key(&p.game_id));
    let Some(p) = app.mods.as_mut() else { return Task::none() };
    let Ok((dir, layout)) = p.at.clone() else { return Task::none() };
    if p.busy.is_some() {
        return Task::none();
    }
    if running {
        p.note = Some(Err("The game is running. Quit it before changing its mods.".into()));
        return Task::none();
    }
    p.busy = Some(what.to_owned());
    p.note = None;
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || {
                let s = ModStore::open(dir).map_err(|e| e.to_string())?;
                f(&s, &layout).map_err(|e| e.to_string())
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()))
        },
        |r| m(Msg::Done(r)),
    )
}

fn client_task<T, F, Fut>(app: &App, f: F, to: impl Fn(Result<T, String>) -> Message + Send + 'static) -> Task<Message>
where
    T: Send + 'static,
    F: FnOnce(hearth_nexus::Client) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<T, hearth_nexus::api::NexusError>> + Send + 'static,
{
    let secrets = app.ctx.secrets.clone();
    Task::perform(
        async move {
            let c = crate::nexus::client(&secrets).map_err(|e| e.to_string())?;
            f(c).await.map_err(|e| e.to_string())
        },
        to,
    )
}

pub fn update(app: &mut App, msg: Msg) -> Task<Message> {
    let appid = app.mods.as_ref().and_then(|p| app.game(p.game_id)).and_then(crate::nexus_cli::steam_appid);
    if let Msg::LoaderOn(on) = msg {
        return loader_on(app, on);
    }
    if let Msg::Me3On(on) = msg {
        return me3_on(app, on);
    }
    let Some(p) = app.mods.as_mut() else { return Task::none() };
    let domain = p.nexus_game.as_ref().and_then(|r| r.as_ref().ok()).cloned();
    match msg {
        Msg::Tab(t) => {
            p.tab = t;
            if t == Tab::Nexus && p.results.is_empty() && !p.searching && domain.is_some() {
                return update(app, Msg::Search);
            }
            if t == Tab::Collections && p.collections.is_none()
                && let Some((_, d)) = domain
            {
                p.collections = Some(Vec::new());
                return client_task(app, async move |c| c.search_collections(&d, 30).await, |r| m(Msg::Collections(r)));
            }
        }
        Msg::Toggle(id, on) => {
            return job(app, "Applying mods…", move |s, l| {
                s.set_enabled(&id, on)?;
                let n = s.deploy(l)?;
                Ok(format!("Mods applied: {n} files in the game"))
            });
        }
        Msg::Move(id, later) => {
            return job(app, "Reordering…", move |s, l| {
                s.reorder(&id, later)?;
                let n = if s.mods().iter().any(|m| m.enabled) { s.deploy(l)? } else { 0 };
                Ok(format!("Order changed ({n} files deployed)"))
            });
        }
        Msg::Remove(id) => {
            return job(app, "Removing…", move |s, l| {
                let name = s.mods().into_iter().find(|m| m.id == id).map(|m| m.name).unwrap_or_default();
                s.undeploy(l)?;
                s.remove(&id)?;
                if s.mods().iter().any(|m| m.enabled) {
                    s.deploy(l)?;
                }
                Ok(format!("{name} removed"))
            });
        }
        Msg::Profile(name) => {
            return job(app, "Switching profile…", move |s, l| {
                s.switch_profile(&name)?;
                let n = s.deploy(l)?;
                Ok(format!("Profile {name}: {n} files in the game"))
            });
        }
        Msg::NewProfileName(n) => p.new_profile = n,
        Msg::CreateProfile => {
            let name = std::mem::take(&mut p.new_profile);
            if name.trim().is_empty() {
                return Task::none();
            }
            return update(app, Msg::Profile(name.trim().to_owned()));
        }
        Msg::DeleteProfile => {
            // Deletes the active profile: switch to Default first.
            let Some(active) = p.profiles.as_ref().map(|x| x.active.clone()) else { return Task::none() };
            if active == hearth_mods::DEFAULT_PROFILE {
                p.note = Some(Err("The Default profile stays.".into()));
                return Task::none();
            }
            return job(app, "Deleting profile…", move |s, l| {
                s.switch_profile(hearth_mods::DEFAULT_PROFILE)?;
                s.delete_profile(&active)?;
                s.deploy(l)?;
                Ok(format!("Profile {active} deleted; back to {}", hearth_mods::DEFAULT_PROFILE))
            });
        }
        Msg::AllOff => {
            return job(app, "Turning mods off…", |s, l| {
                let n = s.suspend_all()?;
                s.undeploy(l)?;
                Ok(format!("{n} mods off: vanilla game"))
            });
        }
        Msg::AllOn => {
            return job(app, "Turning mods back on…", |s, l| {
                let n = s.resume_all()?;
                let f = s.deploy(l)?;
                Ok(format!("{n} mods back on ({f} files)"))
            });
        }
        Msg::SortPlugins | Msg::UpdateMasterlist => {
            let force = matches!(msg, Msg::UpdateMasterlist);
            let running = app.running.contains_key(&p.game_id);
            if p.busy.is_some() {
                return Task::none();
            }
            if running {
                p.note = Some(Err("The game is running. Quit it before sorting.".into()));
                return Task::none();
            }
            let Ok((dir, layout)) = p.at.clone() else { return Task::none() };
            p.busy = Some(if force { "Downloading LOOT's masterlist, then sorting…" } else { "Sorting plugins (checking LOOT's masterlist)…" }.into());
            p.note = None;
            return Task::perform(sort_task(app.ctx.paths.clone(), app.ctx.config.loot.clone(), appid, dir, layout, false, force), |r| m(Msg::Sorted(r)));
        }
        Msg::Sorted(r) => {
            p.busy = None;
            match r {
                Ok(rep) => {
                    p.note = Some(if rep.cycle.is_some() { Err(crate::loot::summary(&rep, false)) } else { Ok(crate::loot::summary(&rep, false)) });
                    p.preview = rep.cycle.is_none() && rep.moved > 0;
                    p.report = Some(*rep);
                    p.tab = Tab::LoadOrder;
                }
                Err(e) => p.note = Some(Err(e)),
            }
            reload(p);
        }
        Msg::ApplySort => {
            let Some(order) = p.report.as_ref().map(|r| r.order.clone()) else { return Task::none() };
            p.preview = false;
            if let Some(r) = p.report.as_mut() {
                r.moved = 0;
            }
            return job(app, "Applying the sorted load order…", move |s, l| {
                s.apply_order(l, &order)?;
                Ok("Sorted load order applied (\"Undo last sort\" puts the old one back)".into())
            });
        }
        Msg::CopyLoadOrder => {
            let Some(r) = &p.report else { return Task::none() };
            p.note = Some(Ok("Load order copied (paste it when asking for help)".into()));
            return iced::clipboard::write(hearth_mods::loot::load_order_text(r));
        }
        Msg::DiscardSort => {
            p.preview = false;
            p.report = None;
            p.note = Some(Ok("Sorted order discarded; nothing changed".into()));
        }
        Msg::Rule(plugin, e) => {
            p.rules.edit(&plugin, e);
            p.rule_text.clear();
            return save_rules_and_sort(app);
        }
        Msg::EditRules(x) => {
            p.editing = x;
            p.rule_text.clear();
        }
        Msg::RuleText(t) => p.rule_text = t,
        Msg::RuleLevel(l) => p.rule_level = l,
        Msg::TogglePlugin(name, on) => {
            p.resort = true;
            return job(app, "Changing which plugins are on…", move |s, l| {
                s.set_plugin_active(l, &name, on)?;
                Ok(format!("{name} {}", if on { "on" } else { "off" }))
            });
        }
        Msg::Filter(f) => p.filter = f,
        Msg::LoaderOn(_) | Msg::Me3On(_) => {}
        Msg::Me3Install => {
            p.note = Some(Ok("Downloading me3 from its GitHub release (see Downloads)…".into()));
            return super::downloads::me3_install(app);
        }
        Msg::LoaderCheck => {
            let Some(info) = p.loader.clone() else { return Task::none() };
            p.loader_latest = None;
            return Task::perform(async move { crate::loaders::latest(info.loader).await.map_err(|e| e.to_string()) }, |r| m(Msg::LoaderChecked(r)));
        }
        Msg::LoaderChecked(r) => p.loader_latest = Some(r),
        Msg::LoaderGet => {
            let Some(info) = p.loader.clone() else { return Task::none() };
            if app.nexus.account.is_none() {
                p.note = Some(Err(format!("{} is published on Nexus Mods: sign in to Nexus Mods first (Accounts page).", info.loader.name)));
                return Task::none();
            }
            p.note = Some(Ok(format!("Finding the {} build for your game…", info.loader.name)));
            let gv = info.status.game_version.clone();
            return client_task(app, async move |c| crate::loaders::pick_download(&c, info.loader, gv).await.map_err(hearth_nexus::api::NexusError::Io), |r| m(Msg::LoaderPicked(r)));
        }
        Msg::LoaderPicked(r) => match r {
            Ok((domain, mod_id, file_id, label)) => {
                p.note = Some(Ok(format!("{label}: downloading from Nexus Mods; Hearth installs it next to the game's exe and turns it on")));
                return Task::done(Message::Nexus(super::nexus::Msg::Download(p.game_id, domain, mod_id, file_id, label)));
            }
            Err(e) => p.note = Some(Err(e)),
        },
        Msg::ToggleFilters => p.filters_open = !p.filters_open,
        Msg::SetHide(h) => p.hide = h,
        Msg::ConflictsWith(c) => p.conflicts = c,
        Msg::CopyReport => {
            let Some(r) = &p.report else { return Task::none() };
            p.note = Some(Ok("Report copied (load order, messages and plugin details)".into()));
            return iced::clipboard::write(hearth_mods::loot::report_text(r));
        }
        Msg::CopyMetadata(plugin) => {
            let Some(y) = p.report.as_ref().and_then(|r| r.metadata.get(&plugin)).cloned() else { return Task::none() };
            p.note = Some(Ok(format!("Metadata of {plugin} copied (LOOT masterlist format)")));
            return iced::clipboard::write(y);
        }
        Msg::ClearAllRules => {
            if !p.confirm_clear {
                p.confirm_clear = true;
                return Task::none();
            }
            p.confirm_clear = false;
            p.rules.plugins.clear();
            p.editing = None;
            return save_rules_and_sort(app);
        }
        Msg::ToggleGroups => p.groups_open = !p.groups_open,
        Msg::NewGroupName(n) => p.new_group = n,
        Msg::NewGroupAfter(a) => p.new_group_after = Some(a),
        Msg::AddGroup => {
            let name = p.new_group.trim().to_owned();
            if name.is_empty() {
                return Task::none();
            }
            let after: Vec<String> = p.new_group_after.take().into_iter().collect();
            p.rules.set_group(&name, after);
            let d = std::mem::take(&mut p.group_desc);
            if !d.trim().is_empty() {
                p.rules.describe_group(&name, &d);
            }
            p.new_group.clear();
            return save_rules_and_sort(app);
        }
        Msg::RemoveGroup(g) => {
            p.rules.remove_group(&g);
            return save_rules_and_sort(app);
        }
        Msg::GroupDesc(d) => p.group_desc = d,
        Msg::DescribeGroup(g) => {
            let d = std::mem::take(&mut p.group_desc);
            p.rules.describe_group(&g, &d);
            return save_rules_and_sort(app);
        }
        Msg::ToggleSource => p.source_open = !p.source_open,
        Msg::SourceInput(x) => p.source_input = x,
        Msg::SaveSource(src) => {
            let Ok((_, layout)) = &p.at else { return Task::none() };
            let Some(repo) = crate::loot::repo_for(appid, layout) else {
                p.note = Some(Err("This game has no LOOT masterlist to replace.".into()));
                return Task::none();
            };
            match src.map(|x| x.trim().to_owned()).filter(|x| !x.is_empty()) {
                Some(x) if !(x.starts_with("https://") || x.starts_with("http://") || std::path::Path::new(&x).is_file()) => {
                    p.note = Some(Err(format!("{x}: not a web address (https://...) or an existing file")));
                    return Task::none();
                }
                Some(x) => {
                    app.ctx.config.loot.masterlists.insert(repo.into(), x);
                }
                None => {
                    app.ctx.config.loot.masterlists.remove(repo);
                }
            }
            if let Err(e) = app.ctx.save_config() {
                if let Some(p) = app.mods.as_mut() {
                    p.note = Some(Err(e.to_string()));
                }
                return Task::none();
            }
            if let Some(p) = app.mods.as_mut() {
                p.source_input.clear();
                p.source_open = false;
            }
            return update(app, Msg::UpdateMasterlist);
        }
        Msg::UndoSort => {
            return job(app, "Putting back the order from before the sort…", |s, l| {
                Ok(if s.undo_sort(l)? { "Load order from before the last sort is back. Press \"Sort now\" to see it checked again.".into() } else { "Nothing to undo.".into() })
            });
        }
        Msg::NexusMod(id, name) => {
            p.tab = Tab::Nexus;
            return update(app, Msg::OpenMod(hearth_nexus::api::ModInfo::by_id(id, &name)));
        }
        Msg::SetGroup(plugin, group) => return update(app, Msg::Rule(plugin, hearth_mods::loot::RuleEdit::SetGroup(group))),

        Msg::InstallFile => {
            let id = p.game_id;
            return Task::perform(
                async move {
                    rfd::AsyncFileDialog::new()
                        .add_filter("Mod archives", &["zip", "7z", "rar", "gz", "xz", "zst", "ZIP", "7Z", "RAR"])
                        .pick_file()
                        .await
                        .map(|h| h.path().to_path_buf())
                },
                move |f| Message::Picked(Pick::ModArchive(id), f),
            );
        }
        Msg::Done(r) => {
            p.busy = None;
            p.note = Some(r);
            reload(p);
            reread_loader(p);
            if std::mem::take(&mut p.resort) && p.report.is_some() {
                return update(app, Msg::SortPlugins);
            }
        }
        Msg::NexusGame(r) => p.nexus_game = Some(r),
        Msg::Query(q) => p.query = q,
        Msg::Search | Msg::More => {
            let Some((_, d)) = domain else { return Task::none() };
            if matches!(msg, Msg::More) {
                p.offset += PAGE_SIZE;
            } else {
                p.offset = 0;
                p.results.clear();
            }
            p.searching = true;
            let (q, off) = (p.query.clone(), p.offset);
            return client_task(app, async move |c| c.search_mods(&d, Some(&q), off, PAGE_SIZE).await, move |r| m(Msg::Results(off, r)));
        }
        Msg::Results(off, r) => {
            if off == p.offset {
                p.searching = false;
                match r {
                    Ok((list, total)) => {
                        p.results.extend(list);
                        p.total = total;
                    }
                    Err(e) => p.note = Some(Err(e)),
                }
            }
        }
        Msg::OpenMod(info) => {
            let Some((num, _)) = domain else { return Task::none() };
            let mod_id = info.mod_id;
            p.files = Some((info, None));
            return client_task(app, async move |c| c.mod_files(num, mod_id).await, move |r| m(Msg::Files(mod_id, r)));
        }
        Msg::CloseMod => p.files = None,
        Msg::Files(mod_id, r) => {
            if let Some((info, files)) = p.files.as_mut()
                && info.mod_id == mod_id
            {
                match r {
                    Ok(f) => *files = Some(f),
                    Err(e) => {
                        *files = Some(Vec::new());
                        p.note = Some(Err(e));
                    }
                }
            }
        }
        Msg::Download(file_id, label) => {
            let (Some((_, d)), Some((info, _))) = (domain, p.files.as_ref()) else { return Task::none() };
            let (game, mod_id) = (p.game_id, info.mod_id);
            if app.nexus.account.is_none() {
                p.note = Some(Err("Sign in to Nexus Mods first (Accounts page).".into()));
                return Task::none();
            }
            p.note = Some(Ok(format!("{label}: queued (see the bar at the top)")));
            return Task::done(Message::Nexus(super::nexus::Msg::Download(game, d, mod_id, file_id, label)));
        }
        Msg::Collections(r) => match r {
            Ok(l) => p.collections = Some(l),
            Err(e) => p.note = Some(Err(e)),
        },
        Msg::OpenCollection(slug) => {
            let Some((_, d)) = domain else { return Task::none() };
            p.collection = Some(None);
            return client_task(app, async move |c| c.collection(&d, &slug, None).await, |r| m(Msg::CollectionLoaded(r)));
        }
        Msg::CollectionLoaded(r) => match r {
            Ok(c) => p.collection = Some(Some(c)),
            Err(e) => {
                p.collection = None;
                p.note = Some(Err(e));
            }
        },
        Msg::CloseCollection => p.collection = None,
        Msg::InstallCollection => {
            let (Some((_, d)), Some(Some(c))) = (domain, p.collection.as_ref()) else { return Task::none() };
            if app.nexus.account.is_none() {
                p.note = Some(Err("Sign in to Nexus Mods first (Accounts page).".into()));
                return Task::none();
            }
            let (game, c) = (p.game_id, c.clone());
            p.note = Some(Ok(format!("Collection {}: getting its install instructions…", c.slug)));
            return Task::done(Message::Nexus(super::nexus::Msg::InstallCollection(game, d, c)));
        }
    }
    Task::none()
}

/// A file from the picker: unpack it (FOMODs open the chooser).
pub fn picked(app: &mut App, id: i64, path: PathBuf) -> Task<Message> {
    let running = app.running.contains_key(&id);
    let Some(p) = app.mods.as_mut().filter(|p| p.game_id == id) else { return Task::none() };
    let Ok((dir, layout)) = p.at.clone() else { return Task::none() };
    p.busy = Some("Unpacking the mod…".into());
    p.note = None;
    super::fomod::unpack_task(id, dir, layout, path, None, None, super::fomod::Origin::Desktop, true, running)
}

pub fn view<'a>(app: &'a App, p: &'a ModsPage) -> Element<'a, Message> {
    let title = app.game(p.game_id).map(|g| g.title.as_str()).unwrap_or("Game");
    let tab = |label: &'static str, t: Tab| button(text(label).size(14)).style(if p.tab == t { button::primary } else { button::secondary }).on_press(m(Msg::Tab(t)));
    let mut col = column![
        row![
            button(text("← Back")).style(button::text).on_press(Message::Nav(Page::Game(p.game_id))),
            text(format!("Mods: {title}")).size(26),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
        row![tab("Installed", Tab::Installed), tab("Load order", Tab::LoadOrder), tab("Nexus Mods", Tab::Nexus), tab("Collections", Tab::Collections)].spacing(6),
    ]
    .spacing(12);
    if let Some(b) = &p.busy {
        col = col.push(text(b.clone()).size(14));
    }
    match &p.note {
        Some(Ok(n)) => col = col.push(text(n.clone()).size(14)),
        Some(Err(e)) => col = col.push(text(e.clone()).size(14).style(text::danger)),
        None => {}
    }
    let body: Element<'a, Message> = match &p.at {
        Err(e) => text(format!("Mods are not available: {e}")).into(),
        Ok((_, layout)) => match p.tab {
            Tab::Installed => installed(p, layout),
            Tab::LoadOrder => load_order(p, layout),
            Tab::Nexus => nexus(app, p),
            Tab::Collections => collections(app, p),
        },
    };
    col = col.push(body);
    container(col).padding(24).width(Length::Fill).height(Length::Fill).into()
}

fn installed<'a>(p: &'a ModsPage, layout: &'a GameLayout) -> Element<'a, Message> {
    let busy = p.busy.is_some();
    let act = |msg: Msg| (!busy).then_some(m(msg));
    let mut top = row![].spacing(8).align_y(Alignment::Center);
    if let Some(pr) = &p.profiles {
        let names: Vec<String> = pr.profiles.iter().map(|x| x.name.clone()).collect();
        top = top.push(text("Profile").size(14));
        top = top.push(pick_list(names, Some(pr.active.clone()), |n| m(Msg::Profile(n))).text_size(14));
        top = top.push(text_input("new profile name", &p.new_profile).on_input(|s| m(Msg::NewProfileName(s))).on_submit(m(Msg::CreateProfile)).width(180).size(14));
        top = top.push(button(text("New").size(14)).style(button::secondary).on_press_maybe(act(Msg::CreateProfile)));
        if pr.active != hearth_mods::DEFAULT_PROFILE {
            top = top.push(button(text("Delete profile").size(14)).style(button::danger).on_press_maybe(act(Msg::DeleteProfile)));
        }
        top = top.push(space::horizontal());
        if p.mods.iter().any(|x| x.enabled) {
            top = top.push(button(text("All mods off").size(14)).style(button::secondary).on_press_maybe(act(Msg::AllOff)));
        } else if pr.suspended.is_some() {
            top = top.push(button(text("Turn mods back on").size(14)).style(button::success).on_press_maybe(act(Msg::AllOn)));
        }
    }
    if layout.is_bethesda() {
        top = top.push(button(text("Sort plugins").size(14)).style(button::secondary).on_press_maybe(act(Msg::SortPlugins)));
    }
    top = top.push(button(text("Install from file…").size(14)).style(button::primary).on_press_maybe(act(Msg::InstallFile)));
    let mut list = column![].spacing(4);
    let n = p.mods.len();
    for (i, x) in p.mods.iter().enumerate() {
        let id = x.id.clone();
        let detail = match (&x.choices, x.plugins.is_empty()) {
            (Some(_), true) => "installer choices saved".to_owned(),
            (Some(_), false) => format!("plugins: {} · installer choices saved", x.plugins.join(", ")),
            (None, false) => format!("plugins: {}", x.plugins.join(", ")),
            (None, true) => String::new(),
        };
        let toggle = {
            let id = id.clone();
            checkbox(x.enabled).on_toggle_maybe((!busy).then_some(move |on| m(Msg::Toggle(id.clone(), on))))
        };
        list = list.push(
            row![
                toggle,
                column![text(x.name.clone()).size(15), text(detail).size(12)].width(Length::Fill),
                button(text("↑").size(13)).style(button::text).on_press_maybe((i > 0 && !busy).then(|| m(Msg::Move(id.clone(), false)))),
                button(text("↓").size(13)).style(button::text).on_press_maybe((i + 1 < n && !busy).then(|| m(Msg::Move(id.clone(), true)))),
                button(text("Remove").size(13)).style(button::danger).on_press_maybe(act(Msg::Remove(id))),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }
    if p.mods.is_empty() {
        list = list.push(text("No mods yet. Install one from a file, or find one on the Nexus Mods tab.").size(14));
    }
    let mut head = column![top].spacing(8);
    if let Some(info) = &p.loader {
        head = head.push(loader_box(p, info, busy));
    }
    if let Some((appid, data, _)) = &p.loader_ctx
        && hearth_mods::me3::for_appid(*appid).is_some()
    {
        head = head.push(me3_box(data, *appid, busy));
    }
    column![
        head,
        text(format!("Mods go into {}. Lower in the list wins when two mods have the same file.", layout.target.display())).size(12),
        rule::horizontal(1),
        scrollable(list).height(Length::Fill),
    ]
    .spacing(10)
    .into()
}

/// The game's script extender: what is installed, on/off for Play, the
/// official page's current build, and where to get it.
fn loader_box<'a>(p: &'a ModsPage, info: &'a crate::loaders::Info, busy: bool) -> Element<'a, Message> {
    use hearth_mods::loaders::{build_version, same_runtime, short_version};
    let st = &info.status;
    let warn = st.matches_game() == Some(false);
    let summary = text(st.summary()).size(13);
    let mut col = column![
        row![
            text(info.loader.name).size(15).width(Length::Fill),
            checkbox(info.on).label("Play starts it").text_size(13).on_toggle_maybe((!busy && st.installed()).then_some(|v| m(Msg::LoaderOn(v)))),
            button(text("Check for a new build").size(12)).style(button::secondary).on_press(m(Msg::LoaderCheck)),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
        if warn { summary.style(text::danger) } else { summary },
    ]
    .spacing(4);
    if info.on {
        let hook = match &info.hooked {
            crate::loaders::Hooked::Yes => "Steam starts it through Hearth's hook in the game's launch options.".to_owned(),
            crate::loaders::Hooked::No => "Hearth adds its hook to the game's Steam launch options at the next Play (Steam must be closed once).".to_owned(),
            crate::loaders::Hooked::Unknown(w) => format!("Steam launch options: {w}"),
        };
        col = col.push(text(hook).size(12));
    }
    match &p.loader_latest {
        Some(Ok((build, game))) => {
            let mine = st.version.as_deref().map(build_version);
            let gv = st.game_version.as_deref().map(short_version);
            let line = match (mine.as_deref(), gv.as_deref()) {
                (Some(v), _) if v == build => format!("Up to date: {build} is the current build (for game {game})."),
                (_, Some(g)) if !same_runtime(game, g) => format!("The current build is {build}, for game {game}; your game is {g}."),
                (Some(v), _) => format!("A new build is out: {build} (yours is {v})."),
                (None, _) => format!("The current build is {build}, for game {game}."),
            };
            col = col.push(text(line).size(12));
        }
        Some(Err(e)) => col = col.push(text(format!("Could not read {}: {e}", info.loader.page)).size(12).style(text::danger)),
        None => {}
    }
    if let Some((_, id)) = info.loader.nexus {
        let needs = !st.installed() || warn || p.loader_latest.as_ref().is_some_and(|r| r.as_ref().is_ok_and(|(b, _)| st.version.as_deref().map(build_version).as_deref() != Some(b.as_str())));
        if needs {
            col = col.push(
                row![
                    text("Its makers publish it on Nexus Mods. Hearth picks the build for your game version, downloads it, puts the loader next to the game's exe and its scripts into Data, and turns it on.").size(12).width(Length::Fill),
                    button(text(if st.installed() { "Download the right build" } else { "Download and install" }).size(12)).style(button::primary).on_press_maybe((!busy).then(|| m(Msg::LoaderGet))),
                    button(text("Its Nexus page").size(12)).style(button::text).on_press(m(Msg::NexusMod(id, info.loader.name.to_owned()))),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
    }
    container(col).padding(10).style(container::rounded_box).into()
}

fn load_order<'a>(p: &'a ModsPage, layout: &'a GameLayout) -> Element<'a, Message> {
    use hearth_mods::loot::RuleEdit as E;
    use hearth_mods::loot::masterlist::Level;
    if !layout.is_bethesda() {
        return text("This game has no plugin load order.").into();
    }
    let busy = p.busy.is_some();
    let act = |msg: Msg| (!busy).then(|| m(msg));
    let mut col = column![
        row![
            text("Hearth sorts like LOOT: its community masterlist plus your own rules. Sort shows the result first; Apply writes it.").size(13).width(Length::Fill),
            button(text("Groups").size(14)).style(if p.groups_open { button::primary } else { button::secondary }).on_press(m(Msg::ToggleGroups)),
            button(text(match p.history {
                0 => "Undo last sort".to_owned(),
                n => format!("Undo last sort ({n} saved)"),
            })
            .size(14))
            .style(button::secondary)
            .on_press_maybe((p.history > 0).then_some(()).and(act(Msg::UndoSort))),
            button(text("Filters").size(14)).style(if p.filters_open || p.hide != Hide::default() || p.conflicts.is_some() { button::primary } else { button::secondary }).on_press(m(Msg::ToggleFilters)),
            button(text("Copy load order").size(14)).style(button::secondary).on_press_maybe(p.report.as_ref().map(|_| m(Msg::CopyLoadOrder))),
            button(text("Copy report").size(14)).style(button::secondary).on_press_maybe(p.report.as_ref().map(|_| m(Msg::CopyReport))),
            button(text("Sort now").size(14)).style(button::primary).on_press_maybe(act(Msg::SortPlugins)),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
    ]
    .spacing(6);
    if p.groups_open {
        col = col.push(groups_editor(p));
    }
    let Some(r) = &p.report else {
        col = col.push(text("Press \"Sort now\" to see the load order, groups and LOOT's messages.").size(14));
        return col.into();
    };
    if let Some(ml) = &r.masterlist {
        col = col.push(
            row![
                text(ml.clone()).size(12).width(Length::Fill),
                button(text("Masterlist source").size(12)).style(button::text).on_press(m(Msg::ToggleSource)),
                button(text("Update masterlist").size(12)).style(button::text).on_press_maybe(act(Msg::UpdateMasterlist)),
            ]
            .align_y(Alignment::Center),
        );
    }
    {
        let active = r.order.len() - r.off.len();
        let (e, w, n) = (r.count(Level::Error), r.count(Level::Warn), r.count(Level::Say));
        let shown = |t: String, l: Level| {
            let t = text(t).size(13);
            match l {
                Level::Error if e > 0 => t.style(text::danger),
                Level::Warn if w > 0 => t.style(text::warning),
                _ => t,
            }
        };
        col = col.push(
            row![
                text(format!("{} plugins, {active} active", r.order.len())).size(13),
                shown(format!("{e} errors"), Level::Error),
                shown(format!("{w} warnings"), Level::Warn),
                shown(format!("{n} notes"), Level::Say),
            ]
            .spacing(16),
        );
    }
    if p.filters_open {
        let h = p.hide;
        let chk = |label: &str, on: bool, set: fn(&mut Hide, bool)| {
            checkbox(on).label(label.to_owned()).text_size(13).on_toggle(move |v| {
                let mut x = h;
                set(&mut x, v);
                m(Msg::SetHide(x))
            })
        };
        let mut conflict_names: Vec<String> = r.order.iter().filter(|x| r.overlaps.contains_key(*x)).cloned().collect();
        conflict_names.sort_by_key(|x| x.to_lowercase());
        col = col.push(
            container(
                column![
                    row![
                        chk("Hide inactive plugins", h.inactive, |x, v| x.inactive = v),
                        chk("Hide plugins without messages", h.messageless, |x, v| x.messageless = v),
                        chk("Hide notes", h.notes, |x, v| x.notes = v),
                    ]
                    .spacing(16),
                    row![chk("Hide versions", h.versions, |x, v| x.versions = v), chk("Hide CRCs", h.crcs, |x, v| x.crcs = v), chk("Hide Bash Tags", h.tags, |x, v| x.tags = v),].spacing(16),
                    row![
                        text("Show only plugins that conflict with").size(13),
                        pick_list(conflict_names, p.conflicts.clone(), |c| m(Msg::ConflictsWith(Some(c)))).placeholder("any plugin").text_size(13),
                        button(text("Show all").size(12)).style(button::text).on_press_maybe(p.conflicts.as_ref().map(|_| m(Msg::ConflictsWith(None)))),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    row![
                        button(text(if p.confirm_clear { "Press again to clear the rules of every plugin" } else { "Clear all my plugin rules" }).size(12))
                            .style(button::danger)
                            .on_press_maybe((!p.rules.plugins.is_empty()).then_some(()).and(act(Msg::ClearAllRules))),
                        text("Your groups are kept.").size(12),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                ]
                .spacing(6),
            )
            .padding(8)
            .style(container::rounded_box),
        );
    }
    if p.source_open {
        col = col.push(
            container(
                column![
                    text("Use another masterlist: a web address (https://..., downloaded daily) or a file on this computer. Empty = LOOT's own.").size(12),
                    row![
                        text_input("https://.../masterlist.yaml  or  /path/to/masterlist.yaml", &p.source_input).on_input(|x| m(Msg::SourceInput(x))).size(13),
                        button(text("Use it").size(12)).style(button::primary).on_press_maybe((!busy && !p.source_input.trim().is_empty()).then(|| m(Msg::SaveSource(Some(p.source_input.clone()))))),
                        button(text("Back to LOOT's").size(12)).style(button::secondary).on_press_maybe((!busy).then(|| m(Msg::SaveSource(None)))),
                    ]
                    .spacing(6),
                ]
                .spacing(6),
            )
            .padding(8)
            .style(container::rounded_box),
        );
    }
    if p.preview {
        col = col.push(
            container(
                row![
                    text(format!("Sorted order shown below: {} plugins move. Nothing is written until you apply it.", r.moved)).size(14).width(Length::Fill),
                    button(text("Discard").size(14)).style(button::secondary).on_press_maybe(act(Msg::DiscardSort)),
                    button(text("Apply").size(14)).style(button::success).on_press_maybe(act(Msg::ApplySort)),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding(8)
            .style(container::rounded_box),
        );
    }
    if let Some(c) = &r.cycle {
        col = col.push(text(c.clone()).size(14).style(text::danger));
    }
    for n in r.notes.iter().filter(|n| n.plugin.is_none()) {
        let t = text(n.text.clone()).size(13);
        col = col.push(match n.level {
            Level::Error => t.style(text::danger),
            Level::Warn => t.style(text::warning),
            Level::Say => t,
        });
    }
    col = col.push(text_input("Search plugins", &p.filter).on_input(|f| m(Msg::Filter(f))).size(13));
    let fixed: Vec<String> = layout.present_base().into_iter().chain(layout.implicit_plugins()).collect();
    let names: Vec<String> = r.order.clone();
    let needle = p.filter.to_lowercase();
    let mut list = column![].spacing(6);
    for (i, plugin) in r.order.iter().enumerate() {
        let notes: Vec<_> = r.notes.iter().filter(|n| n.plugin.as_deref() == Some(plugin.as_str())).collect();
        let notes: Vec<_> = notes.into_iter().filter(|n| !(p.hide.notes && n.level == Level::Say)).collect();
        if !needle.is_empty() && !plugin.to_lowercase().contains(&needle) && !notes.iter().any(|n| n.text.to_lowercase().contains(&needle)) {
            continue;
        }
        if (p.hide.inactive && r.off.contains(plugin)) || (p.hide.messageless && notes.is_empty()) {
            continue;
        }
        if let Some(c) = &p.conflicts
            && c != plugin
            && !r.overlaps.get(c).is_some_and(|o| o.contains(plugin))
        {
            continue;
        }
        let group = r.groups.get(plugin).cloned().unwrap_or_else(|| "default".into());
        let mine = p.rules.plugins.get(plugin);
        let is_fixed = fixed.iter().any(|f| f.eq_ignore_ascii_case(plugin));
        let on = !r.off.contains(plugin);
        let pl = plugin.clone();
        let toggle = checkbox(on).on_toggle_maybe((!busy && !is_fixed).then_some(move |v| m(Msg::TogglePlugin(pl.clone(), v))));
        let info = r.info.get(plugin);
        let kind = info.map(|i| match (i.master, i.light) {
            (true, true) => "light master",
            (true, false) => "master",
            (false, true) => "light",
            _ => "",
        });
        let detail = [
            kind.map(str::to_owned),
            info.filter(|i| i.empty).map(|_| "empty plugin".to_owned()),
            info.filter(|i| i.archives).map(|_| "loads archive".to_owned()),
            info.and_then(|i| i.version.clone()).filter(|_| !p.hide.versions).map(|v| format!("v{v}")),
            info.and_then(|i| i.crc).filter(|_| !p.hide.crcs).map(|c| format!("CRC {c:08X}")),
        ]
        .into_iter()
        .flatten()
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        let mut line = row![
            text(format!("{i:>3}")).size(13).width(36),
            toggle,
            column![text(plugin.clone()).size(15), text(detail).size(11)].width(Length::FillPortion(3)),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let pl = plugin.clone();
        line = line.push(pick_list(r.group_names.clone(), Some(group), move |g| m(Msg::SetGroup(pl.clone(), Some(g)))).text_size(13).width(Length::FillPortion(2)));
        let editing = p.editing.as_deref() == Some(plugin.as_str());
        line = line.push(
            button(text(if editing { "Close rules" } else if mine.is_some() { "My rules •" } else { "Rules…" }).size(12))
                .style(if editing { button::primary } else { button::secondary })
                .on_press(m(Msg::EditRules((!editing).then(|| plugin.clone())))),
        );
        if r.metadata.contains_key(plugin) {
            let pl = plugin.clone();
            line = line.push(button(text("Copy metadata").size(12)).style(button::text).on_press(m(Msg::CopyMetadata(pl))));
        }
        let mut block = column![line].spacing(2);
        if !p.hide.tags {
            if let Some(cur) = info.map(|i| &i.current_tags).filter(|t| !t.is_empty()) {
                block = block.push(text(format!("      Bash Tags in the plugin: {}", cur.join(", "))).size(12));
            }
            if let Some(t) = r.tags.get(plugin) {
                block = block.push(text(format!("      Bash Tags suggested (Wrye Bash): {}", t.join(", "))).size(12));
            }
        }
        for n in &notes {
            let t = text(format!("      {}", n.text)).size(12);
            let t: Element<'a, Message> = match n.level {
                Level::Error => t.style(text::danger).into(),
                Level::Warn => t.style(text::warning).into(),
                Level::Say => t.into(),
            };
            // A missing requirement on Nexus: get it without leaving Hearth.
            match hearth_nexus::urls::mod_link(&n.text).filter(|_| n.text.contains(" requires ")) {
                Some((_, id)) => block = block.push(row![t, button(text("Get it from Nexus").size(12)).style(button::secondary).on_press(m(Msg::NexusMod(id, format!("mod {id}"))))].spacing(8).align_y(Alignment::Center)),
                None => block = block.push(t),
            }
        }
        if let Some((_, id)) = r.urls.get(plugin).and_then(|u| u.iter().find_map(|(l, _)| hearth_nexus::urls::mod_link(l))) {
            block = block.push(row![text("      ").size(12), button(text("Nexus page in Hearth").size(12)).style(button::text).on_press(m(Msg::NexusMod(id, plugin.clone())))]);
        }
        if editing {
            block = block.push(rule_editor(p, plugin, mine, &names, busy, r.info.get(plugin).and_then(|i| i.crc)));
        }
        list = list.push(block);
        let _ = E::Clear;
    }
    col = col.push(rule::horizontal(1));
    // Room on the right so the scrollbar does not cover the buttons.
    col = col.push(scrollable(container(list).padding(iced::Padding { right: 16.0, ..iced::Padding::ZERO })).height(Length::Fill));
    col.into()
}

/// The user's own rules for one plugin: every kind LOOT's metadata editor
/// has (group is the pick list on the row), each removable on its own.
fn rule_editor<'a>(p: &'a ModsPage, plugin: &'a str, mine: Option<&'a hearth_mods::loot::UserRule>, names: &[String], busy: bool, crc: Option<u32>) -> Element<'a, Message> {
    use hearth_mods::loot::RuleEdit as E;
    use hearth_mods::loot::masterlist::Level;
    let pl = plugin.to_owned();
    let rule = move |e: E| (!busy).then(|| m(Msg::Rule(pl.clone(), e)));
    let mut col = column![].spacing(4).padding([4, 48]);
    let list = |col: iced::widget::Column<'a, Message>, title: &str, items: &[String], remove: &dyn Fn(String) -> E| -> iced::widget::Column<'a, Message> {
        let mut c = col;
        if !items.is_empty() {
            c = c.push(text(title.to_owned()).size(12));
        }
        for x in items {
            c = c.push(row![text(format!("  {x}")).size(13).width(Length::Fill), button(text("Remove").size(11)).style(button::text).on_press_maybe(rule(remove(x.clone())))].align_y(Alignment::Center));
        }
        c
    };
    if let Some(r) = mine {
        if let Some(g) = &r.group {
            col = col.push(row![text(format!("Group (yours): {g}")).size(13).width(Length::Fill), button(text("Use the masterlist's").size(11)).style(button::text).on_press_maybe(rule(E::SetGroup(None)))].align_y(Alignment::Center));
        }
        col = list(col, "Loads after", &r.after, &|x| E::RemoveAfter(x));
        col = list(col, "Requires", &r.req, &|x| E::RemoveReq(x));
        col = list(col, "Incompatible with", &r.inc, &|x| E::RemoveInc(x));
        for (i, (l, t)) in r.msgs.iter().enumerate() {
            col = col.push(row![text(format!("  {l}: {t}")).size(13).width(Length::Fill), button(text("Remove").size(11)).style(button::text).on_press_maybe(rule(E::RemoveMessage(i)))].align_y(Alignment::Center));
        }
        col = list(col, "Bash Tags", &r.tags, &|x| E::RemoveTag(x));
        for (i, c) in r.dirty.iter().enumerate() {
            let counts = [(c.itm, "identical-to-master"), (c.udr, "deleted records"), (c.nav, "deleted navmeshes")].iter().filter(|x| x.0 > 0).map(|x| format!("{} {}", x.0, x.1)).collect::<Vec<_>>().join(", ");
            col = col.push(row![text(format!("  dirty: CRC {:08X} by {} {counts}", c.crc, c.util)).size(13).width(Length::Fill), button(text("Remove").size(11)).style(button::text).on_press_maybe(rule(E::RemoveDirty(i)))].align_y(Alignment::Center));
        }
        for (i, c) in r.clean.iter().enumerate() {
            col = col.push(row![text(format!("  verified clean: CRC {:08X} by {}", c.crc, c.util)).size(13).width(Length::Fill), button(text("Remove").size(11)).style(button::text).on_press_maybe(rule(E::RemoveClean(i)))].align_y(Alignment::Center));
        }
        for (link, name) in &r.urls {
            col = col.push(row![text(format!("  link: {}{link}", if name.is_empty() { String::new() } else { format!("{name}: ") })).size(13).width(Length::Fill), button(text("Remove").size(11)).style(button::text).on_press_maybe(rule(E::RemoveUrl(link.clone())))].align_y(Alignment::Center));
        }
        col = col.push(button(text("Clear all my rules for this plugin").size(11)).style(button::danger).on_press_maybe(rule(E::Clear)));
    }
    let others: Vec<String> = names.iter().filter(|x| *x != plugin).cloned().collect();
    let pl = plugin.to_owned();
    let pl2 = plugin.to_owned();
    let pl3 = plugin.to_owned();
    col = col.push(
        row![
            pick_list(others.clone(), None::<String>, move |a| m(Msg::Rule(pl.clone(), E::AddAfter(a)))).placeholder("Load after…").text_size(12),
            pick_list(others.clone(), None::<String>, move |a| m(Msg::Rule(pl2.clone(), E::AddReq(a)))).placeholder("Requires…").text_size(12),
            pick_list(others, None::<String>, move |a| m(Msg::Rule(pl3.clone(), E::AddInc(a)))).placeholder("Incompatible with…").text_size(12),
        ]
        .spacing(6),
    );
    let t = p.rule_text.trim().to_owned();
    let has = !t.is_empty() && !busy;
    let pl = plugin.to_owned();
    col = col.push(
        row![
            text_input("Text: a file name, a note, a Bash Tag (-Tag removes), a link, or the cleaning tool (\"SSEEdit 4.1.5 itm 3 udr 2 nav 0\")", &p.rule_text).on_input(|x| m(Msg::RuleText(x))).size(12),
            pick_list([Level::Say, Level::Warn, Level::Error], Some(p.rule_level), |l| m(Msg::RuleLevel(l))).text_size(12),
        ]
        .spacing(6),
    );
    col = col.push(
        row![
            button(text("Add note").size(11)).style(button::secondary).on_press_maybe(has.then(|| m(Msg::Rule(pl.clone(), E::AddMessage(p.rule_level, t.clone()))))),
            button(text("Add as requirement").size(11)).style(button::secondary).on_press_maybe(has.then(|| m(Msg::Rule(pl.clone(), E::AddReq(t.clone()))))),
            button(text("Add as incompatible").size(11)).style(button::secondary).on_press_maybe(has.then(|| m(Msg::Rule(pl.clone(), E::AddInc(t.clone()))))),
            button(text("Add Bash Tag").size(11)).style(button::secondary).on_press_maybe(has.then(|| m(Msg::Rule(pl.clone(), E::AddTag(t.clone()))))),
        ]
        .spacing(6),
    );
    let link = hearth_mods::loot::parse_location(&t);
    let crc_label = crc.map(|c| format!(" (CRC {c:08X})")).unwrap_or_default();
    col = col.push(
        row![
            button(text(format!("Mark this version dirty{crc_label}")).size(11)).style(button::secondary).on_press_maybe(crc.filter(|_| has).map(|c| m(Msg::Rule(pl.clone(), E::AddDirty(hearth_mods::loot::parse_cleaning(c, &t)))))),
            button(text(format!("Mark this version clean{crc_label}")).size(11)).style(button::secondary).on_press_maybe(crc.filter(|_| has).map(|c| m(Msg::Rule(pl.clone(), E::AddClean(hearth_mods::loot::parse_cleaning(c, &t)))))),
            button(text("Add download link").size(11)).style(button::secondary).on_press_maybe(link.filter(|_| !busy).map(|(l, n)| m(Msg::Rule(pl.clone(), E::AddUrl(l, n))))),
        ]
        .spacing(6),
    );
    container(col).style(container::rounded_box).into()
}

/// The user's own groups (LOOT's groups editor): name and the group it
/// loads after; masterlist groups can be chosen but not removed.
fn groups_editor<'a>(p: &'a ModsPage) -> Element<'a, Message> {
    let busy = p.busy.is_some();
    let all: Vec<String> = p.report.as_ref().map(|r| r.group_names.clone()).unwrap_or_else(|| vec!["default".into()]);
    let mut col = column![text("Groups: plugins in a group load after every plugin of the groups it loads after").size(13)].spacing(4);
    // LOOT's group graph, as columns: each stage loads after the ones to
    // its left. Groups with plugins show how many.
    if let Some(r) = &p.report {
        let mut count: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        for g in r.groups.values() {
            *count.entry(g.as_str()).or_default() += 1;
        }
        let mut stages = row![].spacing(6);
        for (i, st) in hearth_mods::loot::group_stages(&r.group_info).iter().enumerate() {
            let mut c = column![text(format!("Stage {}", i + 1)).size(11)].spacing(2).width(150);
            for g in st {
                let n = count.get(g.as_str()).copied().unwrap_or(0);
                let label = if n > 0 { format!("{g} ({n})") } else { g.clone() };
                let t = text(label).size(12);
                c = c.push(container(if n > 0 { t } else { t.style(text::secondary) }).padding([2, 6]).style(container::bordered_box).width(Length::Fill));
            }
            stages = stages.push(c);
        }
        col = col.push(scrollable(stages).direction(scrollable::Direction::Horizontal(scrollable::Scrollbar::default().spacing(6))));
    }
    // Every group (masterlist + yours), with its description.
    if let Some(r) = &p.report {
        for (g, (desc, after)) in &r.group_info {
            let mine = p.rules.groups.iter().any(|x| &x.name == g);
            let line = format!("{g}{}  →  after {}{}", if mine { " (yours)" } else { "" }, if after.is_empty() { "nothing".to_owned() } else { after.join(", ") }, if desc.is_empty() { String::new() } else { format!(" — {desc}") });
            let mut r = row![text(line).size(12).width(Length::Fill)].spacing(6).align_y(Alignment::Center);
            r = r.push(button(text("Describe").size(11)).style(button::text).on_press_maybe((!busy && !p.group_desc.trim().is_empty()).then(|| m(Msg::DescribeGroup(g.clone())))));
            if mine {
                r = r.push(button(text("Remove").size(11)).style(button::text).on_press_maybe((!busy).then(|| m(Msg::RemoveGroup(g.clone())))));
            }
            col = col.push(r);
        }
    }
    col = col.push(text_input("Description (type it, then press Describe on a group, or Add group)", &p.group_desc).on_input(|x| m(Msg::GroupDesc(x))).size(12));
    col = col.push(
        row![
            text_input("New group name", &p.new_group).on_input(|x| m(Msg::NewGroupName(x))).size(13).width(220),
            pick_list(all, p.new_group_after.clone(), |g| m(Msg::NewGroupAfter(g))).placeholder("loads after…").text_size(13),
            button(text("Add group").size(13)).style(button::secondary).on_press_maybe((!busy && !p.new_group.trim().is_empty()).then(|| m(Msg::AddGroup))),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    );
    container(scrollable(col).height(Length::Shrink)).padding(8).max_height(420).style(container::rounded_box).into()
}

fn nexus<'a>(app: &'a App, p: &'a ModsPage) -> Element<'a, Message> {
    match &p.nexus_game {
        None => return text("Looking this game up on Nexus Mods…").into(),
        Some(Err(e)) => return text(format!("Not on Nexus Mods: {e}")).into(),
        Some(Ok(_)) => {}
    }
    let signed = app.nexus.account.is_some();
    if let Some((info, files)) = &p.files {
        let mut list = column![
            row![button(text("← Results")).style(button::text).on_press(m(Msg::CloseMod)), text(info.name.clone()).size(20)].spacing(10).align_y(Alignment::Center),
            text(info.summary.clone().unwrap_or_default()).size(13),
        ]
        .spacing(6);
        match files {
            None => list = list.push(text("Loading files…")),
            Some(files) => {
                for f in files.iter().filter(|f| f.category.as_deref() != Some("ARCHIVED")) {
                    let label = format!("{} ({})", info.name, f.name);
                    list = list.push(
                        row![
                            column![
                                text(format!("{}  {}", f.name, f.version.clone().unwrap_or_default())).size(15),
                                text(format!("{} · {:.1} MB", f.category.clone().unwrap_or_default().to_lowercase(), f.size as f64 / 1024.0)).size(12),
                            ]
                            .width(Length::Fill),
                            button(text("Download").size(13)).style(button::primary).on_press_maybe(signed.then(|| m(Msg::Download(f.file_id, label)))),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    );
                }
            }
        }
        if !signed {
            list = list.push(text("Sign in to Nexus Mods on the Accounts page to download.").size(13));
        }
        return scrollable(list).height(Length::Fill).into();
    }
    let mut list = column![
        row![
            text_input("Search mods", &p.query).on_input(|s| m(Msg::Query(s))).on_submit(m(Msg::Search)).width(Length::Fill),
            button(text("Search")).on_press(m(Msg::Search)),
        ]
        .spacing(8)
    ]
    .spacing(4);
    for x in &p.results {
        list = list.push(
            button(column![
                text(x.name.clone()).size(15),
                text(format!("{} · {} endorsements · {}", x.author.clone().unwrap_or_default(), x.endorsements, x.summary.clone().unwrap_or_default())).size(12),
            ])
            .width(Length::Fill)
            .style(button::text)
            .on_press(m(Msg::OpenMod(x.clone()))),
        );
    }
    if p.searching {
        list = list.push(text("Loading…"));
    } else if p.offset + PAGE_SIZE < p.total {
        list = list.push(button(text(format!("More ({} of {})", p.offset + PAGE_SIZE, p.total))).style(button::secondary).on_press(m(Msg::More)));
    }
    scrollable(list).height(Length::Fill).into()
}

fn collections<'a>(app: &'a App, p: &'a ModsPage) -> Element<'a, Message> {
    if let Some(c) = &p.collection {
        let mut list = column![button(text("← Collections")).style(button::text).on_press(m(Msg::CloseCollection))].spacing(4);
        match c {
            None => list = list.push(text("Loading the collection…")),
            Some(c) => {
                let needed = c.files.iter().filter(|f| !f.optional).count();
                let how = if app.nexus.premium() {
                    "Hearth downloads every file, then applies the collection's installer choices and plugin order.".to_owned()
                } else {
                    format!("Hearth opens each file's page in {}, one at a time; press \"Mod Manager Download\" on each.", app.nexus.browser_name())
                };
                list = list.push(text(format!("{} revision {}", c.slug, c.revision)).size(20));
                list = list.push(text(how).size(13));
                list = list.push(button(text(format!("Install this collection ({needed} mods)"))).style(button::primary).on_press_maybe(app.nexus.account.is_some().then(|| m(Msg::InstallCollection))));
                for f in &c.files {
                    list = list.push(text(format!("{}{}  ·  {}", f.mod_name, if f.optional { " (optional)" } else { "" }, f.archive)).size(13));
                }
            }
        }
        return scrollable(list).height(Length::Fill).into();
    }
    let mut list = column![].spacing(4);
    if p.nexus_game.as_ref().is_some_and(|r| r.is_err()) {
        list = list.push(text("This game is not on Nexus Mods."));
    } else if p.collections.as_ref().is_none_or(|l| l.is_empty()) {
        list = list.push(text("Loading collections…"));
    }
    for c in p.collections.iter().flatten() {
        list = list.push(button(column![text(c.name.clone()).size(15), text(c.slug.clone()).size(12)]).width(Length::Fill).style(button::text).on_press(m(Msg::OpenCollection(c.slug.clone()))));
    }
    scrollable(list).height(Length::Fill).into()
}

/// The Mods page under Library: every game Hearth can mod, with how many
/// mods it has and which are on, the active profile, and Nexus downloads.
pub fn home(app: &App) -> Element<'_, Message> {
    use hearth_core::models::ProviderId;
    let games: Vec<&hearth_core::library::GameRow> = app.games.iter().filter(|g| (g.provider == ProviderId::Steam && g.installed_here()) || g.provider == ProviderId::Local).collect();
    let store_of = |id: i64| ModStore::open(app.ctx.paths.data_dir.join("mods").join(id.to_string())).ok();
    let mut rows: Vec<(usize, usize, String, &hearth_core::library::GameRow)> = games
        .iter()
        .map(|g| {
            // Only read stores that exist (no folders made by just looking).
            let dir = app.ctx.paths.data_dir.join("mods").join(g.id.to_string());
            let (n, on, profile) = if dir.join("mods.json").exists() {
                let s = store_of(g.id);
                let mods = s.as_ref().map(|s| s.mods()).unwrap_or_default();
                let profile = s.map(|s| s.profiles().active).unwrap_or_default();
                (mods.len(), mods.iter().filter(|m| m.enabled).count(), profile)
            } else {
                (0, 0, String::new())
            };
            (n, on, profile, *g)
        })
        .collect();
    // Games with mods first, then by title.
    rows.sort_by(|a, b| b.0.min(1).cmp(&a.0.min(1)).then_with(|| a.3.sort_key.cmp(&b.3.sort_key)));
    let mut list = column![].spacing(4);
    for (n, on, profile, g) in rows {
        let load_order = hearth_mods::loadorder::game(crate::nexus_cli::steam_appid(g).unwrap_or(0)).is_some();
        let detail = match n {
            0 => "no mods yet".to_owned(),
            n => format!("{n} mods, {on} on · profile {profile}"),
        };
        let extra = if load_order { " · plugin load order (LOOT)" } else { "" };
        list = list.push(
            button(
                row![
                    column![text(g.title.clone()).size(15), text(format!("{detail}{extra}")).size(12)].width(Length::Fill),
                    text(if g.provider == ProviderId::Steam { "Steam" } else { "Local" }).size(12),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .style(button::text)
            .on_press(Message::Nav(Page::Mods(g.id))),
        );
    }
    let mut col = column![text("Mods").size(26), text("Installed games you can mod. Pick one to manage its mods, load order, profiles and Nexus Mods downloads.").size(13)].spacing(10);
    let active: Vec<_> = app.nexus.active().collect();
    if !active.is_empty() {
        col = col.push(text(format!("{} Nexus downloads in progress (see the bar at the top)", active.len())).size(13));
    }
    col = col.push(scrollable(list).height(Length::Fill));
    container(col).padding(24).width(Length::Fill).height(Length::Fill).into()
}
