//! Play / Stop from any window, and following a running game.

use super::{App, Message};
use crate::launch::{self, Event};
use iced::futures::SinkExt;
use iced::Task;
use std::path::PathBuf;
use tokio::sync::mpsc::unbounded_channel;

/// A game started from this window.
#[derive(Debug, Clone)]
pub struct Running {
    pub status: String,
    /// Process group of a game Hearth started (Stop works); `None` for
    /// Steam games (Steam owns them).
    pub pgid: Option<i32>,
    pub prefix: Option<PathBuf>,
    pub started: bool,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Play(i64),
    Stop(i64),
    Event(i64, Event),
}

pub fn update(app: &mut App, m: Msg) -> Task<Message> {
    match m {
        Msg::Play(id) => {
            if app.running.contains_key(&id) {
                return Task::none();
            }
            let Some(game) = app.game(id).cloned() else { return Task::none() };
            app.launch_error = None;
            let plan = match launch::plan(&mut app.ctx.db, &app.ctx.paths, &app.ctx.config, &game) {
                Ok(p) => p,
                Err(e) => {
                    app.launch_error = Some((id, format!("{e:#}")));
                    return Task::none();
                }
            };
            let (status, prefix) = match &plan {
                launch::Plan::Steam { install: true, .. } => ("Opening Steam's install dialog…".to_owned(), None),
                launch::Plan::Steam { .. } => ("Starting through Steam…".to_owned(), None),
                launch::Plan::Process { spec, .. } => ("Starting…".to_owned(), spec.prefix.clone()),
            };
            app.running.insert(id, Running { status, pgid: None, prefix, started: false });
            let paths = app.ctx.paths.clone();
            let secrets = app.ctx.secrets.clone();
            let stream = iced::stream::channel(8, async move |mut out: iced::futures::channel::mpsc::Sender<Message>| {
                let (tx, mut rx) = unbounded_channel();
                tokio::spawn(launch::run(paths, secrets, game, plan, tx));
                while let Some(ev) = rx.recv().await {
                    let last = matches!(ev, Event::Exited { .. } | Event::Failed(_));
                    let _ = out.send(Message::Play(Msg::Event(id, ev))).await;
                    if last {
                        break;
                    }
                }
            });
            return Task::run(stream, |m| m);
        }
        Msg::Stop(id) => {
            if let Some(r) = app.running.get_mut(&id)
                && let Some(pgid) = r.pgid
            {
                r.status = "Stopping…".into();
                let prefix = r.prefix.clone();
                return Task::perform(
                    async move { tokio::task::spawn_blocking(move || launch::stop(pgid, prefix.as_deref())).await.ok() },
                    |_| Message::Noop,
                );
            }
        }
        Msg::Event(id, ev) => match ev {
            Event::Waiting(s) => {
                if let Some(r) = app.running.get_mut(&id) {
                    r.status = s;
                }
            }
            Event::Started { pgid } => {
                if let Some(r) = app.running.get_mut(&id) {
                    r.pgid = pgid;
                    r.started = true;
                    r.status = if pgid.is_some() { "Running".into() } else { "Running in Steam".into() };
                }
            }
            Event::Exited { .. } => {
                app.running.remove(&id);
                app.reload();
            }
            Event::Failed(e) => {
                app.running.remove(&id);
                app.launch_error = Some((id, e));
            }
        },
    }
    Task::none()
}
