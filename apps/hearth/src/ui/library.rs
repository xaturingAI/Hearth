//! Library page (grid and list) and the Mini window list.

use super::{App, Message, Page, steam};
use hearth_core::library::GameRow;
use hearth_core::models::{Category, ProviderId};
use iced::widget::{button, column, container, grid, image, pick_list, row, scrollable, space, stack, text, text_input};
use iced::{Alignment, Background, Border, Color, ContentFit, Element, Length, Task};
use std::collections::HashMap;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Show {
    #[default]
    Games,
    Installed,
    Favorites,
    AppsAndTools,
    /// Epic's Unreal Engine content (only offered when shown in settings).
    Unreal,
    All,
    /// Entries the player hid (to show them again).
    Hidden,
}

impl Show {
    const ALL: [Show; 7] = [Show::Games, Show::Installed, Show::Favorites, Show::AppsAndTools, Show::Unreal, Show::All, Show::Hidden];

    /// The filters to offer: "Unreal Engine" only while that content is shown.
    fn offered(show_unreal: bool) -> Vec<Show> {
        Show::ALL.into_iter().filter(|s| *s != Show::Unreal || show_unreal).collect()
    }

    fn keeps(self, g: &GameRow, show_unreal: bool) -> bool {
        if g.is_engine_content() && !show_unreal {
            return false;
        }
        let game_like = matches!(g.category, Category::Game);
        match self {
            Show::Unreal => g.is_engine_content(),
            // Hidden entries are not in the list at all; the view shows
            // them from `App::hidden`.
            Show::Hidden => false,
            Show::Games => game_like,
            Show::Installed => g.install.is_some(),
            Show::Favorites => g.favorite,
            Show::AppsAndTools => !game_like,
            Show::All => true,
        }
    }
}

impl fmt::Display for Show {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Show::Games => "Games",
            Show::Installed => "Installed",
            Show::Favorites => "Favorites",
            Show::AppsAndTools => "Apps and tools",
            Show::Unreal => "Unreal Engine & Fab",
            Show::All => "Everything",
            Show::Hidden => "Hidden",
        })
    }
}

/// Which store's games to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Store {
    #[default]
    All,
    Steam,
    Epic,
    Added,
}

impl Store {
    const ALL: [Store; 4] = [Store::All, Store::Steam, Store::Epic, Store::Added];

    fn keeps(self, g: &GameRow) -> bool {
        match self {
            Store::All => true,
            Store::Steam => g.provider == ProviderId::Steam,
            Store::Epic => g.provider == ProviderId::Epic,
            Store::Added => g.provider == ProviderId::Local,
        }
    }
}

impl fmt::Display for Store {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Store::All => "All stores",
            Store::Steam => "Steam",
            Store::Epic => "Epic Games",
            Store::Added => "Added by you",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Title,
    Recent,
    Playtime,
}

impl Sort {
    const ALL: [Sort; 3] = [Sort::Title, Sort::Recent, Sort::Playtime];
}

impl fmt::Display for Sort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Sort::Title => "Title",
            Sort::Recent => "Recently played",
            Sort::Playtime => "Playtime",
        })
    }
}

#[derive(Debug, Default)]
pub struct LibraryView {
    search: String,
    show: Show,
    store: Store,
    sort: Sort,
    list: bool,
}

/// Library settings that shape what is listed (from the config).
#[derive(Debug, Clone, Copy, Default)]
pub struct Shown {
    pub unreal: bool,
    pub duplicates: bool,
}

impl Shown {
    pub fn from(c: &hearth_core::Config) -> Self {
        Shown { unreal: c.library.show_unreal_engine, duplicates: c.library.show_duplicates }
    }
}

impl LibraryView {
    pub fn for_store(store: Store) -> Self {
        Self { store, list: true, ..Self::default() }
    }

    pub fn showing(show: Show) -> Self {
        Self { show, list: true, ..Self::default() }
    }

    pub fn list_mode() -> Self {
        Self { list: true, ..Self::default() }
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    Search(String),
    Show(Show),
    Sort(Sort),
    ToggleList,
    Favorite(i64, bool),
    /// Show or hide Epic's Unreal Engine content (saved in the config).
    ShowUnreal(bool),
    Store(Store),
    /// Show a hidden entry again.
    Unhide(i64),
    /// Show every copy of games owned on two stores (saved in the config).
    ShowDuplicates(bool),
}

pub fn update(app: &mut App, m: Msg) -> Task<Message> {
    match m {
        Msg::Search(s) => app.lib.search = s,
        Msg::Show(s) => app.lib.show = s,
        Msg::Sort(s) => app.lib.sort = s,
        Msg::Store(s) => app.lib.store = s,
        Msg::Unhide(id) => {
            if let Err(e) = app.ctx.db.set_hidden(id, false) {
                tracing::warn!("unhide: {e}");
            }
            app.reload();
        }
        Msg::ShowDuplicates(on) => {
            app.ctx.config.library.show_duplicates = on;
            if let Err(e) = app.ctx.save_config() {
                tracing::warn!("saving config: {e}");
            }
        }
        Msg::ToggleList => app.lib.list = !app.lib.list,
        Msg::ShowUnreal(on) => {
            app.ctx.config.library.show_unreal_engine = on;
            if let Err(e) = app.ctx.save_config() {
                tracing::warn!("saving config: {e}");
            }
            if !on && app.lib.show == Show::Unreal {
                app.lib.show = Show::AppsAndTools;
            }
        }
        Msg::Favorite(id, on) => {
            if let Err(e) = app.ctx.db.set_favorite(id, on) {
                tracing::warn!("favorite: {e}");
            }
            app.reload();
        }
    }
    Task::none()
}

/// Entries matching the search and filter, in the chosen order.
/// With "All stores", a game owned on two stores is listed once unless
/// the user asked to see every copy.
fn visible<'a>(games: &'a [GameRow], v: &LibraryView, shown: Shown) -> Vec<&'a GameRow> {
    let needle = v.search.trim().to_lowercase();
    let mut out: Vec<&GameRow> = games
        .iter()
        .filter(|g| v.show.keeps(g, shown.unreal))
        .filter(|g| v.store.keeps(g))
        .filter(|g| needle.is_empty() || g.title.to_lowercase().contains(&needle))
        .collect();
    if v.store == Store::All && !shown.duplicates {
        out = hearth_core::library::one_per_title(out);
    }
    match v.sort {
        Sort::Title => {} // the database returns title order
        Sort::Recent => out.sort_by_key(|g| std::cmp::Reverse(g.last_played.unwrap_or(0))),
        Sort::Playtime => out.sort_by_key(|g| std::cmp::Reverse(g.playtime_minutes)),
    }
    out
}

pub fn playtime(minutes: u32) -> String {
    match minutes {
        0 => String::new(),
        m if m < 60 => format!("{m} min"),
        m => format!("{:.1} h", m as f64 / 60.0),
    }
}

/// A stable colour per title for generated placeholders.
fn placeholder_color(seed: &str) -> Color {
    let h = seed.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    let hue = (h % 360) as f32;
    // HSL(hue, 35%, 28%) -> RGB, muted so white text stays readable.
    let (s, l) = (0.35f32, 0.28f32);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((hue / 60.0) % 2.0 - 1.0).abs());
    let (r, g, b) = match (hue / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    Color::from_rgb(r + m, g + m, b + m)
}

/// Capsule art (greyed out when not installed), or a generated card with
/// the title.
fn capsule<'a>(app: &'a App, g: &'a GameRow) -> Element<'a, Message> {
    match &g.art.capsule {
        Some(p) => {
            let (path, opacity) = app.art_for(g, p);
            image(image::Handle::from_path(path))
                .width(Length::Fill)
                .height(Length::Fill)
                .content_fit(ContentFit::Cover)
                .border_radius(6)
                .opacity(opacity)
                .into()
        }
        None => {
            let mut bg = placeholder_color(&g.title);
            if !g.installed_here() {
                // Same idea as the grey art: no colour when not installed.
                let l = 0.3 * bg.r + 0.59 * bg.g + 0.11 * bg.b;
                bg = Color::from_rgb(l, l, l);
            }
            container(text(&g.title).size(16).align_x(Alignment::Center))
                .center(Length::Fill)
                .padding(10)
                .style(move |_| container::Style {
                    background: Some(Background::Color(bg)),
                    border: Border { radius: 6.0.into(), ..Border::default() },
                    text_color: Some(Color::WHITE),
                    ..container::Style::default()
                })
                .into()
        }
    }
}

fn badge<'a>(label: &'a str, color: Color) -> Element<'a, Message> {
    container(text(label).size(11))
        .padding([2, 6])
        .style(move |_| container::Style {
            background: Some(Background::Color(color)),
            border: Border { radius: 4.0.into(), ..Border::default() },
            text_color: Some(Color::WHITE),
            ..container::Style::default()
        })
        .into()
}

fn install_badge(g: &GameRow) -> Option<Element<'_, Message>> {
    match &g.install {
        Some(i) if i.offline => Some(badge("Drive offline", Color::from_rgb(0.45, 0.35, 0.15))),
        Some(_) => Some(badge("Installed", Color::from_rgb(0.15, 0.45, 0.25))),
        None => None,
    }
}

fn store_label(p: ProviderId) -> &'static str {
    match p {
        ProviderId::Steam => "Steam",
        ProviderId::Epic => "Epic",
        ProviderId::Gog => "GOG",
        ProviderId::Local => "Local",
    }
}

/// "Also on Epic" for a game owned on other stores too.
fn also_on(also: &HashMap<i64, Vec<ProviderId>>, g: &GameRow) -> Option<String> {
    let others = also.get(&g.id)?;
    Some(format!("Also on {}", others.iter().map(|p| store_label(*p)).collect::<Vec<_>>().join(", ")))
}

fn tile<'a>(app: &'a App, g: &'a GameRow, also: &HashMap<i64, Vec<ProviderId>>) -> Element<'a, Message> {
    let mut overlay = column![].padding(6);
    if let Some(b) = install_badge(g) {
        overlay = overlay.push(b);
    }
    let art = stack![capsule(app, g), overlay].width(Length::Fill).height(Length::Fill);
    let sub = playtime(g.playtime_minutes);
    // Long titles wrap to a second line inside the tile (never into the
    // next one); the two-line box keeps every tile the same height.
    let title = container(text(&g.title).size(13).wrapping(text::Wrapping::WordOrGlyph).width(Length::Fill)).height(36).width(Length::Fill).clip(true);
    let sub = if let Some(t) = g.tag.as_deref() {
        hearth_core::library::tag_label(t).to_owned()
    } else {
        match also_on(also, g) {
            Some(a) if sub.is_empty() => format!("{} · {a}", store_label(g.provider)),
            Some(a) => format!("{sub} · {a}"),
            None => sub,
        }
    };
    let body = column![art, title, text(sub).size(11).style(text::secondary)].spacing(4);
    button(body).padding(4).style(button::text).on_press(Message::Nav(Page::Game(g.id))).into()
}

/// Small icon (greyed out when not installed).
fn icon<'a>(app: &'a App, g: &'a GameRow, size: f32) -> Element<'a, Message> {
    match g.art.icon.as_ref().or(g.art.capsule.as_ref()) {
        Some(p) => {
            let (path, opacity) = app.art_for(g, p);
            image(image::Handle::from_path(path)).width(size).height(size).content_fit(ContentFit::Cover).opacity(opacity).into()
        }
        None => container(space::horizontal()).width(size).height(size).style(container::dark).into(),
    }
}

fn list_row<'a>(app: &'a App, g: &'a GameRow, also: &HashMap<i64, Vec<ProviderId>>) -> Element<'a, Message> {
    let mut r = row![icon(app, g, 32.0), text(&g.title).size(15).width(Length::Fill)].spacing(12).align_y(Alignment::Center);
    if let Some(b) = install_badge(g) {
        r = r.push(b);
    }
    if let Some(t) = g.tag.as_deref() {
        r = r.push(badge(hearth_core::library::tag_label(t), Color::from_rgb(0.20, 0.25, 0.40)));
    }
    let stores = match also.get(&g.id) {
        Some(o) => std::iter::once(g.provider).chain(o.iter().copied()).map(store_label).collect::<Vec<_>>().join(" + "),
        None => store_label(g.provider).to_owned(),
    };
    r = r.push(text(stores).size(12).width(90).style(text::secondary));
    r = r.push(text(playtime(g.playtime_minutes)).size(12).width(70).style(text::secondary));
    button(r).padding([4, 8]).width(Length::Fill).style(button::text).on_press(Message::Nav(Page::Game(g.id))).into()
}

pub fn view(app: &App) -> Element<'_, Message> {
    let v = &app.lib;
    let opts = Shown::from(&app.ctx.config);
    let show_unreal = opts.unreal;
    let shown = visible(&app.games, v, opts);
    let also = hearth_core::library::other_stores(&app.games);
    let merged = if v.store == Store::All && !opts.duplicates {
        visible(&app.games, &LibraryView { store: Store::All, search: v.search.clone(), show: v.show, sort: v.sort, list: v.list }, Shown { duplicates: true, ..opts }).len() - shown.len()
    } else {
        0
    };
    let hidden_unreal = if show_unreal { 0 } else { app.games.iter().filter(|g| g.is_engine_content()).count() };
    let lm = Message::Lib;
    let toolbar = row![
        text_input("Search your library", &v.search).on_input(move |s| lm(Msg::Search(s))).width(Length::Fill),
        pick_list(Show::offered(show_unreal), Some(v.show), |s| Message::Lib(Msg::Show(s))),
        pick_list(Store::ALL, Some(v.store), |s| Message::Lib(Msg::Store(s))),
        pick_list(Sort::ALL, Some(v.sort), |s| Message::Lib(Msg::Sort(s))),
        button(if v.list { "Grid" } else { "List" }).style(button::secondary).on_press(Message::Lib(Msg::ToggleList)),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    let mut header = column![
        row![
            text("Library").size(26),
            space::horizontal(),
            text(format!("{} shown · {} total", shown.len(), app.games.len())).size(13).style(text::secondary)
        ]
        .align_y(Alignment::End),
        toolbar
    ]
    .spacing(12);
    if let Some(s) = steam::summary(&app.steam) {
        header = header.push(text(s).size(13).style(text::secondary));
    }
    if merged > 0 {
        header = header.push(
            row![
                text(format!("{merged} games you own on two stores are shown once (the installed or most played copy).")).size(13).style(text::secondary),
                button(text("Show both copies").size(13)).style(button::text).on_press(Message::Lib(Msg::ShowDuplicates(true))),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
    } else if opts.duplicates && v.store == Store::All && !also.is_empty() {
        header = header.push(
            row![
                text("Games you own on two stores are listed once per store.").size(13).style(text::secondary),
                button(text("Show them once").size(13)).style(button::text).on_press(Message::Lib(Msg::ShowDuplicates(false))),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
    }
    if hidden_unreal > 0 && matches!(v.show, Show::AppsAndTools | Show::All) {
        header = header.push(
            row![
                text(format!("{hidden_unreal} Unreal Engine items and Fab assets from Epic are hidden (game engines do not run on FreeBSD).")).size(13).style(text::secondary),
                button(text("Show them").size(13)).style(button::text).on_press(Message::Lib(Msg::ShowUnreal(true))),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
    } else if show_unreal && v.show == Show::Unreal {
        header = header.push(
            row![
                text("Unreal Engine content and Fab assets from Epic: plugins, Blueprints, sample projects, asset packs.").size(13).style(text::secondary),
                button(text("Hide them again").size(13)).style(button::text).on_press(Message::Lib(Msg::ShowUnreal(false))),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
    }

    let content: Element<'_, Message> = if v.show == Show::Hidden {
        if app.hidden.is_empty() {
            container(text("Nothing is hidden. \"Hide from library\" on a game's page puts it here.").size(15)).padding(40).into()
        } else {
            column(app.hidden.iter().map(|(id, title, p)| {
                row![
                    text(title.as_str()).size(15).width(Length::Fill),
                    text(store_label(*p)).size(12).width(90).style(text::secondary),
                    button(text("Show again").size(13)).style(button::secondary).on_press(Message::Lib(Msg::Unhide(*id))),
                ]
                .spacing(12)
                .align_y(Alignment::Center)
                .into()
            }))
            .spacing(6)
            .into()
        }
    } else if shown.is_empty() {
        container(text(if app.games.is_empty() { "No games yet." } else { "Nothing matches." }).size(16))
            .padding(40)
            .into()
    } else if v.list {
        column(shown.into_iter().map(|g| list_row(app, g, &also))).spacing(2).into()
    } else {
        // 2:3 art plus two lines of text.
        grid(shown.into_iter().map(|g| tile(app, g, &also))).fluid(170).spacing(14).height(grid::aspect_ratio(170, 318)).into()
    };
    column![
        container(header).padding([20, 24]),
        scrollable(container(content).padding([0, 24]).width(Length::Fill)).height(Length::Fill)
    ]
    .into()
}

/// The Mini window: favorites, then recently played, then the rest.
pub fn mini(app: &App) -> Element<'_, Message> {
    let v = &app.lib;
    let needle = v.search.trim().to_lowercase();
    let mut shown: Vec<&GameRow> = app
        .games
        .iter()
        .filter(|g| g.category == Category::Game || g.provider == ProviderId::Local)
        .filter(|g| needle.is_empty() || g.title.to_lowercase().contains(&needle))
        .collect();
    if !app.ctx.config.library.show_duplicates {
        shown = hearth_core::library::one_per_title(shown);
    }
    shown.sort_by_key(|g| (!g.favorite, std::cmp::Reverse(g.last_played.unwrap_or(0))));
    let rows = shown.into_iter().map(|g| {
        let icon = icon(app, g, 28.0);
        let mut sub = playtime(g.playtime_minutes);
        if let Some(i) = &g.install {
            sub = if i.offline { format!("drive offline  {sub}") } else { format!("installed  {sub}") };
        }
        let star = button(text(if g.favorite { "★" } else { "☆" }).size(14))
            .style(button::text)
            .on_press(Message::Lib(Msg::Favorite(g.id, !g.favorite)));
        if let Some(r) = app.running.get(&g.id) {
            sub = r.status.clone();
        } else if let Some((id, e)) = &app.launch_error
            && *id == g.id
        {
            sub = e.clone();
        }
        let playable = match (&g.provider, &g.install) {
            (ProviderId::Steam, Some(i)) => !i.offline,
            (ProviderId::Steam, None) => false,
            _ => g.target.is_some(),
        };
        let play: Element<'_, Message> = if app.running.contains_key(&g.id) {
            text("●").size(14).style(text::success).into()
        } else if playable {
            button(text("▶").size(13)).style(button::text).on_press(Message::Play(super::play::Msg::Play(g.id))).into()
        } else {
            space::horizontal().width(24).into()
        };
        row![icon, column![text(&g.title).size(14), text(sub).size(11).style(text::secondary)].width(Length::Fill), star, play]
            .spacing(10)
            .align_y(Alignment::Center)
            .padding([4, 8])
            .into()
    });
    let mut top = column![
        text_input("Search", &v.search).on_input(|s| Message::Lib(Msg::Search(s))),
    ]
    .spacing(6)
    .padding(10);
    if let Some(s) = steam::summary(&app.steam) {
        top = top.push(text(s).size(11).style(text::secondary));
    }
    if let Some(s) = &app.sync {
        top = top.push(text(&s.step).size(11).style(text::secondary));
    }
    column![top, scrollable(column(rows).spacing(2)).height(Length::Fill)].into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hearth_core::library::{ArtPaths, InstallInfo};

    fn g(id: i64, title: &str, cat: Category, installed: bool, played: i64, minutes: u32) -> GameRow {
        GameRow {
            id,
            provider: ProviderId::Steam,
            provider_game_id: id.to_string(),
            title: title.into(),
            sort_key: title.to_lowercase(),
            category: cat,
            favorite: id == 3,
            owned: true,
            playtime_minutes: minutes,
            last_played: (played > 0).then_some(played),
            install: installed.then(|| InstallInfo { path: "/x".into(), size_bytes: None, offline: false }),
            target: None,
            art: ArtPaths::default(),
            tag: None,
        }
    }

    #[test]
    fn unreal_content_is_hidden_unless_shown() {
        let mut ue = g(4, "Blockout Tools Plugin", Category::Tool, false, 0, 0);
        ue.tag = Some(hearth_core::library::TAG_UNREAL.into());
        let games = vec![g(1, "Alpha", Category::Game, true, 10, 5), g(2, "Some App", Category::App, false, 0, 0), ue];
        let mut v = LibraryView { show: Show::AppsAndTools, ..LibraryView::default() };
        assert_eq!(visible(&games, &v, Shown::default()).iter().map(|g| g.id).collect::<Vec<_>>(), [2]);
        assert_eq!(visible(&games, &v, Shown { unreal: true, duplicates: false }).len(), 2);
        v.show = Show::All;
        assert_eq!(visible(&games, &v, Shown::default()).len(), 2);
        v.show = Show::Unreal;
        assert_eq!(visible(&games, &v, Shown { unreal: true, duplicates: false }).iter().map(|g| g.id).collect::<Vec<_>>(), [4]);
        assert!(!Show::offered(false).contains(&Show::Unreal));
        assert!(Show::offered(true).contains(&Show::Unreal));
    }

    #[test]
    fn filters_search_and_sorts() {
        let games = vec![
            g(1, "Alpha", Category::Game, true, 10, 5),
            g(2, "Beta", Category::Game, false, 30, 50),
            g(3, "Proton 9.0", Category::Tool, true, 0, 0),
        ];
        let mut v = LibraryView::default();
        assert_eq!(visible(&games, &v, Shown::default()).len(), 2, "tools are not games");
        v.show = Show::Installed;
        assert_eq!(visible(&games, &v, Shown::default()).len(), 2);
        v.show = Show::Favorites;
        assert_eq!(visible(&games, &v, Shown::default())[0].id, 3);
        v.show = Show::All;
        v.search = "BET".into();
        assert_eq!(visible(&games, &v, Shown::default())[0].id, 2);
        v.search.clear();
        v.sort = Sort::Recent;
        assert_eq!(visible(&games, &v, Shown::default())[0].id, 2);
        v.sort = Sort::Playtime;
        assert_eq!(visible(&games, &v, Shown::default())[0].id, 2);
    }

    #[test]
    fn playtime_text() {
        assert_eq!(playtime(0), "");
        assert_eq!(playtime(45), "45 min");
        assert_eq!(playtime(3541), "59.0 h");
    }
}
