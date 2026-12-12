//! Wine tools page (Desktop window): a game's prefix, Wine's own tools,
//! and winetricks verbs to install (a built-in winetricks/protontricks).

use super::{App, Message, Page, Pick};
use crate::tricks::{GameWine, Job};
use hearth_runners::tricks::{self, Tool, Verb};
use iced::widget::{button, checkbox, column, container, row, scrollable, space, text, text_input};
use iced::{Alignment, Element, Length, Task};
use std::path::PathBuf;

/// Rows shown at once; a search narrows the rest.
const SHOWN: usize = 150;
/// Output lines kept on screen (all of it is in the log file).
const OUTPUT: usize = 14;
const CATEGORIES: [&str; 6] = ["dlls", "fonts", "settings", "apps", "benchmarks", "prefix"];

pub struct Tricks {
    pub game_id: i64,
    wine: Result<GameWine, String>,
    verbs: Option<Result<Vec<Verb>, String>>,
    installed: Vec<String>,
    search: String,
    category: Option<&'static str>,
    selected: Vec<String>,
    /// What runs now (one job at a time per page).
    running: Option<String>,
    output: Vec<String>,
    result: Option<Result<String, String>>,
}

impl Tricks {
    pub fn installed(&self) -> &[String] {
        &self.installed
    }
    pub fn wine(&self) -> Result<&GameWine, &str> {
        self.wine.as_ref().map_err(String::as_str)
    }
    /// What runs now, the last result, and the newest output lines.
    pub fn status(&self) -> (Option<&str>, Option<&Result<String, String>>, &[String]) {
        (self.running.as_deref(), self.result.as_ref(), &self.output)
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    Verbs(Result<Vec<Verb>, String>),
    Search(String),
    Category(Option<&'static str>),
    Toggle(String, bool),
    Install,
    Tool(Tool),
    PickProgram,
    Line(String),
    Done(String, Result<Option<i32>, String>),
}

/// Opens the page for `id`: finds its prefix and loads the verb list.
pub fn open(app: &mut App, id: i64) -> Task<Message> {
    let wine = match app.game(id).cloned() {
        Some(g) => crate::tricks::for_game(&mut app.ctx.db, &app.ctx.paths, &app.ctx.config, &g).map_err(|e| e.to_string()),
        None => Err("game not found".into()),
    };
    let installed = wine.as_ref().map(|w| tricks::installed(&w.pfx)).unwrap_or_default();
    let tools = wine.as_ref().ok().map(|w| w.tools.clone());
    app.tricks = Some(Tricks {
        game_id: id,
        wine,
        verbs: None,
        installed,
        search: String::new(),
        category: Some("dlls"),
        selected: Vec::new(),
        running: None,
        output: Vec::new(),
        result: None,
    });
    let Some(tools) = tools else { return Task::none() };
    let paths = app.ctx.paths.clone();
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || crate::tricks::verbs(&paths, &tools).map_err(|e| e.to_string()))
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
        },
        |r| Message::Tricks(Msg::Verbs(r)),
    )
}

pub fn update(app: &mut App, m: Msg) -> Task<Message> {
    let game_running = app.tricks.as_ref().is_some_and(|t| app.running.contains_key(&t.game_id));
    let Some(t) = app.tricks.as_mut() else { return Task::none() };
    match m {
        Msg::Verbs(r) => t.verbs = Some(r),
        Msg::Search(s) => t.search = s,
        Msg::Category(c) => t.category = c,
        Msg::Toggle(v, on) => {
            t.selected.retain(|x| *x != v);
            if on {
                t.selected.push(v);
            }
        }
        Msg::Install => {
            let verbs = std::mem::take(&mut t.selected);
            return start(t, game_running, Job::Install(verbs));
        }
        Msg::Tool(tool) => return start(t, game_running, Job::Tool(tool)),
        Msg::PickProgram => {
            let id = t.game_id;
            return Task::perform(
                async move {
                    rfd::AsyncFileDialog::new()
                        .add_filter("Windows programs", &["exe", "msi", "bat", "EXE", "MSI"])
                        .pick_file()
                        .await
                        .map(|h| h.path().to_path_buf())
                },
                move |p| Message::Picked(Pick::TricksRun(id), p),
            );
        }
        Msg::Line(l) => {
            t.output.push(l);
            let extra = t.output.len().saturating_sub(OUTPUT);
            t.output.drain(..extra);
        }
        Msg::Done(what, r) => {
            t.running = None;
            t.result = Some(match r {
                Ok(Some(0)) => Ok(format!("{what}: done")),
                Ok(code) => Err(format!("{what}: exit code {code:?}; see the log {}", crate::tricks::log_file(t.game_id).display())),
                Err(e) => Err(format!("{what}: {e}")),
            });
            if let Ok(w) = &t.wine {
                t.installed = tricks::installed(&w.pfx);
            }
        }
    }
    Task::none()
}

/// The file picker's answer for "Run a program".
pub fn picked(app: &mut App, id: i64, path: PathBuf) -> Task<Message> {
    if app.tricks.as_ref().is_some_and(|t| t.game_id == id) {
        return update(app, Msg::Tool(Tool::Run(path)));
    }
    Task::none()
}

fn start(t: &mut Tricks, game_running: bool, job: Job) -> Task<Message> {
    if t.running.is_some() {
        return Task::none();
    }
    let Ok(wine) = t.wine.clone() else { return Task::none() };
    // Changing a prefix under a running game breaks it; stopping is fine.
    if game_running && job != Job::Tool(Tool::Kill) {
        t.result = Some(Err("The game is running. Stop it first, then change its prefix.".into()));
        return Task::none();
    }
    if let Job::Install(v) = &job
        && v.is_empty()
    {
        return Task::none();
    }
    let what = job.describe();
    t.running = Some(what.clone());
    t.result = None;
    t.output.clear();
    let id = t.game_id;
    let stream = iced::stream::channel(64, async move |mut out: iced::futures::channel::mpsc::Sender<Message>| {
        use iced::futures::SinkExt;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let work = crate::tricks::run(id, wine, job, tx);
        tokio::pin!(work);
        let r = loop {
            tokio::select! {
                Some(l) = rx.recv() => { let _ = out.send(Message::Tricks(Msg::Line(l))).await; }
                r = &mut work => {
                    while let Ok(l) = rx.try_recv() {
                        let _ = out.send(Message::Tricks(Msg::Line(l))).await;
                    }
                    break r.map_err(|e| e.to_string());
                }
            }
        };
        let _ = out.send(Message::Tricks(Msg::Done(what, r))).await;
    });
    Task::run(stream, |m| m)
}

fn matches(v: &Verb, t: &Tricks) -> bool {
    let word = t.search.trim().to_lowercase();
    if !word.is_empty() {
        return v.name.to_lowercase().contains(&word) || v.title.to_lowercase().contains(&word);
    }
    t.category.is_none_or(|c| v.category == c)
}

pub fn view<'a>(app: &'a App, t: &'a Tricks) -> Element<'a, Message> {
    let title = app.game(t.game_id).map(|g| g.title.as_str()).unwrap_or("Game");
    let back = button("← Back").style(button::text).on_press(Message::Nav(Page::Game(t.game_id)));
    let mut col = column![back, text(format!("Wine tools: {title}")).size(26)].spacing(12);
    let wine = match &t.wine {
        Ok(w) => w,
        Err(e) => return container(col.push(text(e.clone()))).padding(32).into(),
    };
    col = col.push(text(format!("Prefix: {}", wine.pfx.display())).size(13));
    col = col.push(text(format!("Wine: {} ({})", wine.tools.wine.display(), wine.runner)).size(13));
    if !wine.exists() {
        col = col.push(text(if wine.proton {
            "This prefix does not exist yet. Start the game once so Proton creates it, then come back."
        } else {
            "This prefix does not exist yet. Running an installer creates it."
        }));
    }

    let busy = t.running.is_some();
    let tool = |label: &'static str, msg: Msg| {
        button(text(label).size(14)).style(button::secondary).on_press_maybe((!busy).then(|| Message::Tricks(msg)))
    };
    col = col.push(
        row![
            tool(Tool::Winecfg.label(), Msg::Tool(Tool::Winecfg)),
            tool(Tool::Regedit.label(), Msg::Tool(Tool::Regedit)),
            tool(Tool::Control.label(), Msg::Tool(Tool::Control)),
            tool(Tool::Explorer.label(), Msg::Tool(Tool::Explorer)),
            tool("Run a program…", Msg::PickProgram),
            tool(Tool::Kill.label(), Msg::Tool(Tool::Kill)),
        ]
        .spacing(8)
        .wrap(),
    );
    col = col.push(text(if t.installed.is_empty() {
        "Installed with winetricks: nothing yet".to_owned()
    } else {
        format!("Installed with winetricks: {}", t.installed.join(", "))
    }));

    // Status of the running/last job and its newest output.
    if let Some(what) = &t.running {
        col = col.push(text(format!("Running {what}…")).size(16));
    }
    match &t.result {
        Some(Ok(m)) => col = col.push(text(m.clone()).style(text::success)),
        Some(Err(m)) => col = col.push(text(m.clone()).style(text::danger)),
        None => {}
    }
    if !t.output.is_empty() {
        let lines = column(t.output.iter().map(|l| text(l.clone()).size(12).font(iced::Font::MONOSPACE).into()));
        col = col.push(container(lines).padding(10).width(Length::Fill).style(container::dark));
    }

    // Verb list.
    let mut cats = row![].spacing(6);
    for c in [None].into_iter().chain(CATEGORIES.iter().map(|c| Some(*c))) {
        let label = c.unwrap_or("all");
        cats = cats.push(
            button(text(label).size(13))
                .style(if t.category == c { button::primary } else { button::secondary })
                .on_press(Message::Tricks(Msg::Category(c))),
        );
    }
    let install_label = match t.selected.len() {
        0 => "Install selected".to_owned(),
        n => format!("Install {n} selected"),
    };
    let can_install = !busy && !t.selected.is_empty() && (wine.exists() || !wine.proton);
    col = col.push(
        row![
            text_input("Search verbs (vcrun, corefonts, d3dx9…)", &t.search).on_input(|s| Message::Tricks(Msg::Search(s))).width(320),
            cats,
            space::horizontal(),
            button(text(install_label)).style(button::success).on_press_maybe(can_install.then_some(Message::Tricks(Msg::Install))),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    );
    let list: Element<'a, Message> = match &t.verbs {
        None => text("Reading the winetricks verb list…").into(),
        Some(Err(e)) => text(e.clone()).style(text::danger).into(),
        Some(Ok(verbs)) => {
            // Proton puts its own DXVK/VKD3D into the prefix at every launch,
            // so those ~170 verbs are hidden for Proton prefixes.
            let hidden = |v: &&Verb| wine.proton && tricks::proton_managed(&v.name).is_some();
            let shown: Vec<&Verb> = verbs.iter().filter(|v| matches(v, t)).filter(|v| !hidden(v)).collect();
            let mut rows = column![].spacing(2);
            if wine.proton && verbs.iter().any(|v| matches(v, t) && hidden(&v)) {
                rows = rows.push(text("DXVK and VKD3D verbs are hidden: Proton installs its own at every launch.").size(13));
            }
            for v in shown.iter().take(SHOWN) {
                let done = t.installed.contains(&v.name);
                let on = t.selected.contains(&v.name);
                let name = v.name.clone();
                let mut check = checkbox(on || done).label(v.name.clone());
                if !done {
                    check = check.on_toggle(move |b| Message::Tricks(Msg::Toggle(name.clone(), b)));
                }
                let mut note = v.title.clone();
                if v.downloads {
                    note.push_str("  · downloads");
                }
                rows = rows.push(row![container(check).width(240), text(note).size(13)].spacing(12).align_y(Alignment::Center));
            }
            if shown.len() > SHOWN {
                rows = rows.push(text(format!("…and {} more: search to narrow the list", shown.len() - SHOWN)).size(13));
            }
            if shown.is_empty() {
                rows = rows.push(text("No verb matches."));
            }
            rows.into()
        }
    };
    col = col.push(list);
    // Own id: a fresh scroll position, not the library page's.
    scrollable(container(col).padding(32).width(Length::Fill)).id("tricks-page").into()
}
