//! "Add game or app": any executable, script, Windows .exe or URL.

use super::{App, Message, Page, Pick};
use hearth_core::library::LocalEntry;
use hearth_core::models::Category;
use iced::widget::{button, column, container, pick_list, row, scrollable, text, text_input};
use iced::{Alignment, Element, Length, Task};
use std::fmt;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cat(Category);

impl fmt::Display for Cat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.0 {
            Category::Game => "Game",
            Category::App => "App",
            Category::Emulator => "Emulator",
            Category::Tool => "Tool",
            Category::Media => "Media",
        })
    }
}

const CATS: [Cat; 5] = [Cat(Category::Game), Cat(Category::App), Cat(Category::Emulator), Cat(Category::Tool), Cat(Category::Media)];

#[derive(Debug)]
pub struct AddForm {
    title: String,
    category: Cat,
    target: String,
    args: String,
    workdir: String,
    error: Option<String>,
}

impl Default for AddForm {
    fn default() -> Self {
        Self {
            title: String::new(),
            category: Cat(Category::Game),
            target: String::new(),
            args: String::new(),
            workdir: String::new(),
            error: None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    Title(String),
    Category(Cat),
    Target(String),
    Args(String),
    WorkDir(String),
    Browse(Pick),
    Picked(Pick, PathBuf),
    Save,
}

/// Splits arguments on spaces, keeping "quoted parts" together.
pub fn split_args(s: &str) -> Result<Vec<String>, &'static str> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    for c in s.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => cur.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if started || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    started = false;
                }
            }
            (None, c) => cur.push(c),
        }
    }
    if quote.is_some() {
        return Err("an opening quote has no closing quote");
    }
    if started || !cur.is_empty() {
        out.push(cur);
    }
    Ok(out)
}

/// Title from a picked file: `My_Game-Setup.exe` -> `My Game Setup`.
fn title_from(path: &std::path::Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().replace(['_', '-', '.'], " ").trim().to_owned()).unwrap_or_default()
}

pub fn update(app: &mut App, m: Msg) -> Task<Message> {
    let f = &mut app.add;
    match m {
        Msg::Title(v) => f.title = v,
        Msg::Category(c) => f.category = c,
        Msg::Target(v) => f.target = v,
        Msg::Args(v) => f.args = v,
        Msg::WorkDir(v) => f.workdir = v,
        Msg::Browse(who) => {
            return Task::perform(
                async move {
                    let d = rfd::AsyncFileDialog::new();
                    let picked = if who == Pick::AddWorkDir { d.pick_folder().await } else { d.pick_file().await };
                    picked.map(|h| h.path().to_path_buf())
                },
                move |p| Message::Picked(who, p),
            );
        }
        Msg::Picked(Pick::AddWorkDir, p) => f.workdir = p.display().to_string(),
        Msg::Picked(_, p) => {
            if f.title.trim().is_empty() {
                f.title = title_from(&p);
            }
            f.target = p.display().to_string();
        }
        Msg::Save => {
            let title = f.title.trim().to_owned();
            let target = f.target.trim().to_owned();
            if title.is_empty() || target.is_empty() {
                f.error = Some("A name and what to start are both needed.".into());
                return Task::none();
            }
            let is_url = target.contains("://");
            if !is_url && !std::path::Path::new(&target).exists() {
                f.error = Some(format!("{target} does not exist."));
                return Task::none();
            }
            let args = match split_args(&f.args) {
                Ok(a) => a,
                Err(e) => {
                    f.error = Some(format!("Arguments: {e}."));
                    return Task::none();
                }
            };
            let entry = LocalEntry {
                title,
                category: f.category.0,
                target,
                args,
                working_dir: Some(f.workdir.trim()).filter(|s| !s.is_empty()).map(PathBuf::from),
            };
            match app.ctx.db.add_local(&entry) {
                Ok(id) => {
                    app.add = AddForm::default();
                    app.reload();
                    app.page = Page::Game(id);
                }
                Err(e) => app.add.error = Some(e.to_string()),
            }
        }
    }
    Task::none()
}

pub fn view(f: &AddForm) -> Element<'_, Message> {
    let m = Message::Add;
    let target = row![
        text_input("/path/to/program, game.exe, script.sh or https://…", &f.target)
            .on_input(move |v| m(Msg::Target(v)))
            .width(Length::Fill),
        button("Browse…").style(button::secondary).on_press(m(Msg::Browse(Pick::AddTarget))),
    ]
    .spacing(8);
    let workdir = row![
        text_input("Optional; default is the program's folder", &f.workdir).on_input(move |v| m(Msg::WorkDir(v))).width(Length::Fill),
        button("Browse…").style(button::secondary).on_press(m(Msg::Browse(Pick::AddWorkDir))),
    ]
    .spacing(8);
    let mut col = column![
        text("Add game or app").size(26),
        text("Anything you want in your library: a native program, a script, a Windows .exe or a link. \
              Windows programs will run with your Proton/Wine runner once launching lands (Phase 4).")
        .size(13),
        column![text("Name").size(13), text_input("Name", &f.title).on_input(move |v| m(Msg::Title(v)))].spacing(4),
        column![text("Kind").size(13), pick_list(CATS, Some(f.category), |c| Message::Add(Msg::Category(c)))].spacing(4),
        column![text("What to start").size(13), target].spacing(4),
        column![
            text("Arguments").size(13),
            text_input("e.g. --fullscreen \"--profile=My Name\"", &f.args).on_input(move |v| m(Msg::Args(v)))
        ]
        .spacing(4),
        column![text("Working folder").size(13), workdir].spacing(4),
        row![button("Add to library").on_press(m(Msg::Save))].align_y(Alignment::Center),
        text("Cover, background and logo can be set on the game's page after adding it.").size(12),
    ]
    .spacing(16)
    .max_width(640);
    if let Some(e) = &f.error {
        col = col.push(text(e).style(text::danger));
    }
    scrollable(container(col).padding(32)).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_quoted_args() {
        assert_eq!(split_args(r#"-a "b c" 'd e' f"#).unwrap(), vec!["-a", "b c", "d e", "f"]);
        assert_eq!(split_args(r#"--x="" y"#).unwrap(), vec!["--x=", "y"]);
        assert!(split_args(r#""open"#).is_err());
        assert!(split_args("   ").unwrap().is_empty());
    }

    #[test]
    fn titles_from_file_names() {
        assert_eq!(title_from(std::path::Path::new("/g/My_Game-Setup.exe")), "My Game Setup");
    }
}
