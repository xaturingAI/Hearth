//! Nexus Mods in the window (shared by Desktop and console mode): account,
//! browser, link handler, and the mod download queue.
//!
//! Downloads: Premium accounts download directly. Free accounts download
//! through the website: Hearth opens the file's page in the user's browser,
//! the user presses "Mod Manager Download", the site hands an nxm:// link
//! to Hearth (handler + socket), and the download continues here. Each
//! finished file is unpacked as a mod, turned on and deployed (unless the
//! game is running).

use super::{App, Message};
use crate::nexus;
use hearth_nexus::NxmLink;
use hearth_nexus::api::Account;
use iced::Task;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DlState {
    /// Free account: waiting for "Mod Manager Download" on the website.
    Browser,
    Queued,
    Downloading(u8),
    Installing,
    Done(String),
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct ModDownload {
    pub id: u64,
    pub game_id: i64,
    pub domain: String,
    pub mod_id: u64,
    pub file_id: u64,
    pub label: String,
    pub state: DlState,
    /// From the nxm link (free accounts).
    key: Option<(String, u64)>,
    /// FOMOD choices from a collection (applied without asking).
    pub choices: Option<serde_json::Value>,
    /// Its entry on the Downloads page.
    pub reg: u64,
}

#[derive(Default)]
pub struct Nexus {
    /// The Desktop key field (never shown back once saved).
    pub key_input: String,
    pub account: Option<Account>,
    pub has_key: bool,
    pub checking: bool,
    pub error: Option<String>,
    pub browser: Option<String>,
    pub handler: bool,
    pub downloads: Vec<ModDownload>,
    next: u64,
    /// The page the user is asked to open (needs a yes first).
    pub ask_open: Option<(String, String)>,
    /// Last collection message (manual steps, instructions).
    pub note: Option<String>,
}

impl Nexus {
    pub fn load(app_secrets: &std::sync::Arc<dyn hearth_secrets::SecretStore>) -> Nexus {
        Nexus {
            has_key: nexus::api_key(app_secrets).is_some(),
            browser: nexus::default_browser().map(|(_, n)| n),
            handler: nexus::handler_registered(),
            ..Nexus::default()
        }
    }

    pub fn browser_name(&self) -> &str {
        self.browser.as_deref().unwrap_or("your web browser")
    }

    pub fn premium(&self) -> bool {
        self.account.as_ref().is_some_and(|a| a.is_premium)
    }

    pub fn active(&self) -> impl Iterator<Item = &ModDownload> {
        self.downloads.iter().filter(|d| !matches!(d.state, DlState::Done(_) | DlState::Failed(_)))
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    /// Check the stored key (at start and after sign-in).
    Check,
    Checked(Result<Account, String>),
    /// A key from the clipboard or the Desktop form.
    SaveKey(String),
    PasteKey,
    SignOut,
    /// "Sign in with Nexus" (SSO; needs Nexus' application id in config).
    Sso,
    /// Ask before opening a page: (question, url).
    AskOpen(String, String),
    OpenConfirmed,
    OpenCancelled,
    RegisterHandler,
    /// Queue one file: (game id, domain, mod id, file id, label).
    Download(i64, String, u64, u64, String),
    /// Install a collection: fetch its instructions first, then queue.
    InstallCollection(i64, String, hearth_nexus::api::Collection),
    CollectionReady(i64, String, hearth_nexus::api::Collection, Result<Box<hearth_mods::collection::Manifest>, String>),
    /// An nxm:// link from the browser (socket or argument).
    Link(String),
    /// A link for a file nothing waited for, once its game is known:
    /// (game id, domain, mod id, file id, key/expires).
    LinkFor(i64, String, u64, u64, Option<(String, u64)>),
    LinkFailed(String),
    Progress(u64, u8),
    /// The mod's real name (for downloads that only knew "mod <id>").
    Named(u64, String),
    Downloaded(u64, Result<PathBuf, String>),
    Installed(u64, Result<String, String>),
    ClearFinished,
    KeyInput(String),
}

fn m(x: Msg) -> Message {
    Message::Nexus(x)
}

pub fn update(app: &mut App, msg: Msg) -> Task<Message> {
    match msg {
        Msg::Check => {
            if !app.nexus.has_key {
                app.nexus.account = None;
                return Task::none();
            }
            app.nexus.checking = true;
            let client = nexus::client(&app.ctx.secrets);
            return Task::perform(
                async move {
                    match client {
                        Ok(c) => c.validate().await.map_err(|e| e.to_string()),
                        Err(e) => Err(e.to_string()),
                    }
                },
                |r| m(Msg::Checked(r)),
            );
        }
        Msg::Checked(r) => {
            app.nexus.checking = false;
            match r {
                Ok(a) => {
                    // A valid account means the key is stored.
                    app.nexus.has_key = true;
                    app.nexus.account = Some(a);
                    app.nexus.error = None;
                    return pump(app);
                }
                Err(e) => {
                    app.nexus.account = None;
                    app.nexus.error = Some(e);
                }
            }
        }
        Msg::SaveKey(key) => {
            let key = key.trim().to_owned();
            app.nexus.key_input.clear();
            if key.len() < 20 || key.contains(char::is_whitespace) {
                app.nexus.error = Some("That does not look like a Nexus API key. Copy the key from the API Access page and try again.".into());
                return Task::none();
            }
            app.nexus.checking = true;
            let secrets = app.ctx.secrets.clone();
            return Task::perform(
                async move {
                    let a = hearth_nexus::Client::new(nexus::VERSION, Some(key.clone())).map_err(|e| e.to_string())?.validate().await.map_err(|e| e.to_string())?;
                    nexus::save_key(&secrets, &key).map_err(|e| e.to_string())?;
                    Ok(a)
                },
                |r: Result<Account, String>| m(Msg::Checked(r)),
            );
        }
        Msg::PasteKey => return iced::clipboard::read().map(|t| m(Msg::SaveKey(t.unwrap_or_default()))),
        Msg::SignOut => {
            let _ = nexus::forget_key(&app.ctx.secrets);
            app.nexus.account = None;
            app.nexus.has_key = false;
        }
        Msg::Sso => {
            let slug = app.ctx.config.nexus.sso_application.clone();
            if slug.is_empty() {
                app.nexus.error = Some("\"Sign in with Nexus\" needs an application id that Nexus Mods issues to Hearth; until then, use your API key.".into());
                return Task::none();
            }
            app.nexus.checking = true;
            let secrets = app.ctx.secrets.clone();
            return Task::perform(
                async move {
                    let key = hearth_nexus::sso::sign_in(&slug, |url| {
                        let _ = nexus::open_url(url);
                    })
                    .await?;
                    let a = hearth_nexus::Client::new(nexus::VERSION, Some(key.clone())).map_err(|e| e.to_string())?.validate().await.map_err(|e| e.to_string())?;
                    nexus::save_key(&secrets, &key).map_err(|e| e.to_string())?;
                    Ok(a)
                },
                |r| m(Msg::Checked(r)),
            );
        }
        Msg::AskOpen(q, url) => app.nexus.ask_open = Some((q, url)),
        Msg::OpenConfirmed => {
            if let Some((_, url)) = app.nexus.ask_open.take()
                && let Err(e) = nexus::open_url(&url)
            {
                app.nexus.error = Some(format!("Could not open the browser: {e}"));
            }
        }
        Msg::OpenCancelled => {
            app.nexus.ask_open = None;
            // Waiting downloads are dropped when the user says no.
            app.nexus.downloads.retain(|d| d.state != DlState::Browser);
        }
        Msg::RegisterHandler => match nexus::register_handler() {
            Ok(()) => app.nexus.handler = nexus::handler_registered(),
            Err(e) => app.nexus.error = Some(e.to_string()),
        },
        Msg::Download(game_id, domain, mod_id, file_id, label) => {
            enqueue(app, game_id, &domain, mod_id, file_id, label);
            return pump(app);
        }
        Msg::InstallCollection(game_id, domain, c) => {
            app.nexus.note = Some(format!("Collection {}: reading its install instructions…", c.slug));
            let client = match nexus::client(&app.ctx.secrets) {
                Ok(x) => x,
                Err(e) => {
                    app.nexus.error = Some(e.to_string());
                    return Task::none();
                }
            };
            let dir = app.ctx.paths.data_dir.join("mods").join(game_id.to_string()).join("downloads").join("collections");
            return Task::perform(
                async move {
                    let r = nexus::collection_manifest(&client, &c, &dir).await.map(Box::new);
                    (game_id, domain, c, r)
                },
                |(g, d, c, r)| m(Msg::CollectionReady(g, d, c, r)),
            );
        }
        Msg::CollectionReady(game_id, domain, c, r) => {
            let mut files: Vec<(u32, u64, u64, String, Option<serde_json::Value>)> =
                c.files.iter().filter(|f| !f.optional).map(|f| (0, f.mod_id, f.file_id, f.mod_name.clone(), None)).collect();
            let mut note = format!("Collection {}: {} mods queued", c.slug, files.len());
            match r {
                Ok(man) => {
                    for f in &mut files {
                        f.0 = man.phase_for(f.1, f.2);
                        f.4 = man.choices_for(f.1, f.2).cloned();
                    }
                    // Vortex installs phase by phase (lower first).
                    files.sort_by_key(|f| f.0);
                    let order = man.plugin_order();
                    if !order.is_empty()
                        && let Some(g) = app.game(game_id).cloned()
                        && let Ok((store, _)) = crate::mods::for_game(&mut app.ctx.db, &app.ctx.paths, &app.ctx.config, &g)
                    {
                        let _ = store.set_plugin_order(&order);
                        note.push_str(&format!("; the curator's plugin order ({} plugins) is used", order.len()));
                    }
                    let with = files.iter().filter(|f| f.4.is_some()).count();
                    if with > 0 {
                        note.push_str(&format!("; {with} installers use the curator's choices"));
                    }
                    let manual = man.manual();
                    if !manual.is_empty() {
                        let names: Vec<String> = manual.iter().map(|x| match x.source.url.as_deref() {
                            Some(u) => format!("{} ({u})", x.name),
                            None => x.name.clone(),
                        }).collect();
                        note.push_str(&format!(". Not on Nexus, get these yourself and install them from a file: {}", names.join(", ")));
                    }
                    if !man.info.install_instructions.trim().is_empty() {
                        note.push_str(&format!(". Curator's notes: {}", man.info.install_instructions.trim()));
                    }
                }
                Err(e) => note.push_str(&format!(" without the curator's instructions ({e}); installers will ask you")),
            }
            app.nexus.note = Some(note);
            for (_, mod_id, file_id, label, choices) in files {
                enqueue(app, game_id, &domain, mod_id, file_id, label);
                if let Some(d) = app.nexus.downloads.iter_mut().rev().find(|d| d.mod_id == mod_id && d.file_id == file_id) {
                    d.choices = choices;
                }
            }
            return pump(app);
        }
        Msg::Link(link) => return link_arrived(app, &link),
        Msg::LinkFor(game_id, domain, mod_id, file_id, keyed) => {
            // The same file already queued, downloading or installing (the
            // browser can hand a link over twice): nothing more to do.
            if app.nexus.downloads.iter().any(|d| d.mod_id == mod_id && d.file_id == file_id && matches!(d.state, DlState::Queued | DlState::Downloading(_) | DlState::Installing)) {
                return Task::none();
            }
            enqueue(app, game_id, &domain, mod_id, file_id, format!("mod {mod_id}"));
            if let Some(d) = app.nexus.downloads.iter_mut().rev().find(|d| d.mod_id == mod_id && d.file_id == file_id && d.state == DlState::Browser) {
                d.key = keyed;
                d.state = DlState::Queued;
            }
            return pump(app);
        }
        Msg::LinkFailed(e) => app.nexus.error = Some(e),
        Msg::Progress(id, pct) => set_state(app, id, DlState::Downloading(pct)),
        Msg::Named(id, name) => {
            if let Some(d) = app.nexus.downloads.iter_mut().find(|d| d.id == id) {
                d.label = name.clone();
                app.transfers.set_title(d.reg, &name);
            }
        }
        Msg::Downloaded(id, r) => match r {
            Ok(file) => {
                if let Some(reg) = app.nexus.downloads.iter().find(|d| d.id == id).map(|d| d.reg) {
                    app.transfers.set_file(reg, file.clone());
                }
                return install(app, id, file);
            }
            Err(e) => {
                set_state(app, id, DlState::Failed(e));
                return pump(app);
            }
        },
        Msg::Installed(id, r) => {
            set_state(app, id, match r {
                Ok(s) => DlState::Done(s),
                Err(e) => DlState::Failed(e),
            });
            super::console::hub::mods_changed(app);
            super::mods::mods_changed(app);
            return pump(app);
        }
        Msg::KeyInput(k) => app.nexus.key_input = k,
        Msg::ClearFinished => {
            app.nexus.note = None;
            app.nexus.downloads.retain(|d| !matches!(d.state, DlState::Done(_) | DlState::Failed(_)));
        }
    }
    Task::none()
}

fn set_state(app: &mut App, id: u64, s: DlState) {
    use hearth_core::downloads::State;
    if let Some(d) = app.nexus.downloads.iter_mut().find(|d| d.id == id) {
        // Mirror it on the Downloads page.
        match &s {
            DlState::Browser => app.transfers.set(d.reg, State::Waiting("press \"Mod Manager Download\" on nexusmods.com".into()), ""),
            DlState::Queued => app.transfers.set(d.reg, State::Queued, ""),
            DlState::Downloading(p) => {
                if !matches!(d.state, DlState::Downloading(_)) {
                    app.transfers.set(d.reg, State::Downloading, "downloading from Nexus Mods");
                }
                app.transfers.progress(d.reg, Some(*p as f32 / 100.0), None);
            }
            DlState::Installing => app.transfers.set(d.reg, State::Installing, "unpacking and turning it on"),
            DlState::Done(m) => app.transfers.set(d.reg, State::Done, m.clone()),
            DlState::Failed(e) => app.transfers.set(d.reg, State::Failed(e.clone()), ""),
        }
        d.state = s;
    }
}

fn enqueue(app: &mut App, game_id: i64, domain: &str, mod_id: u64, file_id: u64, label: String) {
    if app.nexus.active().any(|d| d.mod_id == mod_id && d.file_id == file_id) {
        return;
    }
    app.nexus.next += 1;
    let state = if app.nexus.premium() { DlState::Queued } else { DlState::Browser };
    use hearth_core::downloads::{Again, Kind, New, State};
    let game_title = app.game(game_id).map(|g| g.title.clone()).unwrap_or_default();
    // Script extenders are tools, not mods.
    let tool = hearth_mods::loaders::LOADERS.iter().any(|l| l.nexus.is_some_and(|(d, m)| d == domain && m == mod_id));
    let reg = app.transfers.add(
        New {
            kind: if tool { Kind::Tool } else { Kind::Mod },
            title: label.clone(),
            game: Some((game_id, game_title)),
            source: "Nexus Mods".into(),
            detail: format!("{domain} · mod {mod_id} · file {file_id}"),
            url: Some(hearth_nexus::urls::file_page(domain, mod_id, file_id)),
            again: Some(Again::Nexus { game_id, domain: domain.into(), mod_id, file_id }),
        },
        if state == DlState::Browser { State::Waiting("press \"Mod Manager Download\" on nexusmods.com".into()) } else { State::Queued },
    );
    app.nexus.downloads.push(ModDownload { id: app.nexus.next, game_id, domain: domain.into(), mod_id, file_id, label, state, key: None, choices: None, reg });
}

/// Starts the next download (one at a time; Nexus asks for moderate use).
/// Free accounts: asks to open the next file's page when nothing waits.
fn pump(app: &mut App) -> Task<Message> {
    if app.nexus.account.is_none() {
        return Task::none();
    }
    if app.nexus.downloads.iter().any(|d| matches!(d.state, DlState::Downloading(_) | DlState::Installing)) {
        return Task::none();
    }
    if let Some(d) = app.nexus.downloads.iter().find(|d| d.state == DlState::Queued).cloned() {
        return start(app, d);
    }
    if app.nexus.ask_open.is_none()
        && let Some(d) = app.nexus.downloads.iter().find(|d| d.state == DlState::Browser)
    {
        let left = app.nexus.downloads.iter().filter(|d| d.state == DlState::Browser).count();
        let url = hearth_nexus::urls::file_page(&d.domain, d.mod_id, d.file_id);
        let q = format!(
            "Open {} on nexusmods.com in {}? Press \"Mod Manager Download\" there and Hearth does the rest.{}",
            d.label,
            app.nexus.browser_name(),
            if left > 1 { format!(" ({left} files to go)") } else { String::new() }
        );
        app.nexus.ask_open = Some((q, url));
    }
    Task::none()
}

fn link_arrived(app: &mut App, link: &str) -> Task<Message> {
    let parsed = match NxmLink::parse(link) {
        Ok(l) => l,
        Err(e) => {
            app.nexus.error = Some(e);
            return Task::none();
        }
    };
    let NxmLink::Mod { game, mod_id, file_id, key, expires, .. } = parsed else {
        app.nexus.error = Some("Collections: open the game in Hearth → Manage → Mods → Collections".into());
        return Task::none();
    };
    let keyed = key.zip(expires);
    if let Some(d) = app.nexus.downloads.iter_mut().find(|d| d.mod_id == mod_id && d.file_id == file_id && d.state == DlState::Browser) {
        d.key = keyed;
        d.state = DlState::Queued;
        app.nexus.ask_open = None;
        return pump(app);
    }
    // A link from browsing nexusmods.com directly: find the game first.
    let games = app.games.clone();
    let (paths, secrets) = (app.ctx.paths.clone(), app.ctx.secrets.clone());
    Task::perform(
        async move {
            let c = nexus::client(&secrets).map_err(|e| e.to_string())?;
            let id = nexus::library_game_for_domain(&paths, &c, &game, &games).await?;
            Ok::<_, String>((id, game, mod_id, file_id, keyed))
        },
        |r| match r {
            Ok((id, game, mod_id, file_id, keyed)) => m(Msg::LinkFor(id, game, mod_id, file_id, keyed)),
            Err(e) => m(Msg::LinkFailed(e)),
        },
    )
}

fn start(app: &mut App, d: ModDownload) -> Task<Message> {
    set_state(app, d.id, DlState::Downloading(0));
    let client = match nexus::client(&app.ctx.secrets) {
        Ok(c) => c,
        Err(e) => {
            set_state(app, d.id, DlState::Failed(e.to_string()));
            return Task::none();
        }
    };
    let downloads = app.ctx.paths.data_dir.join("mods").join(d.game_id.to_string()).join("downloads");
    let id = d.id;
    let stream = iced::stream::channel(16, async move |mut out: iced::futures::channel::mpsc::Sender<Message>| {
        use iced::futures::SinkExt;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<u8>();
        let mut last = 0u8;
        let mut progress = move |done: u64, total: Option<u64>| {
            let pct = total.map_or(0, |t| (done * 100 / t.max(1)) as u8);
            if pct != last {
                last = pct;
                let _ = tx.send(pct);
            }
        };
        // Links from the website only say "mod <id>": the mod's real name
        // names the mod (archive names are often just an id).
        if d.label.starts_with("mod ")
            && let Ok(name) = client.mod_name(&d.domain, d.mod_id).await
        {
            let _ = out.send(m(Msg::Named(id, name))).await;
        }
        let (k, e) = (d.key.as_ref().map(|x| x.0.clone()), d.key.as_ref().map(|x| x.1));
        let work = nexus::download_file(&client, &d.domain, d.mod_id, d.file_id, k.as_deref(), e, &downloads, &mut progress);
        tokio::pin!(work);
        let r = loop {
            tokio::select! {
                Some(p) = rx.recv() => { let _ = out.send(m(Msg::Progress(id, p))).await; }
                r = &mut work => break r,
            }
        };
        let _ = out.send(m(Msg::Downloaded(id, r))).await;
    });
    Task::run(stream, |x| x)
}

/// Unpacks a finished download as a mod, turns it on and deploys it
/// (FOMOD installers ask first, unless a collection gave the choices).
fn install(app: &mut App, id: u64, file: PathBuf) -> Task<Message> {
    let Some(d) = app.nexus.downloads.iter().find(|d| d.id == id).cloned() else { return Task::none() };
    set_state(app, id, DlState::Installing);
    let running = app.running.contains_key(&d.game_id);
    let Some(game) = app.game(d.game_id).cloned() else { return Task::none() };
    let (store, layout) = match crate::mods::for_game(&mut app.ctx.db, &app.ctx.paths, &app.ctx.config, &game) {
        Ok(x) => x,
        Err(e) => return Task::done(m(Msg::Installed(id, Err(e.to_string())))),
    };
    let name = Some(d.label.clone()).filter(|l| !l.starts_with("mod "));
    super::fomod::unpack_task(d.game_id, store.dir, layout, file, name, d.choices.clone(), super::fomod::Origin::Download(id), true, running)
}

/// nxm links from `hearth --nxm` while this window runs (one line each).
#[allow(clippy::ptr_arg)] // Subscription::run_with hands over `&PathBuf`.
pub fn listen(path: &PathBuf) -> impl iced::futures::Stream<Item = String> + use<> {
    let path = path.clone();
    iced::stream::channel(8, async move |mut out: iced::futures::channel::mpsc::Sender<String>| {
        use iced::futures::SinkExt;
        use tokio::io::AsyncBufReadExt;
        // A socket left by a crashed Hearth: nobody answers on it.
        if std::os::unix::net::UnixStream::connect(&path).is_err() {
            let _ = std::fs::remove_file(&path);
        }
        let Ok(listener) = tokio::net::UnixListener::bind(&path) else {
            tracing::info!("another Hearth handles nxm links ({})", path.display());
            return;
        };
        while let Ok((sock, _)) = listener.accept().await {
            let mut lines = tokio::io::BufReader::new(sock).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                if l.starts_with("nxm://") && out.send(l).await.is_err() {
                    return;
                }
            }
        }
    })
}

/// Desktop: the Nexus Mods card on the Accounts page.
pub fn card(app: &App) -> iced::Element<'_, Message> {
    use iced::widget::{button, column, container, row, text, text_input};
    let nx = &app.nexus;
    let browser = nx.browser_name().to_owned();
    let mut col = column![text("Nexus Mods").size(22)].spacing(10);
    match (&nx.account, nx.checking) {
        (Some(a), _) => {
            col = col.push(text(format!("Signed in as {}{}", a.name, if a.is_premium { " · Premium: downloads go straight into Hearth" } else { " · free account: press \"Mod Manager Download\" on the website" })));
            col = col.push(button("Sign out").style(button::secondary).on_press(m(Msg::SignOut)));
        }
        (None, true) => col = col.push(text("Checking your Nexus Mods key…")),
        (None, false) => {
            col = col.push(text(format!("Sign in to download mods from Nexus Mods inside Hearth. Your browser: {browser}.")).size(14));
            if !app.ctx.config.nexus.sso_application.is_empty() {
                col = col.push(button(text(format!("Sign in with Nexus Mods ({browser})"))).on_press(m(Msg::Sso)));
            }
            col = col.push(
                button(text(format!("Get my API key ({browser})")))
                    .style(button::secondary)
                    .on_press(m(Msg::AskOpen(format!("Open nexusmods.com in {browser} to copy your Personal API Key?"), hearth_nexus::urls::API_KEY_PAGE.into()))),
            );
            col = col.push(
                row![
                    text_input("Paste your API key", &nx.key_input).secure(true).on_input(|k| m(Msg::KeyInput(k))).on_submit(m(Msg::SaveKey(nx.key_input.clone()))),
                    button("Sign in").on_press(m(Msg::SaveKey(nx.key_input.clone()))),
                ]
                .spacing(8),
            );
        }
    }
    col = col.push(if nx.handler {
        iced::Element::from(text("✓ Hearth handles \"Mod Manager Download\" buttons on nexusmods.com").size(13))
    } else {
        button("Let Hearth handle \"Mod Manager Download\" buttons").style(button::secondary).on_press(m(Msg::RegisterHandler)).into()
    });
    if let Some(e) = &nx.error {
        col = col.push(text(e.clone()).style(text::danger).size(13));
    }
    container(col).padding(20).width(iced::Length::Fill).style(container::rounded_box).into()
}

/// Desktop: the "open your browser?" question and active downloads, shown
/// above every page.
pub fn banner(app: &App) -> Option<iced::Element<'_, Message>> {
    use iced::widget::{button, column, container, row, text};
    let nx = &app.nexus;
    let mut col = column![].spacing(6);
    let mut any = false;
    if let Some((q, _)) = &nx.ask_open {
        any = true;
        col = col.push(row![
            text(q.clone()).width(iced::Length::Fill),
            button(text(format!("Open {}", nx.browser_name()))).on_press(m(Msg::OpenConfirmed)),
            button("No").style(button::secondary).on_press(m(Msg::OpenCancelled)),
        ].spacing(8).align_y(iced::Alignment::Center));
    }
    if let Some(n) = &nx.note {
        any = true;
        col = col.push(text(n.clone()).size(13));
    }
    for d in nx.active() {
        any = true;
        let st = match d.state {
            DlState::Browser => "waiting for \"Mod Manager Download\"".to_owned(),
            DlState::Queued if nx.account.is_none() => "waiting for you to sign in to Nexus Mods (Accounts)".into(),
            DlState::Queued => "queued".into(),
            DlState::Downloading(p) => format!("{p}%"),
            DlState::Installing => "installing".into(),
            _ => String::new(),
        };
        col = col.push(text(format!("⬇ {}: {st}", d.label)).size(13));
    }
    any.then(|| container(col).padding(12).width(iced::Length::Fill).style(container::rounded_box).into())
}
