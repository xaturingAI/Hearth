//! Everything Hearth downloads, in one list: game installs and updates
//! (Steam depots), mods (Nexus Mods), tools (me3, script extenders) and,
//! later, system packages. Each entry says what it is, where it comes
//! from, which game it is for, how far it is, and how it ended.
//!
//! Kept in `<data>/downloads.json` so the history survives restarts. The
//! list is written when an entry starts, changes state or ends (not on
//! every progress step). Work that was running when Hearth stopped is
//! marked "stopped" on the next start.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Entries kept after they end (oldest dropped first).
const HISTORY: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Game,
    Mod,
    Collection,
    Tool,
    /// System packages (planned).
    Package,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Game => "Game",
            Kind::Mod => "Mod",
            Kind::Collection => "Collection",
            Kind::Tool => "Tool",
            Kind::Package => "Package",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    /// Waiting on the player (free Nexus account: "Mod Manager Download"
    /// on the website, or signing in).
    Waiting(String),
    Queued,
    Downloading,
    /// Unpacking / installing / verifying after the download.
    Installing,
    Paused,
    Done,
    Failed(String),
    Cancelled,
}

impl State {
    pub fn active(&self) -> bool {
        matches!(self, State::Waiting(_) | State::Queued | State::Downloading | State::Installing | State::Paused)
    }
}

/// How to start an entry again (Retry / Resume).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Again {
    /// Steam install/update of a library game (resumes where it stopped).
    Steam { game_id: i64 },
    /// A Nexus Mods file.
    Nexus { game_id: i64, domain: String, mod_id: u64, file_id: u64 },
    /// The latest me3 release.
    Me3,
    /// Epic install/update/verify of a library game (resumes where it
    /// stopped).
    Epic { game_id: i64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    pub kind: Kind,
    pub title: String,
    /// The library game it is for: (id, title).
    pub game: Option<(i64, String)>,
    /// Who it comes from: "Steam", "Nexus Mods", "GitHub", ...
    pub source: String,
    /// Where exactly: "app 489830", "skyrimspecialedition · mod 30379 · file 795992".
    pub detail: String,
    /// A page about it (the mod page, the release page).
    pub url: Option<String>,
    pub state: State,
    /// The last thing that happened ("installed and on", "verifying").
    pub note: String,
    /// 0.0..=1.0 when known.
    pub progress: Option<f32>,
    /// Bytes downloaded so far / in all, when known.
    pub bytes: Option<(u64, u64)>,
    /// Unix seconds.
    pub started: i64,
    pub ended: Option<i64>,
    /// The downloaded file (mod archives), when there is one.
    pub file: Option<PathBuf>,
    pub again: Option<Again>,
}

/// What a new entry needs.
pub struct New {
    pub kind: Kind,
    pub title: String,
    pub game: Option<(i64, String)>,
    pub source: String,
    pub detail: String,
    pub url: Option<String>,
    pub again: Option<Again>,
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    next: u64,
    entries: Vec<Entry>,
}

#[derive(Debug)]
pub struct Downloads {
    path: Option<PathBuf>,
    file: File,
}

impl Downloads {
    /// Loads the list; entries that were running are marked stopped.
    pub fn load(path: &Path) -> Downloads {
        let mut file: File = std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut changed = false;
        for e in file.entries.iter_mut().filter(|e| e.state.active() && e.state != State::Paused) {
            e.state = State::Failed("stopped when Hearth closed".into());
            e.ended = Some(now());
            changed = true;
        }
        let mut d = Downloads { path: Some(path.to_path_buf()), file };
        if changed {
            d.save();
        }
        d
    }

    /// A list that is never written (tests, screenshots).
    pub fn in_memory() -> Downloads {
        Downloads { path: None, file: File::default() }
    }

    fn save(&mut self) {
        let ended: Vec<usize> = self.file.entries.iter().enumerate().filter(|(_, e)| !e.state.active()).map(|(i, _)| i).collect();
        if ended.len() > HISTORY {
            let drop: std::collections::HashSet<usize> = ended[..ended.len() - HISTORY].iter().copied().collect();
            let mut i = 0;
            self.file.entries.retain(|_| {
                let keep = !drop.contains(&i);
                i += 1;
                keep
            });
        }
        let Some(path) = &self.path else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = path.with_extension("json.tmp");
        if let Ok(b) = serde_json::to_vec_pretty(&self.file)
            && std::fs::write(&tmp, b).is_ok()
        {
            let _ = std::fs::rename(&tmp, path);
        }
    }

    pub fn add(&mut self, n: New, state: State) -> u64 {
        self.file.next += 1;
        let id = self.file.next;
        self.file.entries.push(Entry {
            id,
            kind: n.kind,
            title: n.title,
            game: n.game,
            source: n.source,
            detail: n.detail,
            url: n.url,
            state,
            note: String::new(),
            progress: None,
            bytes: None,
            started: now(),
            ended: None,
            file: None,
            again: n.again,
        });
        self.save();
        id
    }

    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.file.entries.iter().find(|e| e.id == id)
    }

    /// The running entry that `again` would start (no duplicates).
    pub fn active_for(&self, again: &Again) -> Option<&Entry> {
        self.file.entries.iter().find(|e| e.state.active() && e.again.as_ref() == Some(again))
    }

    /// New state (and note); ends the entry when the state is final.
    pub fn set(&mut self, id: u64, state: State, note: impl Into<String>) {
        let Some(e) = self.file.entries.iter_mut().find(|e| e.id == id) else { return };
        let note = note.into();
        if e.state == state && (note.is_empty() || note == e.note) {
            return;
        }
        if !note.is_empty() {
            e.note = note;
        }
        e.ended = (!state.active()).then(now);
        if state == State::Done {
            e.progress = Some(1.0);
        }
        e.state = state.clone();
        // A success makes earlier failed tries of the same thing old news.
        if state == State::Done
            && let Some(again) = e.again.clone()
        {
            self.file.entries.retain(|x| x.id == id || x.again.as_ref() != Some(&again) || !matches!(x.state, State::Failed(_) | State::Cancelled));
        }
        self.save();
    }

    /// Progress (not saved to disk on its own).
    pub fn progress(&mut self, id: u64, progress: Option<f32>, bytes: Option<(u64, u64)>) {
        if let Some(e) = self.file.entries.iter_mut().find(|e| e.id == id) {
            if e.state == State::Queued || matches!(e.state, State::Waiting(_)) {
                e.state = State::Downloading;
            }
            e.progress = progress.map(|p| p.clamp(0.0, 1.0));
            e.bytes = bytes;
        }
    }

    /// A better title once it is known (a mod's real name).
    pub fn set_title(&mut self, id: u64, title: &str) {
        if let Some(e) = self.file.entries.iter_mut().find(|e| e.id == id) {
            e.title = title.to_owned();
            self.save();
        }
    }

    pub fn set_file(&mut self, id: u64, file: PathBuf) {
        if let Some(e) = self.file.entries.iter_mut().find(|e| e.id == id) {
            e.file = Some(file);
            self.save();
        }
    }

    /// Running and waiting entries, oldest first.
    pub fn active(&self) -> impl Iterator<Item = &Entry> {
        self.file.entries.iter().filter(|e| e.state.active())
    }

    /// Ended entries, newest first.
    pub fn history(&self) -> impl Iterator<Item = &Entry> {
        self.file.entries.iter().rev().filter(|e| !e.state.active())
    }

    pub fn clear_history(&mut self) {
        self.file.entries.retain(|e| e.state.active());
        self.save();
    }

    pub fn remove(&mut self, id: u64) {
        self.file.entries.retain(|e| e.id != id || e.state.active());
        self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new(title: &str) -> New {
        New { kind: Kind::Mod, title: title.into(), game: Some((7, "Skyrim".into())), source: "Nexus Mods".into(), detail: "skyrimspecialedition · mod 1 · file 2".into(), url: None, again: Some(Again::Nexus { game_id: 7, domain: "skyrimspecialedition".into(), mod_id: 1, file_id: 2 }) }
    }

    #[test]
    fn lifecycle_history_and_restart() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("downloads.json");
        let mut d = Downloads::load(&p);
        let a = d.add(new("A"), State::Queued);
        let b = d.add(new("B"), State::Waiting("press Mod Manager Download".into()));
        assert_eq!(d.active().count(), 2);
        assert_eq!(d.active_for(&Again::Nexus { game_id: 7, domain: "skyrimspecialedition".into(), mod_id: 1, file_id: 2 }).unwrap().id, a);
        d.progress(a, Some(0.5), Some((50, 100)));
        assert_eq!(d.get(a).unwrap().state, State::Downloading);
        d.set(a, State::Installing, "unpacking");
        d.set(a, State::Done, "installed and on");
        let e = d.get(a).unwrap();
        assert!(e.ended.is_some() && e.progress == Some(1.0) && e.note == "installed and on");
        assert_eq!(d.history().map(|e| e.id).collect::<Vec<_>>(), [a]);
        // A restart: B was waiting, so it is marked stopped; A stays done.
        let d2 = Downloads::load(&p);
        assert_eq!(d2.get(b).unwrap().state, State::Failed("stopped when Hearth closed".into()));
        assert_eq!(d2.get(a).unwrap().state, State::Done);
        let mut d2 = d2;
        let c = d2.add(new("C"), State::Paused);
        assert!(c > b, "ids keep growing");
        // Trying B again and succeeding drops the failed B.
        let b2 = d2.add(new("B"), State::Queued);
        d2.set(b2, State::Done, "");
        // (same Nexus file: the failed try goes, the earlier success stays)
        assert!(d2.get(b).is_none() && d2.get(a).is_some());
        d2.clear_history();
        assert_eq!(d2.history().count(), 0);
        assert_eq!(d2.active().count(), 1);
        // Paused work survives a restart as paused.
        assert_eq!(Downloads::load(&p).get(c).unwrap().state, State::Paused);
    }

    #[test]
    fn history_is_capped() {
        let mut d = Downloads::in_memory();
        for i in 0..(HISTORY + 20) {
            let id = d.add(new(&format!("m{i}")), State::Queued);
            d.set(id, State::Done, "");
        }
        assert_eq!(d.history().count(), HISTORY);
        assert_eq!(d.history().last().unwrap().title, "m20");
    }
}
