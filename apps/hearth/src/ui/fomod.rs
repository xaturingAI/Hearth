//! FOMOD installer choices (shared by the Desktop window and console mode).
//!
//! A mod archive with `fomod/ModuleConfig.xml` stops after unpacking; the
//! chooser shows its steps one by one (groups of options with their
//! descriptions and pictures), and "Install" builds the mod from the chosen
//! files. Saved choices (from a collection) are applied without asking when
//! they fit the installer.

use super::{App, Message};
use hearth_mods::fomod::{self, OptType, Selection};
use hearth_mods::{GameLayout, ModStore, PendingFomod, Unpacked};
use iced::Task;
use std::path::{Path, PathBuf};

/// Who asked for the install, to hand the result back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// A Nexus download (its id in the queue).
    Download(u64),
    /// Console Manage → Mods → install from Downloads.
    Hub,
    /// Desktop Mods page.
    Desktop,
}

#[derive(Debug, Clone)]
pub struct Chooser {
    pub game_id: i64,
    pub dir: PathBuf,
    pub layout: GameLayout,
    pub pending: PendingFomod,
    pub ctx: fomod::Context,
    pub sel: Selection,
    /// Position in the visible steps.
    pub at: usize,
    /// Focused row (options of the current step, all groups in order).
    pub focus: usize,
    pub origin: Origin,
    /// Turn the mod on (and deploy when the game is not running) after.
    pub enable: bool,
    pub busy: bool,
    pub error: Option<String>,
    /// Picture per option, found once (case-insensitive paths).
    images: Vec<Vec<Vec<Option<PathBuf>>>>,
}

impl Chooser {
    fn new(game_id: i64, dir: PathBuf, layout: GameLayout, pending: PendingFomod, ctx: fomod::Context, origin: Origin, enable: bool) -> Chooser {
        let sel = pending.installer.defaults(&ctx);
        let root = pending.root.clone();
        let images = pending
            .installer
            .steps
            .iter()
            .map(|s| s.groups.iter().map(|g| g.options.iter().map(|o| image_path(&root, o.image.as_deref())).collect()).collect())
            .collect();
        Chooser { game_id, dir, layout, pending, ctx, sel, at: 0, focus: 0, origin, enable, busy: false, error: None, images }
    }

    pub fn steps(&self) -> Vec<usize> {
        self.pending.installer.visible_steps(&self.sel, &self.ctx)
    }

    /// Index of the current step in `installer.steps`.
    pub fn step(&self) -> Option<usize> {
        self.steps().get(self.at).copied()
    }

    pub fn is_last(&self) -> bool {
        self.at + 1 >= self.steps().len()
    }

    /// (group, option) for every row of the current step.
    pub fn rows(&self) -> Vec<(usize, usize)> {
        let Some(si) = self.step() else { return Vec::new() };
        self.pending.installer.steps[si].groups.iter().enumerate().flat_map(|(gi, g)| (0..g.options.len()).map(move |oi| (gi, oi))).collect()
    }

    /// The type of an option now (Required, NotUsable, ...).
    pub fn kind(&self, si: usize, gi: usize, oi: usize) -> OptType {
        let flags = self.pending.installer.flags(&self.sel, &self.ctx, si);
        self.pending.installer.opt_type(&self.pending.installer.steps[si].groups[gi].options[oi], &flags, &self.ctx)
    }

    pub fn picked(&self, si: usize, gi: usize, oi: usize) -> bool {
        self.sel[si][gi][oi]
    }

    pub fn image(&self, si: usize, gi: usize, oi: usize) -> Option<&Path> {
        self.images.get(si)?.get(gi)?.get(oi)?.as_deref()
    }

    /// The module's own picture (shown when an option has none).
    pub fn module_image(&self) -> Option<PathBuf> {
        image_path(&self.pending.root, self.pending.installer.image.as_deref())
    }
}

fn image_path(root: &Path, rel: Option<&str>) -> Option<PathBuf> {
    let rel = rel?.replace('\\', "/");
    fomod::resolve_ci(root, &rel).filter(|p| p.is_file())
}

#[derive(Debug, Clone)]
pub enum Msg {
    Open(Box<Chooser>),
    Up,
    Down,
    /// Select/unselect the focused option.
    Toggle,
    /// Mouse: focus a row and toggle it.
    Pick(usize),
    Next,
    Prev,
    Cancel,
    Finished(Origin, Result<String, String>),
}

/// What unpacking produced: a finished install, or a chooser to show.
pub enum Outcome {
    Done(String),
    Ask(Box<Chooser>),
}

/// Unpacks an archive for a game's mods on a worker thread. Plain mods
/// (and FOMODs whose saved `choices` fit) finish right away; other FOMODs
/// open the chooser. `enable` turns the mod on and deploys it unless the
/// game is running.
#[allow(clippy::too_many_arguments)]
pub fn unpack_task(
    game_id: i64,
    dir: PathBuf,
    layout: GameLayout,
    archive: PathBuf,
    name: Option<String>,
    choices: Option<serde_json::Value>,
    origin: Origin,
    enable: bool,
    running: bool,
) -> Task<Message> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || -> Result<Outcome, String> {
                let store = ModStore::open(dir.clone()).map_err(|e| e.to_string())?;
                match store.unpack(&archive, name.as_deref(), &layout.target).map_err(|e| e.to_string())? {
                    Unpacked::Ready(m) => finish(&store, &layout, m, enable, running).map(Outcome::Done),
                    Unpacked::Fomod(p) => {
                        let ctx = store.fomod_context(&layout);
                        let mut c = Chooser::new(game_id, dir, layout.clone(), *p, ctx, origin, enable);
                        if let Some(saved) = &choices
                            && c.pending.installer.apply_choices(&mut c.sel, &c.ctx, saved) > 0
                        {
                            let m = store.finish_fomod(c.pending, &c.sel, &c.ctx).map_err(|e| e.to_string())?;
                            return finish(&store, &layout, m, enable, running).map(|s| Outcome::Done(format!("{s} (collection's installer choices)")));
                        }
                        Ok(Outcome::Ask(Box::new(c)))
                    }
                }
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()))
        },
        move |r| match r {
            Ok(Outcome::Ask(c)) => Message::Fomod(Msg::Open(c)),
            Ok(Outcome::Done(s)) => reply(origin, Ok(s)),
            Err(e) => reply(origin, Err(e)),
        },
    )
}

fn finish(store: &ModStore, layout: &GameLayout, m: hearth_mods::Mod, enable: bool, running: bool) -> Result<String, String> {
    if !enable {
        return Ok(format!("{} installed (off): turn it on in the mod list", m.name));
    }
    store.set_enabled(&m.id, true).map_err(|e| e.to_string())?;
    if running {
        return Ok(format!("{} installed; it goes into the game when you quit it", m.name));
    }
    store.deploy(layout).map_err(|e| e.to_string())?;
    let extra = crate::loaders::after_install(&store.dir, layout, &m).map(|s| format!(". {s}")).unwrap_or_default();
    Ok(format!("{} installed and on{extra}", m.name))
}

/// Hands an install result back to whoever started it.
fn reply(origin: Origin, r: Result<String, String>) -> Message {
    match origin {
        Origin::Download(id) => Message::Nexus(super::nexus::Msg::Installed(id, r)),
        Origin::Hub => Message::Console(super::console::Msg::Hub(super::console::hub::HubMsg::ModsDone(r))),
        Origin::Desktop => Message::Mods(super::mods::Msg::Done(r)),
    }
}

pub fn update(app: &mut App, msg: Msg) -> Task<Message> {
    if let Msg::Open(c) = msg {
        if c.origin == Origin::Hub
            && let Some(h) = app.console.as_mut().and_then(|c| c.hub.as_mut())
        {
            h.busy = None;
        }
        app.fomod.push(*c);
        return Task::none();
    }
    if let Msg::Finished(origin, r) = msg {
        if !app.fomod.is_empty() {
            app.fomod.remove(0);
        }
        return Task::done(reply(origin, r));
    }
    let running = app.fomod.first().is_some_and(|c| app.running.contains_key(&c.game_id));
    let Some(c) = app.fomod.first_mut() else { return Task::none() };
    if c.busy {
        return Task::none();
    }
    let rows = c.rows();
    match msg {
        Msg::Up => c.focus = c.focus.saturating_sub(1),
        Msg::Down => c.focus = (c.focus + 1).min(rows.len().saturating_sub(1)),
        Msg::Pick(i) => {
            c.focus = i;
            return update(app, Msg::Toggle);
        }
        Msg::Toggle => {
            if let (Some(si), Some(&(gi, oi))) = (c.step(), rows.get(c.focus)) {
                let inst = c.pending.installer.clone();
                if !inst.toggle(&mut c.sel, &c.ctx, si, gi, oi) {
                    c.error = Some(why_not(c, si, gi, oi));
                } else {
                    c.error = None;
                }
            }
        }
        Msg::Prev => {
            c.error = None;
            if c.at > 0 {
                c.at -= 1;
                c.focus = 0;
            }
        }
        Msg::Next => {
            c.error = None;
            if !c.is_last() {
                c.at += 1;
                c.focus = 0;
                return Task::none();
            }
            c.busy = true;
            let c = c.clone();
            let origin = c.origin;
            return Task::perform(
                async move {
                    tokio::task::spawn_blocking(move || {
                        let store = ModStore::open(c.dir.clone()).map_err(|e| e.to_string())?;
                        let m = store.finish_fomod(c.pending, &c.sel, &c.ctx).map_err(|e| e.to_string())?;
                        finish(&store, &c.layout, m, c.enable, running)
                    })
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()))
                },
                move |r| Message::Fomod(Msg::Finished(origin, r)),
            );
        }
        Msg::Cancel => {
            let c = app.fomod.remove(0);
            let name = c.pending.name.clone();
            if let Ok(store) = ModStore::open(c.dir.clone()) {
                store.abandon(c.pending);
            }
            return Task::done(reply(c.origin, Err(format!("{name}: install cancelled"))));
        }
        Msg::Open(_) | Msg::Finished(..) => {}
    }
    Task::none()
}

fn why_not(c: &Chooser, si: usize, gi: usize, oi: usize) -> String {
    let g = &c.pending.installer.steps[si].groups[gi];
    match (c.kind(si, gi, oi), c.picked(si, gi, oi)) {
        (OptType::NotUsable, false) => "This option cannot be used with your game or the mods you have.".into(),
        (OptType::Required, true) => "This option is required.".into(),
        _ => format!("{}: {}.", g.name, g.kind.hint()),
    }
}

/// Controller/keyboard in console mode.
pub fn act(app: &mut App, a: super::console::Action) -> Task<Message> {
    use super::console::Action;
    let first = app.fomod.first().is_some_and(|c| c.at == 0);
    update(
        app,
        match a {
            Action::Up => Msg::Up,
            Action::Down => Msg::Down,
            Action::Confirm => Msg::Toggle,
            Action::Right | Action::PageRight => Msg::Next,
            Action::Left | Action::PageLeft => Msg::Prev,
            Action::Back if first => Msg::Cancel,
            Action::Back => Msg::Prev,
            _ => return Task::none(),
        },
    )
}

/// Row text: marker, name and a tag for special types.
pub fn row_label(c: &Chooser, si: usize, gi: usize, oi: usize) -> String {
    let g = &c.pending.installer.steps[si].groups[gi];
    let o = &g.options[oi];
    let on = c.picked(si, gi, oi);
    let radio = matches!(g.kind, fomod::GroupKind::ExactlyOne | fomod::GroupKind::AtMostOne);
    let mark = match (radio, on) {
        (true, true) => "(•)",
        (true, false) => "( )",
        (false, true) => "[x]",
        (false, false) => "[ ]",
    };
    let tag = match c.kind(si, gi, oi) {
        OptType::Required => "  · required",
        OptType::Recommended => "  · recommended",
        OptType::NotUsable => "  · not usable",
        OptType::CouldBeUsable => "  · may not work",
        OptType::Optional => "",
    };
    format!("{mark}  {}{tag}", o.name)
}

/// The Desktop window's chooser page.
pub fn view<'a>(app: &'a App, c: &'a Chooser) -> iced::Element<'a, Message> {
    use iced::widget::{Space, button, column, container, image, row, scrollable, text};
    use iced::{Length, widget::rule};
    let title = app.game(c.game_id).map(|g| g.title.as_str()).unwrap_or("game");
    let steps = c.steps();
    let mut col = column![
        text(format!("Install {} for {title}", c.pending.name)).size(24),
        text(match c.step() {
            Some(si) => format!("Step {} of {}: {}", c.at + 1, steps.len(), c.pending.installer.steps[si].name),
            None => "This installer has no choices.".into(),
        })
        .size(15),
    ]
    .spacing(8);
    let mut list = column![].spacing(4);
    let rows = c.rows();
    let mut last_group = usize::MAX;
    if let Some(si) = c.step() {
        for (i, &(gi, oi)) in rows.iter().enumerate() {
            let g = &c.pending.installer.steps[si].groups[gi];
            if gi != last_group {
                last_group = gi;
                list = list.push(Space::new().height(6));
                list = list.push(text(format!("{} ({})", g.name, g.kind.hint())).size(14));
            }
            let usable = c.kind(si, gi, oi) != OptType::NotUsable;
            list = list.push(
                button(text(row_label(c, si, gi, oi)).size(15))
                    .width(Length::Fill)
                    .style(if i == c.focus { button::primary } else { button::text })
                    .on_press_maybe((usable || c.picked(si, gi, oi)).then_some(Message::Fomod(Msg::Pick(i)))),
            );
        }
    }
    let mut detail = column![].spacing(8).width(Length::FillPortion(2));
    if let (Some(si), Some(&(gi, oi))) = (c.step(), rows.get(c.focus)) {
        let o = &c.pending.installer.steps[si].groups[gi].options[oi];
        if let Some(p) = c.image(si, gi, oi).map(Path::to_path_buf).or_else(|| c.module_image()) {
            detail = detail.push(image(image::Handle::from_path(p)).width(Length::Fill).height(240));
        }
        detail = detail.push(text(o.name.clone()).size(18));
        detail = detail.push(text(if o.description.is_empty() { "No description.".to_owned() } else { o.description.clone() }).size(14));
    }
    col = col.push(row![scrollable(list).width(Length::FillPortion(3)).height(Length::Fill), rule::vertical(1), scrollable(detail).height(Length::Fill)].spacing(16).height(Length::Fill));
    if let Some(e) = &c.error {
        col = col.push(text(e.clone()).size(14).color(iced::Color::from_rgb(0.9, 0.4, 0.3)));
    }
    let next = if c.is_last() { "Install" } else { "Next" };
    let busy = c.busy;
    col = col.push(
        row![
            button(text("Cancel")).style(button::secondary).on_press_maybe((!busy).then_some(Message::Fomod(Msg::Cancel))),
            Space::new().width(Length::Fill),
            button(text("Back")).style(button::secondary).on_press_maybe((c.at > 0 && !busy).then_some(Message::Fomod(Msg::Prev))),
            button(text(if busy { "Installing…" } else { next })).style(button::primary).on_press_maybe((!busy).then_some(Message::Fomod(Msg::Next))),
        ]
        .spacing(10),
    );
    if app.fomod.len() > 1 {
        col = col.push(text(format!("{} more installers wait after this one", app.fomod.len() - 1)).size(12));
    }
    container(col).padding(24).width(Length::Fill).height(Length::Fill).into()
}
