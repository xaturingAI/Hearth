//! Mods for one game, without touching the game's own files for good.
//!
//! - **Staging:** each mod archive is unpacked once into
//!   `<mods>/staging/<mod id>/` with the base system's `tar` (bsdtar,
//!   libarchive: zip, 7z, rar, tar.*).
//! - **Deployment:** enabled mods are linked into the game folder in
//!   priority order (a later mod wins a file both have). Hard links when
//!   staging and game are on the same filesystem (no copies, instant),
//!   else symlinks (Wine follows them). A manifest (`deployed.json`) lists
//!   every file placed, and game files that had to be replaced are moved to
//!   `<mods>/backup/` first, so undeploy restores the vanilla game exactly.
//! - **Plugins:** for Bethesda games the load order is written to the
//!   prefix's `Plugins.txt` (`*Name.esp` = active), old file backed up.
//! - FOMOD installers (`fomod/ModuleConfig.xml`, see [`fomod`]): unpacking
//!   stops at [`Unpacked::Fomod`]; the UI asks the player's choices (or a
//!   collection supplies them) and [`ModStore::finish_fomod`] builds the
//!   staging folder from the chosen files.
//!
//! Nexus Mods downloads (`nxm://` links, API key) come on top of this; any
//! archive the user has can be installed already.

/// How many earlier load orders are kept for "undo last sort".
pub const SORT_HISTORY: usize = 5;

pub mod archives;
pub mod loaders;
pub mod me3;
pub mod collection;
pub mod fomod;
pub mod loadorder;
pub mod loot;
pub mod openmw;
pub mod plugins;

use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum ModError {
    #[error("{0}: {1}")]
    Io(PathBuf, std::io::Error),
    #[error("unpacking {0} failed: {1}")]
    Unpack(PathBuf, String),
    #[error("{0} uses a FOMOD installer (choices during install): install it from Hearth's window or console mode")]
    Fomod(String),
    #[error("{0}")]
    Installer(#[from] fomod::FomodError),
    #[error("{0}: the archive is empty")]
    Empty(PathBuf),
    #[error("unsafe path in mod files: {0}")]
    UnsafePath(String),
    #[error("{0}")]
    State(String),
}

fn io(p: &Path) -> impl FnOnce(std::io::Error) -> ModError + '_ {
    move |e| ModError::Io(p.to_path_buf(), e)
}

/// One installed mod.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mod {
    /// Folder name under staging (unique per game).
    pub id: String,
    pub name: String,
    pub enabled: bool,
    /// Where it came from (archive path; later the Nexus mod/file id).
    pub source: String,
    /// Folder inside staging that maps onto the target (after unwrapping a
    /// single top folder), relative to `staging/<id>`.
    pub root: String,
    /// Plugin files (.esp/.esm/.esl) it brings, for the load order.
    #[serde(default)]
    pub plugins: Vec<String>,
    /// FOMOD choices it was installed with (Vortex `installerChoices`
    /// format), for reinstalling and for collections.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choices: Option<serde_json::Value>,
    /// Its root maps onto the game folder, not the mod folder (`Data/`):
    /// script extenders and other loaders (`skse64_loader.exe` next to
    /// the game's exe, `Data/...` still into `Data/`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub game_dir: bool,
}

/// Result of unpacking an archive.
#[derive(Debug, Clone)]
pub enum Unpacked {
    Ready(Mod),
    /// Needs the player's choices: show `installer`, then call
    /// [`ModStore::finish_fomod`] (or [`ModStore::abandon`]).
    Fomod(Box<PendingFomod>),
}

#[derive(Debug, Clone)]
pub struct PendingFomod {
    pub id: String,
    pub name: String,
    pub source: String,
    /// Unpacked archive (temporary).
    pub raw: PathBuf,
    /// Folder holding `fomod/` (paths in the installer are relative to it).
    pub root: PathBuf,
    pub installer: fomod::Installer,
}

/// Where a game's mods go and how its load order is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameLayout {
    /// Install folder of the game.
    pub game_dir: PathBuf,
    /// Folder the mod files map onto (`<game>/Data` for Bethesda games).
    pub target: PathBuf,
    /// `Plugins.txt` in the prefix (Bethesda games), if known.
    pub plugins_txt: Option<PathBuf>,
    /// Plugins of the base game, always first and always active.
    pub base_plugins: Vec<String>,
    /// The game's Creation Club list file, if it has one.
    pub ccc: Option<PathBuf>,
    /// Which archives (BSA/BA2) a plugin loads, for the sort.
    pub archive_rule: Option<archives::ArchiveRule>,
    /// How the game stores its load order (see [`loadorder`]).
    pub method: Option<loadorder::Method>,
    /// All folders plugins are read from, lowest priority first (OpenMW's
    /// `data=` folders); empty = just `target`.
    pub data_dirs: Vec<PathBuf>,
    /// Which Bethesda game this is (Steam appid), also for non-Steam installs.
    pub appid: Option<u32>,
    /// A mod loader (me3) reads the mods from Hearth's own folders, so
    /// deploying puts nothing into the game (and takes earlier files out).
    pub loader_reads_mods: bool,
}

/// The Windows user folder of a Wine prefix: `steamuser` in Proton
/// prefixes, the Unix user name in plain Wine ones (whichever exists).
pub fn prefix_user(pfx: &Path) -> String {
    let users = pfx.join("drive_c/users");
    if users.join("steamuser").is_dir() {
        return "steamuser".into();
    }
    let found = std::fs::read_dir(&users).ok().and_then(|rd| {
        rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).find(|n| !n.eq_ignore_ascii_case("public") && users.join(n).is_dir())
    });
    found.or_else(|| std::env::var("USER").ok()).unwrap_or_else(|| "steamuser".into())
}

impl GameLayout {
    /// Layout for a game: Bethesda games (by Steam appid) mod `Data/` and
    /// keep `Plugins.txt` in the prefix; others mod their install folder.
    pub fn for_game(game_dir: &Path, steam_appid: Option<u32>, pfx: Option<&Path>) -> GameLayout {
        if let Some(g) = steam_appid.and_then(loadorder::game) {
            let game_dir = &if g.subdir.is_empty() { game_dir.to_path_buf() } else { game_dir.join(g.subdir) };
            let appdata = loadorder::appdata_folder(g, game_dir);
            let plugins_txt = if g.method == loadorder::Method::Ini {
                Some(game_dir.join("Morrowind.ini"))
            } else if g.appdata.is_empty() {
                // Oblivion Remastered: next to the plugins.
                Some(game_dir.join(g.data).join("Plugins.txt"))
            } else if matches!(g.appid, 22330 | 1014940) && loadorder::oblivion_uses_game_folder(game_dir) {
                Some(game_dir.join("Plugins.txt"))
            } else {
                pfx.map(|p| p.join("drive_c/users").join(prefix_user(p)).join("AppData/Local").join(&appdata).join("Plugins.txt"))
            };
            return GameLayout {
                game_dir: game_dir.to_path_buf(),
                target: game_dir.join(g.data),
                plugins_txt,
                base_plugins: g.base.iter().map(|s| s.to_string()).collect(),
                ccc: g.ccc.map(|c| {
                    // Starfield: a Starfield.ccc in My Games wins over the
                    // game folder's, even if empty (libloadorder).
                    let my_games = pfx.map(|p| p.join("drive_c/users").join(prefix_user(p)).join("Documents/My Games").join(g.appdata).join(c));
                    my_games.filter(|m| g.appid == loadorder::STARFIELD && m.exists()).unwrap_or_else(|| game_dir.join(c))
                }),
                archive_rule: archives::ArchiveRule::for_appid(g.appid),
                method: Some(g.method),
                data_dirs: Vec::new(),
                appid: Some(g.appid),
                loader_reads_mods: false,
            };
        }
        GameLayout { game_dir: game_dir.to_path_buf(), target: game_dir.to_path_buf(), plugins_txt: None, base_plugins: Vec::new(), ccc: None, archive_rule: None, method: None, data_dirs: Vec::new(), appid: None, loader_reads_mods: false }
    }

    /// OpenMW with the given `openmw.cfg`: plugins come from its `data=`
    /// folders (mods go into the first one, Morrowind's `Data Files`), the
    /// load order is its `content=` lines. No hardcoded plugins.
    pub fn openmw(cfg_path: &Path) -> GameLayout {
        let cfg = openmw::read(cfg_path);
        let data_dirs: Vec<PathBuf> = cfg.data.into_iter().filter(|d| d.is_dir()).collect();
        let target = data_dirs.first().cloned().unwrap_or_else(|| cfg_path.with_file_name("data"));
        GameLayout {
            game_dir: target.parent().map(Path::to_path_buf).unwrap_or_else(|| target.clone()),
            target,
            plugins_txt: Some(cfg_path.to_path_buf()),
            base_plugins: Vec::new(),
            ccc: None,
            archive_rule: None,
            method: Some(loadorder::Method::OpenMw),
            data_dirs,
            appid: None,
            loader_reads_mods: false,
        }
    }

    /// Folders plugins are read from, lowest priority first.
    pub fn plugin_dirs(&self) -> Vec<PathBuf> {
        if self.data_dirs.is_empty() { vec![self.target.clone()] } else { self.data_dirs.clone() }
    }

    /// A plugin's file (the highest-priority folder that has it; also as
    /// `.ghost`).
    pub fn find_plugin(&self, name: &str) -> Option<PathBuf> {
        let dirs = self.plugin_dirs();
        let found = |n: &str| dirs.iter().rev().find_map(|d| fomod::resolve_ci(d, n).filter(|p| p.is_file()));
        found(name).or_else(|| found(&format!("{name}.ghost")))
    }

    pub fn is_bethesda(&self) -> bool {
        self.plugins_txt.is_some()
    }

    /// Base game plugins that are installed, in their fixed order.
    pub fn present_base(&self) -> Vec<String> {
        self.base_plugins.iter().filter(|b| self.find_plugin(b).is_some()).cloned().collect()
    }

    /// Creation Club plugins the game loads by itself (listed in its
    /// `.ccc` file and present in the target folder), in list order.
    pub fn implicit_plugins(&self) -> Vec<String> {
        let Some(text) = self.ccc.as_ref().and_then(|c| std::fs::read_to_string(c).ok()) else { return Vec::new() };
        text.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !self.base_plugins.iter().any(|b| b.eq_ignore_ascii_case(l)))
            .filter_map(|l| fomod::resolve_ci(&self.target, l).filter(|p| p.is_file()).map(|_| l.to_owned()))
            .collect()
    }
}

/// Mod profiles (like Mod Organizer's): each keeps which mods are on and
/// their priority order. The active profile always mirrors `mods.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profiles {
    pub active: String,
    pub profiles: Vec<Profile>,
    /// Mods that were on before "all mods off", for "turn them back on".
    #[serde(default)]
    pub suspended: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    /// Mods on in this profile.
    pub enabled: Vec<String>,
    /// Priority order of every mod (later wins).
    pub order: Vec<String>,
}

pub const DEFAULT_PROFILE: &str = "Default";

/// Every file placed in the game by Hearth.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub target: PathBuf,
    /// Relative to `target`.
    pub files: Vec<Deployed>,
    /// Folders Hearth created (removed again when empty), deepest last.
    pub dirs: Vec<String>,
    /// The original `Plugins.txt` was saved (restore on undeploy).
    /// Older manifests only; see `order_backups`.
    #[serde(default)]
    pub plugins_backup: bool,
    /// Where replaced game files were moved (on the game's filesystem).
    #[serde(default)]
    pub backup_dir: Option<PathBuf>,
    /// Load order files (`Plugins.txt`, `loadorder.txt`) saved as
    /// `backup-<name>` in the mod store before Hearth wrote its own.
    #[serde(default)]
    pub order_backups: Vec<String>,
    /// Plugin modification times Hearth changed (Timestamp games), with
    /// their old value.
    #[serde(default)]
    pub mtimes: Vec<(String, i64)>,
    /// Plugins left out of `Plugins.txt` (name not in Windows-1252).
    #[serde(default)]
    pub skipped: Vec<String>,
    /// Ghosted plugins (`X.esp.ghost`) renamed to `X.esp` because they
    /// are on; ghosted again on undeploy.
    #[serde(default)]
    pub unghosted: Vec<String>,
    /// The game folder, for files deployed there (paths starting with
    /// [`GAME_PREFIX`]).
    #[serde(default)]
    pub game_dir: Option<PathBuf>,
}

/// Deployed paths starting with this are relative to the game folder
/// instead of the mod folder (`Data/`).
pub const GAME_PREFIX: &str = ":game/";

impl Manifest {
    /// Where a deployed path is on disk.
    pub fn abs(&self, path: &str) -> PathBuf {
        match (path.strip_prefix(GAME_PREFIX), &self.game_dir) {
            (Some(r), Some(g)) => g.join(r),
            _ => self.target.join(path),
        }
    }
}

/// A deployed path's place inside a backup folder (no `:` in names).
fn backup_rel(path: &str) -> String {
    match path.strip_prefix(GAME_PREFIX) {
        Some(r) => format!("_game/{r}"),
        None => path.to_owned(),
    }
}

/// Where a staged file of `m` goes, as a deployed path: target-relative,
/// or [`GAME_PREFIX`] + game-relative for game-folder mods (their
/// `Data/...` files still map onto the target).
fn deploy_key(m: &Mod, rel: &str, layout: &GameLayout) -> String {
    if !m.game_dir {
        return rel.to_owned();
    }
    if let Ok(sub) = layout.target.strip_prefix(&layout.game_dir) {
        let sub = sub.to_string_lossy().replace('\\', "/");
        if sub.is_empty() {
            return rel.to_owned();
        }
        let n = sub.len();
        if rel.len() > n && rel.as_bytes()[n] == b'/' && rel[..n].eq_ignore_ascii_case(&sub) {
            return rel[n + 1..].to_owned();
        }
    }
    format!("{GAME_PREFIX}{rel}")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deployed {
    pub path: String,
    pub from_mod: String,
    /// "hardlink" or "symlink".
    pub how: String,
    /// The game's own file was moved to backup/ first.
    pub backed_up: bool,
    /// Path inside the mod's staging root when it differs from `path`
    /// (game-folder mods).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
}

/// Mods of one game, in `<mods_root>/<game key>/`.
pub struct ModStore {
    pub dir: PathBuf,
}

impl ModStore {
    pub fn open(dir: PathBuf) -> Result<ModStore, ModError> {
        std::fs::create_dir_all(dir.join("staging")).map_err(io(&dir))?;
        Ok(ModStore { dir })
    }

    fn list_file(&self) -> PathBuf {
        self.dir.join("mods.json")
    }

    fn manifest_file(&self) -> PathBuf {
        self.dir.join("deployed.json")
    }

    /// Mods in priority order (first = lowest, last wins conflicts).
    pub fn mods(&self) -> Vec<Mod> {
        std::fs::read(self.list_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Saves the mod list and mirrors it into the active profile.
    pub fn save(&self, mods: &[Mod]) -> Result<(), ModError> {
        write_json(&self.list_file(), &mods)?;
        let mut p = self.profiles();
        let snap = snapshot(&p.active, mods);
        match p.profiles.iter_mut().find(|x| x.name == p.active) {
            Some(x) => *x = snap,
            None => p.profiles.push(snap),
        }
        write_json(&self.profiles_file(), &p)
    }

    fn profiles_file(&self) -> PathBuf {
        self.dir.join("profiles.json")
    }

    pub fn profiles(&self) -> Profiles {
        std::fs::read(self.profiles_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_else(|| Profiles {
            active: DEFAULT_PROFILE.into(),
            profiles: vec![snapshot(DEFAULT_PROFILE, &self.mods())],
            suspended: None,
        })
    }

    /// Makes `name` the active profile (a new one starts with every mod
    /// off). The caller deploys afterwards.
    pub fn switch_profile(&self, name: &str) -> Result<(), ModError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(ModError::State("a profile needs a name".into()));
        }
        let mut mods = self.mods();
        self.save(&mods)?; // current state into the old profile
        let mut p = self.profiles();
        let target = p.profiles.iter().find(|x| x.name == name).cloned().unwrap_or(Profile { name: name.into(), enabled: Vec::new(), order: Vec::new() });
        mods.sort_by_key(|m| target.order.iter().position(|o| *o == m.id).unwrap_or(usize::MAX));
        for m in &mut mods {
            m.enabled = target.enabled.contains(&m.id);
        }
        p.active = name.into();
        p.suspended = None;
        if !p.profiles.iter().any(|x| x.name == name) {
            p.profiles.push(target);
        }
        write_json(&self.profiles_file(), &p)?;
        self.save(&mods)
    }

    pub fn delete_profile(&self, name: &str) -> Result<(), ModError> {
        let mut p = self.profiles();
        if p.active == name {
            return Err(ModError::State("switch to another profile before deleting this one".into()));
        }
        p.profiles.retain(|x| x.name != name);
        write_json(&self.profiles_file(), &p)
    }

    /// "All mods off": remembers which were on, turns them off. The caller
    /// undeploys (or deploys, which then places nothing).
    pub fn suspend_all(&self) -> Result<usize, ModError> {
        let mut mods = self.mods();
        let on: Vec<String> = mods.iter().filter(|m| m.enabled).map(|m| m.id.clone()).collect();
        if on.is_empty() {
            return Ok(0);
        }
        for m in &mut mods {
            m.enabled = false;
        }
        self.save(&mods)?;
        let mut p = self.profiles();
        p.suspended = Some(on.clone());
        write_json(&self.profiles_file(), &p)?;
        Ok(on.len())
    }

    /// "Turn mods back on": the set that was on before `suspend_all`.
    pub fn resume_all(&self) -> Result<usize, ModError> {
        let mut p = self.profiles();
        let Some(on) = p.suspended.take() else { return Ok(0) };
        let mut mods = self.mods();
        for m in &mut mods {
            m.enabled = on.contains(&m.id);
        }
        self.save(&mods)?;
        let mut p2 = self.profiles();
        p2.suspended = None;
        write_json(&self.profiles_file(), &p2)?;
        Ok(on.len())
    }

    pub fn manifest(&self) -> Option<Manifest> {
        std::fs::read(self.manifest_file()).ok().and_then(|b| serde_json::from_slice(&b).ok())
    }

    /// Unpacks `archive` as a new mod (disabled until deployed by the
    /// caller enabling it). Refuses FOMOD installers (use [`Self::unpack`]).
    pub fn install_archive(&self, archive: &Path, name: Option<&str>, target: &Path) -> Result<Mod, ModError> {
        match self.unpack(archive, name, target)? {
            Unpacked::Ready(m) => Ok(m),
            Unpacked::Fomod(p) => {
                let name = p.name.clone();
                self.abandon(*p);
                Err(ModError::Fomod(name))
            }
        }
    }

    /// Unpacks `archive`: a plain mod is added (disabled) right away; a
    /// FOMOD stays pending until the player's choices are known.
    pub fn unpack(&self, archive: &Path, name: Option<&str>, target: &Path) -> Result<Unpacked, ModError> {
        let file = archive.file_name().and_then(|n| n.to_str()).unwrap_or("mod");
        let lower = file.to_ascii_lowercase();
        let ext = ARCHIVE_EXTS.iter().find(|x| lower.ends_with(*x)).map_or(0, |x| x.len());
        let stem = &file[..file.len() - ext];
        let name = name.map(str::to_owned).unwrap_or_else(|| stem.to_owned());
        let id = self.new_id(&name);
        let pending_dir = self.dir.join("pending").join(&id);
        let _ = std::fs::remove_dir_all(&pending_dir);
        std::fs::create_dir_all(&pending_dir).map_err(io(&pending_dir))?;
        let out = std::process::Command::new("tar")
            .arg("-xf")
            .arg(archive)
            .arg("-C")
            .arg(&pending_dir)
            .output()
            .map_err(|e| ModError::Unpack(archive.into(), e.to_string()))?;
        if !out.status.success() {
            let _ = std::fs::remove_dir_all(&pending_dir);
            return Err(ModError::Unpack(archive.into(), String::from_utf8_lossy(&out.stderr).trim().to_owned()));
        }
        if walk(&pending_dir).is_empty() {
            let _ = std::fs::remove_dir_all(&pending_dir);
            return Err(ModError::Empty(archive.into()));
        }
        // A script extender (its loader exe inside): the folder holding the
        // loader maps onto the game folder; `src/` (for programmers) goes.
        let extender = loaders::LOADERS.iter().find_map(|l| loaders::archive_root(l, &pending_dir).ok().map(|r| (l, r)));
        if let Some((_, r)) = &extender {
            let _ = std::fs::remove_dir_all(pending_dir.join(r).join("src"));
        }
        let game_dir = extender.is_some();
        // Archives may hide everything in one top folder ("MyMod-1.2/").
        let root = match &extender {
            Some((_, r)) => r.clone(),
            None => mod_root(&pending_dir, target),
        };
        if let Some(cfg) = fomod::resolve_ci(&pending_dir.join(&root), "fomod/ModuleConfig.xml").filter(|p| p.is_file()) {
            let bytes = std::fs::read(&cfg).map_err(io(&cfg))?;
            let installer = match fomod::Installer::parse(&bytes) {
                Ok(i) => i,
                Err(e) => {
                    let _ = std::fs::remove_dir_all(&pending_dir);
                    return Err(e.into());
                }
            };
            let name = if name == stem && !installer.name.is_empty() { installer.name.clone() } else { name };
            return Ok(Unpacked::Fomod(Box::new(PendingFomod {
                id,
                name,
                source: archive.display().to_string(),
                root: pending_dir.join(&root),
                raw: pending_dir,
                installer,
            })));
        }
        let source = archive.display().to_string();
        let mut mods = self.mods();
        // The same archive again (a repeated download, a reinstall):
        // replace that mod in place, keeping its id, on/off and position.
        if let Some(pos) = mods.iter().position(|m| m.source == source) {
            let old = mods[pos].clone();
            let staging = self.dir.join("staging").join(&old.id);
            let _ = std::fs::remove_dir_all(&staging);
            std::fs::rename(&pending_dir, &staging).map_err(io(&staging))?;
            let _ = std::fs::remove_dir(self.dir.join("pending"));
            let plugins = top_plugins(&staging.join(&root));
            mods[pos] = Mod { id: old.id, name: old.name, enabled: old.enabled, source, root, plugins, choices: None, game_dir };
            self.save(&mods)?;
            return Ok(Unpacked::Ready(mods[pos].clone()));
        }
        let staging = self.dir.join("staging").join(&id);
        std::fs::rename(&pending_dir, &staging).map_err(io(&staging))?;
        let _ = std::fs::remove_dir(self.dir.join("pending"));
        let plugins = top_plugins(&staging.join(&root));
        let mut m = Mod { id, name, enabled: false, source, root, plugins, choices: None, game_dir };
        // A newer build of an extender replaces the one Hearth installed
        // before (same place in the list, same on/off).
        if let Some((l, _)) = extender {
            m.name = l.name.to_owned();
            if let Some(pos) = mods.iter().position(|o| o.game_dir && self.dir.join("staging").join(&o.id).join(&o.root).join(l.loader_exe).exists()) {
                let old = mods.remove(pos);
                m.enabled = old.enabled;
                // Kept until the next deploy has taken its files out of
                // the game (hard links are recognised by their link count).
                let retired = self.dir.join("retired");
                let _ = std::fs::create_dir_all(&retired);
                let _ = std::fs::rename(self.dir.join("staging").join(&old.id), retired.join(&old.id));
                mods.insert(pos, m.clone());
                self.save(&mods)?;
                return Ok(Unpacked::Ready(m));
            }
        }
        mods.push(m.clone());
        self.save(&mods)?;
        Ok(Unpacked::Ready(m))
    }

    fn new_id(&self, name: &str) -> String {
        let mods = self.mods();
        let base = slug(name);
        let mut id = base.clone();
        let mut n = 2;
        while mods.iter().any(|m| m.id == id) || self.dir.join("staging").join(&id).exists() {
            id = format!("{base}-{n}");
            n += 1;
        }
        id
    }

    /// What a FOMOD may ask about this game: files in its target folder
    /// and the plugins that are active (base game + enabled mods).
    pub fn fomod_context(&self, layout: &GameLayout) -> fomod::Context {
        let mut ctx = fomod::Context::default();
        if let Ok(rd) = std::fs::read_dir(&layout.target) {
            ctx.present.extend(rd.flatten().map(|e| e.file_name().to_string_lossy().to_ascii_lowercase()));
        }
        for m in self.mods() {
            ctx.present.extend(m.plugins.iter().map(|p| p.to_ascii_lowercase()));
        }
        for p in load_order(&layout.base_plugins, &self.mods()) {
            ctx.active.insert(p.to_ascii_lowercase());
        }
        ctx
    }

    /// Builds the mod from the chosen FOMOD files and adds it (disabled).
    pub fn finish_fomod(&self, p: PendingFomod, sel: &fomod::Selection, ctx: &fomod::Context) -> Result<Mod, ModError> {
        let files = p.installer.files(sel, ctx);
        let plan = fomod::plan(&p.root, &files).map_err(ModError::State)?;
        if plan.is_empty() {
            return Err(ModError::State(format!("{}: these choices install no files", p.name)));
        }
        let staging = self.dir.join("staging").join(&p.id);
        let _ = std::fs::remove_dir_all(&staging);
        for (rel, src) in &plan {
            safe_rel(rel)?;
            let dst = staging.join(rel);
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent).map_err(io(parent))?;
            }
            // Same filesystem: link (instant); the raw copy goes away after.
            if std::fs::hard_link(src, &dst).is_err() {
                std::fs::copy(src, &dst).map_err(io(&dst))?;
            }
        }
        let choices = p.installer.to_choices(sel, ctx);
        let plugins = top_plugins(&staging);
        let mut mods = self.mods();
        // Reinstalling the same archive (other choices, a repeated
        // download) replaces the earlier install of it.
        let mut m = Mod { id: p.id.clone(), name: p.name.clone(), enabled: false, source: p.source.clone(), root: String::new(), plugins, choices: Some(choices), game_dir: false };
        if let Some(pos) = mods.iter().position(|x| x.source == p.source && x.id != p.id) {
            let old = mods.remove(pos);
            let _ = std::fs::remove_dir_all(self.dir.join("staging").join(&old.id));
            m.enabled = old.enabled;
            mods.insert(pos, m.clone());
        } else {
            mods.push(m.clone());
        }
        self.save(&mods)?;
        self.abandon(p);
        Ok(m)
    }

    /// Drops a pending FOMOD's unpacked files.
    pub fn abandon(&self, p: PendingFomod) {
        if p.raw.starts_with(self.dir.join("pending")) {
            let _ = std::fs::remove_dir_all(&p.raw);
        }
        let _ = std::fs::remove_dir(self.dir.join("pending"));
    }

    /// Removes a mod (undeploy first).
    pub fn remove(&self, id: &str) -> Result<(), ModError> {
        let mut mods = self.mods();
        mods.retain(|m| m.id != id);
        self.save(&mods)?;
        let dir = self.dir.join("staging").join(id);
        if dir.starts_with(self.dir.join("staging")) && dir != self.dir.join("staging") {
            std::fs::remove_dir_all(&dir).map_err(io(&dir))?;
        }
        Ok(())
    }

    /// Takes every placed file out of the game and puts back what was
    /// replaced. Files the user changed since (not ours any more) are left.
    pub fn undeploy(&self, layout: &GameLayout) -> Result<usize, ModError> {
        let Some(m) = self.manifest() else { return Ok(0) };
        let backup = m.backup_dir.clone().unwrap_or_else(|| self.dir.join("backup"));
        for n in &m.unghosted {
            let (plain, ghost) = (m.target.join(n), m.target.join(format!("{n}.ghost")));
            if plain.exists() && !ghost.exists() {
                let _ = std::fs::rename(&plain, &ghost);
            }
        }
        // Modification times first, while the files are still there.
        for (name, old) in &m.mtimes {
            if let Some(p) = fomod::resolve_ci(&m.target, name).filter(|p| p.exists()) {
                let _ = loadorder::set_mtime(&p, *old);
            }
        }
        let mut removed = 0;
        for f in m.files.iter().rev() {
            let dst = m.abs(&f.path);
            let src = self.staged_path(&f.from_mod, f.src.as_deref().unwrap_or(&f.path));
            if is_ours(&dst, src.as_deref(), &f.how) {
                std::fs::remove_file(&dst).map_err(io(&dst))?;
                removed += 1;
            }
            if f.backed_up {
                let b = backup.join(backup_rel(&f.path));
                if b.exists() && dst.symlink_metadata().is_err() {
                    move_file(&b, &dst)?;
                }
            }
        }
        for d in m.dirs.iter().rev() {
            let _ = std::fs::remove_dir(m.abs(d));
        }
        if m.backup_dir.is_some() {
            remove_empty_dirs(&backup);
        }
        // The load order files were written by the last deploy: remove
        // them and put back the user's own.
        if let Some(p) = &layout.plugins_txt {
            let method = layout.method.unwrap_or(loadorder::Method::Asterisk);
            let mut saved = m.order_backups.clone();
            if m.plugins_backup && saved.is_empty() {
                saved.push(file_name(p));
            }
            for f in loadorder::files(method, p) {
                let b = self.dir.join(format!("backup-{}", file_name(&f)));
                // Never delete the game's own ini; it is always backed up.
                if method.replaces_file() || b.exists() {
                    let _ = std::fs::remove_file(&f);
                }
                if saved.contains(&file_name(&f)) && b.exists() {
                    move_file(&b, &f)?;
                }
            }
        }
        std::fs::remove_file(self.manifest_file()).map_err(io(&self.manifest_file()))?;
        Ok(removed)
    }

    fn staged_path(&self, mod_id: &str, rel: &str) -> Option<PathBuf> {
        let m = self.mods().into_iter().find(|m| m.id == mod_id)?;
        Some(self.dir.join("staging").join(&m.id).join(&m.root).join(rel))
    }

    /// Makes the game match the enabled mods: undeploy, then link every
    /// winning file and write the plugin load order. Returns files placed.
    pub fn deploy(&self, layout: &GameLayout) -> Result<usize, ModError> {
        self.undeploy(layout)?;
        let _ = std::fs::remove_dir_all(self.dir.join("retired"));
        if layout.loader_reads_mods {
            // me3 loads them from staging: the game folder stays vanilla.
            return Ok(0);
        }
        let mods = self.mods();
        // Winner per relative path: later (higher priority) mods override.
        // Keyed by deployed path; value: the mod and its staged path.
        let mut winners: std::collections::BTreeMap<String, (&Mod, String)> = std::collections::BTreeMap::new();
        for m in mods.iter().filter(|m| m.enabled) {
            for rel in walk(&self.dir.join("staging").join(&m.id).join(&m.root)) {
                safe_rel(&rel)?;
                // Later mods win; keys differing only in case are one file.
                let key = deploy_key(m, &rel, layout);
                if let Some(old) = winners.keys().find(|k| k.eq_ignore_ascii_case(&key) && **k != key).cloned() {
                    winners.remove(&old);
                }
                winners.insert(key, (m, rel));
            }
        }
        let same_fs = same_device(&self.dir, &layout.target);
        // Replaced game files are kept on the game's own filesystem, so
        // backing up is a rename (instant), never a copy of game data.
        let backup = if same_fs { self.dir.join("backup") } else { layout.game_dir.join(".hearth-backup") };
        let mut manifest = Manifest { target: layout.target.clone(), backup_dir: Some(backup.clone()), game_dir: Some(layout.game_dir.clone()), ..Manifest::default() };
        for (key, (m, staged)) in &winners {
            let rel = key;
            let src = self.dir.join("staging").join(&m.id).join(&m.root).join(staged);
            let dst = manifest.abs(rel);
            // Folders on the way that Hearth creates.
            let mut created = Vec::new();
            let mut cur = String::new();
            for c in rel.split('/').collect::<Vec<_>>().iter().rev().skip(1).rev() {
                if !cur.is_empty() {
                    cur.push('/');
                }
                cur.push_str(c);
                if cur.len() + 1 == GAME_PREFIX.len() && GAME_PREFIX.starts_with(&cur) {
                    continue;
                }
                if !manifest.abs(&cur).exists() {
                    created.push(cur.clone());
                }
            }
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent).map_err(io(parent))?;
            }
            manifest.dirs.extend(created);
            let mut backed_up = false;
            if dst.symlink_metadata().is_ok() {
                let b = backup.join(backup_rel(rel));
                std::fs::create_dir_all(b.parent().unwrap_or(&backup)).map_err(io(&backup))?;
                move_file(&dst, &b)?;
                backed_up = true;
            }
            let how = if same_fs && std::fs::hard_link(&src, &dst).is_ok() {
                "hardlink"
            } else {
                std::os::unix::fs::symlink(&src, &dst).map_err(io(&dst))?;
                "symlink"
            };
            manifest.files.push(Deployed { path: rel.clone(), from_mod: m.id.clone(), how: how.into(), backed_up, src: (staged != rel).then(|| staged.clone()) });
            // Written as it goes: a crash halfway still leaves an exact undo.
            if manifest.files.len().is_multiple_of(200) {
                write_json(&self.manifest_file(), &manifest)?;
            }
        }
        if let (Some(p), Some(method)) = (&layout.plugins_txt, layout.method) {
            let entries = self.plugin_list(layout);
            for e in entries.iter().filter(|e| e.active) {
                let ghost = layout.target.join(format!("{}.ghost", e.name));
                if ghost.exists() && fomod::resolve_ci(&layout.target, &e.name).is_none_or(|p| !p.exists()) {
                    std::fs::rename(&ghost, layout.target.join(&e.name)).map_err(io(&ghost))?;
                    manifest.unghosted.push(e.name.clone());
                }
            }
            // Save the user's own files first (written as we go, so a
            // failure later still restores them).
            for f in loadorder::files(method, p) {
                if f.exists() {
                    let b = self.dir.join(format!("backup-{}", file_name(&f)));
                    if method.replaces_file() {
                        move_file(&f, &b)?;
                    } else {
                        // Morrowind.ini: edited in place, so copy it.
                        std::fs::copy(&f, &b).map_err(io(&b))?;
                    }
                    manifest.order_backups.push(file_name(&f));
                    write_json(&self.manifest_file(), &manifest)?;
                }
            }
            let base = layout.present_base();
            let implicit = layout.implicit_plugins();
            // Starfield removes blueprint and BlueprintShips plugins from
            // plugins.txt; blueprint masters keep their order through file
            // times instead (libloadorder asterisk_based.rs, facts).
            let mut hidden = Vec::new();
            let mut blueprints = Vec::new();
            if layout.appid == Some(loadorder::STARFIELD) {
                for e in &entries {
                    let h = layout.find_plugin(&e.name).and_then(|f| plugins::read_header(&f).ok());
                    let bp = h.as_ref().is_some_and(plugins::is_blueprint);
                    if bp || e.name.to_ascii_lowercase().starts_with("blueprintships-") {
                        hidden.push(e.name.clone());
                    }
                    if bp && h.as_ref().is_some_and(|h| plugins::is_master(&e.name, Some(h))) {
                        blueprints.push(e.clone());
                    }
                }
            }
            let (skipped, mut mtimes) = loadorder::write_hiding(method, p, &layout.target, &base, &implicit, &hidden, &entries).map_err(io(p))?;
            if !blueprints.is_empty() {
                mtimes.extend(loadorder::set_times(&layout.target, &[], &blueprints).map_err(io(p))?);
            }
            manifest.skipped = skipped;
            manifest.mtimes = mtimes;
        }
        let n = manifest.files.len();
        write_json(&self.manifest_file(), &manifest)?;
        Ok(n)
    }

    fn plugin_order_file(&self) -> PathBuf {
        self.dir.join("plugin-order.json")
    }

    /// The plugin order chosen by a sort or a collection (may name plugins
    /// that are not installed; those are skipped).
    pub fn plugin_order(&self) -> Vec<String> {
        std::fs::read(self.plugin_order_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn set_plugin_order(&self, order: &[String]) -> Result<(), ModError> {
        write_json(&self.plugin_order_file(), order)
    }

    /// The user's own load order and active plugins, as they were before
    /// Hearth wrote anything (read from the backups while deployed).
    fn user_plugins(&self, layout: &GameLayout) -> (Vec<String>, std::collections::HashSet<String>) {
        let (Some(p), Some(method)) = (&layout.plugins_txt, layout.method) else { return Default::default() };
        let manifest = self.manifest();
        let backup_of = |f: &Path| -> Option<PathBuf> {
            match &manifest {
                None => Some(f.to_path_buf()),
                Some(m) => {
                    let n = file_name(f);
                    (m.order_backups.contains(&n) || (m.plugins_backup && f == p.as_path())).then(|| self.dir.join(format!("backup-{n}")))
                }
            }
        };
        let active: std::collections::HashSet<String> = backup_of(p)
            .and_then(|f| std::fs::read(f).ok())
            .map(|b| loadorder::parse_plugins_txt(&b, method).into_iter().filter(|e| e.active).map(|e| e.name.to_lowercase()).collect())
            .unwrap_or_default();
        let order = match method {
            loadorder::Method::Timestamp | loadorder::Method::Ini => {
                // While deployed, the times Hearth changed are taken back.
                let mut v = loadorder::existing_order(method, p, &layout.target);
                if let Some(m) = &manifest
                    && !m.mtimes.is_empty()
                {
                    use std::os::unix::fs::MetadataExt;
                    let time = |n: &String| {
                        m.mtimes.iter().find(|(x, _)| x.eq_ignore_ascii_case(n)).map(|x| x.1).or_else(|| fomod::resolve_ci(&layout.target, n).and_then(|f| std::fs::metadata(f).ok()).map(|md| md.mtime()))
                    };
                    v.sort_by_key(|n| time(n).unwrap_or(0));
                }
                v
            }
            loadorder::Method::Textfile => {
                let lo = p.with_file_name("loadorder.txt");
                backup_of(&lo)
                    .and_then(|f| std::fs::read_to_string(f).ok())
                    .map(|t| t.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_owned).collect())
                    .unwrap_or_default()
            }
            loadorder::Method::Asterisk | loadorder::Method::OpenMw => {
                backup_of(p).and_then(|f| std::fs::read(f).ok()).map(|b| loadorder::parse_plugins_txt(&b, method).into_iter().map(|e| e.name).collect()).unwrap_or_default()
            }
        };
        (order, active)
    }

    /// The whole load order with active state: installed base game
    /// plugins, the Creation Club plugins the game loads itself, then every
    /// other plugin (the enabled mods' and those installed outside Hearth),
    /// ordered by the saved order (sort/collection), then the game's own
    /// existing order, then mod priority. Plugins installed outside Hearth
    /// keep the on/off state the user gave them.
    pub fn plugin_list(&self, layout: &GameLayout) -> Vec<loadorder::Entry> {
        use loadorder::Entry;
        let base = layout.present_base();
        let implicit = layout.implicit_plugins();
        let fixed: Vec<String> = base.iter().chain(implicit.iter()).cloned().collect();
        let is_fixed = |n: &str| fixed.iter().any(|f| f.eq_ignore_ascii_case(n));
        let mods = self.mods();
        let mod_plugins: Vec<String> = load_order(&[], &mods);
        let any_mod_plugin = |n: &str| mods.iter().flat_map(|m| m.plugins.iter()).any(|p| p.eq_ignore_ascii_case(n));
        let (user_order, user_active) = self.user_plugins(layout);
        // Plugins installed outside Hearth; `X.esp.ghost` (hidden by a tool)
        // counts as X.esp, off unless turned on here.
        let mut outside: Vec<String> = Vec::new();
        let names: Vec<String> = layout.plugin_dirs().iter().flat_map(|d| std::fs::read_dir(d).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect::<Vec<_>>()).unwrap_or_default()).collect();
        for n in names {
            let name = n.strip_suffix(".ghost").map(str::to_owned).unwrap_or(n);
            if is_plugin(&name) && !is_fixed(&name) && !any_mod_plugin(&name) && !outside.iter().any(|o| o.eq_ignore_ascii_case(&name)) {
                outside.push(name);
            }
        }
        let states = self.plugin_states();
        let mut rest: Vec<String> = Vec::new();
        let add = |n: &str, rest: &mut Vec<String>| {
            let pick = mod_plugins.iter().chain(outside.iter()).find(|x| x.eq_ignore_ascii_case(n));
            if let Some(x) = pick
                && !rest.iter().any(|r| r.eq_ignore_ascii_case(x))
            {
                rest.push(x.clone());
            }
        };
        for n in self.plugin_order().iter().chain(user_order.iter()).chain(mod_plugins.iter()) {
            add(n, &mut rest);
        }
        let mut leftover: Vec<String> = outside.iter().filter(|o| !rest.iter().any(|r| r.eq_ignore_ascii_case(o))).cloned().collect();
        leftover.sort_by_key(|n| n.to_lowercase());
        rest.extend(leftover);
        let list: Vec<Entry> = fixed
            .into_iter()
            .map(|name| Entry { name, active: true })
            .chain(rest.into_iter().map(|name| {
                let chosen = states.iter().find(|(k, _)| k.eq_ignore_ascii_case(&name)).map(|(_, v)| *v);
                // A mod's plugin: on with its mod (unless turned off here);
                // others: as the user set them in the game or here.
                let active = if any_mod_plugin(&name) {
                    mod_plugins.iter().any(|m| m.eq_ignore_ascii_case(&name)) && chosen.unwrap_or(true)
                } else {
                    chosen.unwrap_or_else(|| user_active.contains(&name.to_lowercase()))
                };
                Entry { name, active }
            }))
            .collect();
        // Starfield loads BlueprintShips-X.esm whenever a plugin X (.esm,
        // .esp or .esl) is active, listed or not (libloadorder facts).
        let mut list = list;
        if layout.appid == Some(loadorder::STARFIELD) {
            let active: Vec<String> = list.iter().filter(|e| e.active).map(|e| e.name.to_lowercase()).collect();
            for e in list.iter_mut() {
                let l = e.name.to_lowercase();
                if let Some(base) = l.strip_prefix("blueprintships-").and_then(|r| r.strip_suffix(".esm")) {
                    let base = base.to_owned();
                    if [".esm", ".esp", ".esl"].iter().any(|x| active.contains(&format!("{base}{x}"))) {
                        e.active = true;
                    }
                }
            }
        }
        list
    }

    fn plugin_states_file(&self) -> PathBuf {
        self.dir.join("plugin-states.json")
    }

    /// Plugins the user turned on or off in Hearth (name → on).
    pub fn plugin_states(&self) -> std::collections::BTreeMap<String, bool> {
        std::fs::read(self.plugin_states_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Turns one plugin on or off (a plugin installed outside Hearth, or
    /// one of several in a mod) and redeploys. Base game plugins stay on.
    pub fn set_plugin_active(&self, layout: &GameLayout, name: &str, on: bool) -> Result<(), ModError> {
        if layout.present_base().iter().chain(layout.implicit_plugins().iter()).any(|b| b.eq_ignore_ascii_case(name)) {
            return Err(ModError::State(format!("{name} is part of the game and is always on")));
        }
        let mut st = self.plugin_states();
        st.retain(|k, _| !k.eq_ignore_ascii_case(name));
        st.insert(name.to_owned(), on);
        write_json(&self.plugin_states_file(), &st)?;
        self.deploy(layout)?;
        Ok(())
    }

    /// Names of [`Self::plugin_list`] (the whole load order).
    pub fn load_order(&self, layout: &GameLayout) -> Vec<String> {
        self.plugin_list(layout).into_iter().map(|e| e.name).collect()
    }

    fn rules_file(&self) -> PathBuf {
        self.dir.join("hearth-rules.yaml")
    }

    /// The user's own load order rules (Hearth writes `hearth-rules.yaml`;
    /// a LOOT `userlist.yaml` dropped into the same folder is read too).
    pub fn user_rules(&self) -> loot::UserRules {
        std::fs::read_to_string(self.rules_file())
            .ok()
            .and_then(|t| loot::masterlist::Metadata::parse(&t, None).ok())
            .map(|m| loot::UserRules::from_metadata(&m))
            .unwrap_or_default()
    }

    pub fn set_user_rules(&self, r: &loot::UserRules) -> Result<(), ModError> {
        let f = self.rules_file();
        std::fs::write(&f, r.to_yaml()).map_err(io(&f))
    }

    fn user_metadata(&self) -> loot::masterlist::Metadata {
        let mut m = loot::masterlist::Metadata::default();
        for f in [self.dir.join("userlist.yaml"), self.rules_file()] {
            if let Some(x) = std::fs::read_to_string(&f).ok().and_then(|t| loot::masterlist::Metadata::parse(&t, None).ok()) {
                m.add_user(&x);
            }
        }
        m
    }

    /// Sorts the load order (Hearth's LOOT-style sort: masters, rules from
    /// `community` (a LOOT masterlist) and the user, groups, record
    /// overlaps), saves it and redeploys. Bethesda games only. On a rule
    /// cycle nothing changes and the report says why.
    pub fn sort_plugins(&self, layout: &GameLayout, community: Option<&loot::masterlist::Metadata>) -> Result<loot::Report, ModError> {
        self.sort_plugins_with(layout, community, true)
    }

    /// Sorts; with `apply` false only reports (LOOT's "sort, then apply or
    /// discard"); [`Self::apply_order`] applies a report's order later.
    pub fn sort_plugins_with(&self, layout: &GameLayout, community: Option<&loot::masterlist::Metadata>, apply: bool) -> Result<loot::Report, ModError> {
        if !layout.is_bethesda() {
            return Err(ModError::State("this game has no plugin load order".into()));
        }
        // Deploy first: conditions and headers read the game as it will run.
        self.deploy(layout)?;
        // Base game, then the Creation Club plugins the game loads itself:
        // both fixed; then everything else (what the sort may move).
        let list = self.plugin_list(layout);
        let order: Vec<String> = list.iter().map(|e| e.name.clone()).collect();
        let active: Vec<String> = list.iter().filter(|e| e.active).map(|e| e.name.clone()).collect();
        let implicit = layout.implicit_plugins();
        let fixed = layout.present_base().len() + implicit.len();
        let (data, data_notes) = plugin_data(layout, &order, fixed);
        let mut meta = community.cloned().unwrap_or_default();
        meta.add_user(&self.user_metadata());
        let headers = data.iter().filter_map(|d| Some((d.name.to_ascii_lowercase(), d.header.clone()?))).collect();
        let cache_file = self.dir.join("crc-cache.json");
        let cache = std::fs::read(&cache_file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let masters_by_ext = layout.method.is_some_and(|m| m.masters_by_extension());
        let env = loot::GameEnv::new(&layout.target, &active, headers)
            .with_crc_cache(cache)
            .masters_by_extension(masters_by_ext)
            .with_dirs(layout.plugin_dirs())
            .masters_first(layout.method != Some(loadorder::Method::OpenMw))
            .starfield(layout.appid == Some(loadorder::STARFIELD));
        let mut report = loot::sort(&order, fixed, &data, &meta, &env);
        report.notes.extend(data_notes);
        self.check_limits(layout, &list, &data, &mut report);
        let _ = write_json(&cache_file, &env.crc_cache());
        if report.cycle.is_none() && apply {
            self.apply_order(layout, &report.order)?;
        }
        Ok(report)
    }

    /// Applies a sorted order (from a report): the order before it is kept
    /// for "undo last sort", then the game is redeployed.
    pub fn apply_order(&self, layout: &GameLayout, order: &[String]) -> Result<(), ModError> {
        let fixed = layout.present_base().len() + layout.implicit_plugins().len();
        let before = self.load_order(layout);
        // Keep the last orders (LOOT keeps backups of earlier load orders).
        let mut history = self.sort_history();
        history.push(before[fixed.min(before.len())..].to_vec());
        let extra = history.len().saturating_sub(SORT_HISTORY);
        history.drain(..extra);
        write_json(&self.dir.join("plugin-order-history.json"), &history)?;
        let mine: Vec<String> = order.iter().filter(|p| !layout.present_base().iter().chain(layout.implicit_plugins().iter()).any(|b| b.eq_ignore_ascii_case(p))).cloned().collect();
        self.set_plugin_order(&mine)?;
        self.deploy(layout)?;
        Ok(())
    }

    /// Puts back the load order from before the last sort, and redeploys.
    pub fn undo_sort(&self, layout: &GameLayout) -> Result<bool, ModError> {
        let mut history = self.sort_history();
        let Some(before) = history.pop() else { return Ok(false) };
        self.set_plugin_order(&before)?;
        write_json(&self.dir.join("plugin-order-history.json"), &history)?;
        let _ = std::fs::remove_file(self.dir.join("plugin-order-before-sort.json"));
        self.deploy(layout)?;
        Ok(true)
    }

    /// Earlier load orders (oldest first), for undoing applied sorts one by
    /// one. An undo file from older Hearth versions counts as one.
    pub fn sort_history(&self) -> Vec<Vec<String>> {
        let mut h: Vec<Vec<String>> = std::fs::read(self.dir.join("plugin-order-history.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        if h.is_empty()
            && let Some(old) = std::fs::read(self.dir.join("plugin-order-before-sort.json")).ok().and_then(|b| serde_json::from_slice::<Vec<String>>(&b).ok())
        {
            h.push(old);
        }
        h
    }

    /// The game's plugin limits and light plugin rules (Skyrim SE/Fallout
    /// 4), added to the report:
    /// - at most 255 active full plugins (254 slots + the FE light slot in
    ///   Skyrim SE/Fallout 4) and 4096 active light plugins (libloadorder
    ///   docs, "Active Plugins");
    /// - a light plugin's new records must use object ids in its range
    ///   ([`plugins::light_range`]), or the game mixes up its records.
    fn check_limits(&self, layout: &GameLayout, list: &[loadorder::Entry], data: &[loot::PluginData], report: &mut loot::Report) {
        use loot::masterlist::Level;
        // Plugins made for an older version of the game (LOOT's minimum
        // header version check, e.g. Skyrim plugins in Skyrim SE).
        if let Some(min) = layout.appid.and_then(loadorder::game).map(|g| g.min_header) {
            for d in data {
                if let Some(h) = d.header.as_ref().filter(|h| !h.is_tes3() && h.version100 > 0 && h.version100 < min) {
                    report.notes.push(loot::Note {
                        plugin: Some(d.name.clone()),
                        level: Level::Warn,
                        text: format!(
                            "{} has a header version of {:.2}, lower than this game's minimum of {:.2}: it was made for an older version of the game and may break it. Use a version made for this game (or convert it with the game's Creation Kit).",
                            d.name,
                            h.version100 as f32 / 100.0,
                            min as f32 / 100.0
                        ),
                    });
                }
            }
        }
        let lights_exist = layout.method == Some(loadorder::Method::Asterisk);
        let header = |n: &str| data.iter().find(|d| d.name.eq_ignore_ascii_case(n)).and_then(|d| d.header.as_ref());
        let starfield = layout.appid == Some(loadorder::STARFIELD);
        let is_light = |n: &str| {
            lights_exist
                && match header(n) {
                    Some(h) if starfield => plugins::starfield_scale(n, h) == plugins::Scale::Small,
                    Some(h) => h.light || n.to_ascii_lowercase().ends_with(".esl"),
                    None => n.to_ascii_lowercase().ends_with(".esl"),
                }
        };
        let active: Vec<&str> = list.iter().filter(|e| e.active).map(|e| e.name.as_str()).collect();
        let lights = active.iter().filter(|n| is_light(n)).count();
        let full = active.len() - lights;
        let max_full = if lights_exist && lights > 0 { 254 } else { 255 };
        if full > max_full {
            report.notes.insert(0, loot::Note { plugin: None, level: Level::Error, text: format!("{full} full plugins are on; the game loads at most {max_full}. Turn some off or use light (ESL) versions.") });
        }
        if lights > 4096 {
            report.notes.insert(0, loot::Note { plugin: None, level: Level::Error, text: format!("{lights} light plugins are on; the game loads at most 4096.") });
        }
        if lights_exist {
            let fo4 = layout.ccc.as_ref().is_some_and(|c| c.ends_with("Fallout4.ccc"));
            // Starfield light plugins may use 0x000–0xFFF (esplugin facts).
            for d in data.iter().filter(|d| is_light(&d.name)) {
                let (Some(h), Some(r)) = (d.header.as_ref(), d.records.as_ref()) else { continue };
                let (lo, hi) = if starfield { (0, 0xFFF) } else { plugins::light_range(fo4, h.version100) };
                if let Some((a, b)) = r.own_range
                    && (a < lo || b > hi)
                {
                    report.notes.insert(0, loot::Note {
                        plugin: Some(d.name.clone()),
                        level: Level::Error,
                        text: format!("{} is a light plugin but has new records outside {lo:#05X}–{hi:#05X} (found {a:#X}–{b:#X}); the game will mix up its records. Use a full (non-light) version.", d.name),
                    });
                }
            }
        }
    }

    /// Moves a mod one step up or down in priority.
    pub fn reorder(&self, id: &str, later: bool) -> Result<(), ModError> {
        let mut mods = self.mods();
        let Some(i) = mods.iter().position(|m| m.id == id) else { return Ok(()) };
        let j = if later { i + 1 } else { i.wrapping_sub(1) };
        if j < mods.len() {
            mods.swap(i, j);
            self.save(&mods)?;
        }
        Ok(())
    }

    pub fn set_enabled(&self, id: &str, on: bool) -> Result<(), ModError> {
        let mut mods = self.mods();
        for m in mods.iter_mut().filter(|m| m.id == id) {
            m.enabled = on;
        }
        self.save(&mods)
    }
}

fn snapshot(name: &str, mods: &[Mod]) -> Profile {
    Profile {
        name: name.into(),
        enabled: mods.iter().filter(|m| m.enabled).map(|m| m.id.clone()).collect(),
        order: mods.iter().map(|m| m.id.clone()).collect(),
    }
}

/// Base game plugins, then enabled mods' plugins in priority order.
pub fn load_order(base: &[String], mods: &[Mod]) -> Vec<String> {
    let mut out: Vec<String> = base.to_vec();
    for p in mods.iter().filter(|m| m.enabled).flat_map(|m| m.plugins.iter()) {
        if !out.iter().any(|x| x.eq_ignore_ascii_case(p)) {
            out.push(p.clone());
        }
    }
    out
}


/// Everything the sort reads from the plugins of `order` (the first
/// `fixed` are the base game, whose records are not needed): headers,
/// records (with each game's FormID rules) and archive assets.
pub fn plugin_data(layout: &GameLayout, order: &[String], fixed: usize) -> (Vec<loot::PluginData>, Vec<loot::Note>) {
    let starfield = layout.appid == Some(loadorder::STARFIELD);
    let target_files: Vec<String> = std::fs::read_dir(&layout.target)
        .map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    let data: Vec<loot::PluginData> = order
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let path = layout.find_plugin(p);
            let header = path.as_ref().and_then(|f| plugins::read_header(f).ok());
            // Base game files are huge and fixed: their records are not needed.
            let records = if i < fixed { None } else { path.as_ref().zip(header.as_ref()).and_then(|(f, h)| plugins::read_records(f, p, h).ok()) };
            // Archives the plugin loads (not for the fixed base game).
            let assets = match layout.archive_rule.filter(|_| i >= fixed) {
                Some(rule) => {
                    let keys: Vec<u64> = archives::loaded_by(p, &target_files, rule)
                        .iter()
                        .filter_map(|a| archives::read_paths(&layout.target.join(a)).ok())
                        .flatten()
                        .map(|x| loot::asset_key(&x))
                        .collect();
                    (!keys.is_empty()).then_some(keys)
                }
                None => None,
            };
            loot::PluginData { name: p.clone(), header, records, assets }
        })
        .collect();
    let mut data = data;
    let mut notes: Vec<loot::Note> = Vec::new();
    // Morrowind: an override is a record its masters also have, so the
    // masters' records are read once each.
    if data.iter().any(|d| d.records.as_ref().is_some_and(|r| r.overrides.is_none())) {
        let mut cache: std::collections::HashMap<String, Option<std::collections::HashSet<u64>>> = std::collections::HashMap::new();
        let mut keys_of = |m: &str| -> Option<std::collections::HashSet<u64>> {
            cache
                .entry(m.to_lowercase())
                .or_insert_with(|| {
                    let f = layout.find_plugin(m)?;
                    let h = plugins::read_header(&f).ok()?;
                    Some(plugins::read_records(&f, m, &h).ok()?.keys.into_iter().collect())
                })
                .clone()
        };
        for d in data.iter_mut() {
            let masters = d.header.as_ref().map(|h| h.masters.clone()).unwrap_or_default();
            if let Some(r) = d.records.as_mut().filter(|r| r.overrides.is_none()) {
                let mut all = std::collections::HashSet::new();
                let mut missing = false;
                for m in &masters {
                    match keys_of(m) {
                        Some(k) => all.extend(k),
                        None => missing = true,
                    }
                }
                // A missing master: all records count (LOOT docs).
                r.overrides = Some(if missing { r.keys.len() } else { plugins::count_overrides(&r.keys, &all) });
            }
        }
    }
    // Starfield: FormIDs name masters by their scale, so every master's
    // header is needed (as in LOOT, which fails without them).
    if starfield {
        for d in data.iter_mut() {
            let Some(h) = d.header.clone() else { continue };
            if order.iter().position(|o| o == &d.name).is_some_and(|i| i < fixed) {
                continue;
            }
            let mut ms = Vec::new();
            let mut missing = None;
            for m in &h.masters {
                match layout.find_plugin(m).and_then(|f| plugins::read_header(&f).ok()) {
                    Some(mh) => ms.push((m.clone(), plugins::starfield_scale(m, &mh))),
                    None => missing = Some(m.clone()),
                }
            }
            match (missing, layout.find_plugin(&d.name)) {
                (Some(m), _) => {
                    d.records = None;
                    notes.push(loot::Note {
                        plugin: Some(d.name.clone()),
                        level: loot::masterlist::Level::Error,
                        text: format!("{} needs {m}, which is not installed; Starfield plugins cannot be compared without all their masters", d.name),
                    });
                }
                (None, Some(f)) => d.records = plugins::read_records_starfield(&f, &d.name, &h, plugins::starfield_scale(&d.name, &h), &ms).ok(),
                _ => {}
            }
        }
    }
    (data, notes)
}

/// Plugin files at the top of a mod folder (where the game loads them).
fn top_plugins(dir: &Path) -> Vec<String> {
    walk(dir).into_iter().filter(|p| !p.contains('/') && is_plugin(p)).collect()
}

/// Plugin file names (OpenMW adds `.omwaddon`, `.omwgame` and the
/// record-less `.omwscripts`).
fn is_plugin(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    [".esp", ".esm", ".esl", ".omwaddon", ".omwgame", ".omwscripts"].iter().any(|x| l.ends_with(x))
}

/// Is `dst` still the file Hearth placed (same inode, or our symlink)?
fn is_ours(dst: &Path, src: Option<&Path>, how: &str) -> bool {
    use std::os::unix::fs::MetadataExt;
    match how {
        "symlink" => std::fs::read_link(dst).ok().as_deref() == src,
        _ => match (std::fs::symlink_metadata(dst), src.map(std::fs::metadata)) {
            (Ok(a), Some(Ok(b))) => a.ino() == b.ino() && a.dev() == b.dev(),
            // Staging gone: a file with more than one link was ours.
            (Ok(a), _) => a.nlink() > 1,
            _ => false,
        },
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Moves a file; across filesystems (the game on another drive) it is
/// copied with its modification time kept (Oblivion-era games order
/// plugins by it), then the original removed.
fn move_file(from: &Path, to: &Path) -> Result<(), ModError> {
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(18) || e.kind() == std::io::ErrorKind::CrossesDevices => {
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent).map_err(io(parent))?;
            }
            let md = std::fs::metadata(from).map_err(io(from))?;
            let tmp = to.with_extension("hearth-part");
            std::fs::copy(from, &tmp).map_err(io(&tmp))?;
            if let Ok(t) = md.modified() {
                let _ = std::fs::File::options().write(true).open(&tmp).and_then(|f| f.set_modified(t));
            }
            std::fs::rename(&tmp, to).map_err(io(to))?;
            std::fs::remove_file(from).map_err(io(from))
        }
        Err(e) => Err(ModError::Io(from.to_path_buf(), e)),
    }
}

/// Removes `dir` and empty folders under it (after restoring backups).
fn remove_empty_dirs(dir: &Path) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                remove_empty_dirs(&e.path());
            }
        }
    }
    let _ = std::fs::remove_dir(dir);
}

fn same_device(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.dev() == y.dev(),
        _ => false,
    }
}

/// Folder name for a mod: letters, digits and dashes.
pub fn slug(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let s = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    if s.is_empty() { "mod".into() } else { s }
}

/// Relative paths of every file under `dir` ("/"-separated, sorted).
pub fn walk(dir: &Path) -> Vec<String> {
    fn go(base: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            match e.file_type() {
                Ok(t) if t.is_dir() => go(base, &p, out),
                Ok(t) if t.is_file() => {
                    if let Ok(rel) = p.strip_prefix(base) {
                        out.push(rel.to_string_lossy().into_owned());
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    go(dir, dir, &mut out);
    out.sort();
    out
}

/// Does `dir` have an entry called `name` (any case, like Windows)?
fn has_entry(dir: &Path, name: &str) -> bool {
    std::fs::read_dir(dir).map(|rd| rd.flatten().any(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))).unwrap_or(false)
}

/// Unwraps archives that put everything in one top folder ("MyMod-1.2/"),
/// but never a folder the game itself has (that is where files go), and
/// steps into `Data/` when mods map onto `Data/` (Bethesda games).
pub fn mod_root(staging: &Path, target: &Path) -> String {
    let mut root = PathBuf::new();
    for _ in 0..3 {
        let here = staging.join(&root);
        let entries: Vec<_> = std::fs::read_dir(&here).map(|rd| rd.flatten().collect()).unwrap_or_default();
        let only_dir = entries.len() == 1 && entries[0].file_type().is_ok_and(|t| t.is_dir());
        if !only_dir {
            break;
        }
        let name = entries[0].file_name();
        // Known content folders are content, not wrappers.
        let lower = name.to_string_lossy().to_ascii_lowercase();
        // Bethesda folders, then FromSoftware ones (their game folder
        // layout, and ModEngine's `mod/`), which me3 packages keep.
        const CONTENT: &[&str] = &[
            "meshes", "textures", "scripts", "skse", "interface", "sound", "f4se", "fomod", //
            "mod", "parts", "chr", "map", "menu", "msg", "param", "event", "action", "obj", "sfx", "script", "font", "movie", "other", "facegen", "cutscene", "asset",
        ];
        if CONTENT.contains(&lower.as_str()) {
            break;
        }
        let data_target = target.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("data"));
        if has_entry(target, &name.to_string_lossy()) && !(data_target && lower == "data") {
            break;
        }
        root.push(name);
    }
    // "<wrapper>/Data/..." → mods map onto Data/ already (Bethesda only:
    // elsewhere `data/` is a folder of the game itself).
    let data_target = target.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("data"));
    for d in ["Data", "data"].into_iter().filter(|_| data_target) {
        if staging.join(&root).join(d).is_dir() && walk(&staging.join(&root)).iter().all(|p| p.starts_with(&format!("{d}/"))) {
            root.push(d);
            break;
        }
    }
    root.to_string_lossy().into_owned()
}

fn safe_rel(rel: &str) -> Result<(), ModError> {
    if Path::new(rel).components().all(|c| matches!(c, Component::Normal(_))) {
        Ok(())
    } else {
        Err(ModError::UnsafePath(rel.into()))
    }
}

fn write_json<T: Serialize + ?Sized>(path: &Path, v: &T) -> Result<(), ModError> {
    let tmp = path.with_extension("json.tmp");
    let text = serde_json::to_vec_pretty(v).map_err(|e| ModError::State(e.to_string()))?;
    std::fs::write(&tmp, text).map_err(io(&tmp))?;
    std::fs::rename(&tmp, path).map_err(io(path))
}

const ARCHIVE_EXTS: &[&str] = &[".zip", ".7z", ".rar", ".tar.gz", ".tar.xz", ".tar.zst"];

/// Archives in a folder (newest first) that look like mods.
pub fn archives_in(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
                    ARCHIVE_EXTS.iter().any(|x| n.ends_with(x))
                })
                .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p)))
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
    v.into_iter().map(|(_, p)| p).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Makes a zip with bsdtar from (path, content) pairs.
    fn archive(dir: &Path, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let src = dir.join(format!("src-{name}"));
        for (p, c) in files {
            let f = src.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, c).unwrap();
        }
        let out = dir.join(name);
        let st = std::process::Command::new("tar").arg("-a").arg("-cf").arg(&out).arg("-C").arg(&src).arg(".").status().unwrap();
        assert!(st.success());
        out
    }

    fn setup() -> (tempfile::TempDir, ModStore, GameLayout) {
        let t = tempfile::tempdir().unwrap();
        let game = t.path().join("game");
        std::fs::create_dir_all(game.join("Data/textures")).unwrap();
        std::fs::write(game.join("Data/Skyrim.esm"), "base").unwrap();
        std::fs::write(game.join("Data/textures/sky.dds"), "vanilla").unwrap();
        let pfx = t.path().join("pfx");
        let store = ModStore::open(t.path().join("mods/1")).unwrap();
        let layout = GameLayout::for_game(&game, Some(489830), Some(&pfx));
        (t, store, layout)
    }

    /// A script extender: loader and dll next to the game's exe, scripts
    /// in Data/, src/ dropped; a hand-installed copy is backed up and comes
    /// back exactly; a newer build replaces the older one.
    #[test]
    fn script_extender_goes_to_the_game_folder() {
        let (t, store, layout) = setup();
        let game = layout.game_dir.clone();
        // The player's own (older) SKSE, installed by hand.
        std::fs::write(game.join("skse64_loader.exe"), "old loader").unwrap();
        let a = archive(
            t.path(),
            "skse64_2_03_01.7z.zip",
            &[
                ("skse64_2_03_01/skse64_loader.exe", "loader"),
                ("skse64_2_03_01/skse64_1_7_104.dll", "dll"),
                ("skse64_2_03_01/skse64_readme.txt", "readme"),
                ("skse64_2_03_01/Data/Scripts/actor.pex", "pex"),
                ("skse64_2_03_01/src/skse64/main.cpp", "src"),
            ],
        );
        let m = store.install_archive(&a, None, &layout.target).unwrap();
        assert!(m.game_dir);
        assert_eq!(m.root, "skse64_2_03_01");
        assert_eq!(m.name, "Skyrim Script Extender (SKSE64)");
        store.set_enabled(&m.id, true).unwrap();
        store.deploy(&layout).unwrap();
        assert_eq!(std::fs::read_to_string(game.join("skse64_loader.exe")).unwrap(), "loader");
        assert_eq!(std::fs::read_to_string(game.join("skse64_1_7_104.dll")).unwrap(), "dll");
        assert_eq!(std::fs::read_to_string(game.join("Data/Scripts/actor.pex")).unwrap(), "pex");
        assert!(!game.join("src").exists() && !game.join("Data/src").exists());
        assert!(!game.join("Data/skse64_loader.exe").exists());
        let st = loaders::status(loaders::for_appid(489830).unwrap(), &game);
        assert!(st.installed());
        assert_eq!(st.runtimes, ["1.7.104"]);
        // A newer build replaces it (still on).
        let b = archive(t.path(), "skse64_2_03_02.zip", &[("skse64_2_03_02/skse64_loader.exe", "loader2"), ("skse64_2_03_02/skse64_1_7_105.dll", "dll2")]);
        let m2 = store.install_archive(&b, None, &layout.target).unwrap();
        assert_eq!(store.mods().iter().filter(|x| x.game_dir).count(), 1);
        assert!(store.mods().iter().any(|x| x.id == m2.id && x.enabled));
        store.deploy(&layout).unwrap();
        assert_eq!(std::fs::read_to_string(game.join("skse64_loader.exe")).unwrap(), "loader2");
        assert!(!game.join("skse64_1_7_104.dll").exists());
        assert!(!game.join("Data/Scripts").exists());
        // Vanilla: Hearth's files go, the hand-installed loader is back.
        store.undeploy(&layout).unwrap();
        assert_eq!(std::fs::read_to_string(game.join("skse64_loader.exe")).unwrap(), "old loader");
        assert!(!game.join("skse64_1_7_105.dll").exists());
        assert!(!game.join(".hearth-backup/_game").exists() || walk(&game.join(".hearth-backup")).is_empty());
    }

    #[test]
    fn deploy_overrides_by_priority_and_undeploy_restores_vanilla() {
        let (t, store, layout) = setup();
        let a = archive(t.path(), "Better Sky-1.0.zip", &[("Better Sky/textures/sky.dds", "A"), ("Better Sky/BetterSky.esp", "p")]);
        let b = archive(t.path(), "Night Sky.zip", &[("Data/textures/sky.dds", "B"), ("Data/meshes/m.nif", "mesh")]);
        let ma = store.install_archive(&a, None, &layout.target).unwrap();
        assert_eq!(ma.name, "Better Sky-1.0");
        let mb = store.install_archive(&b, None, &layout.target).unwrap();
        assert_eq!(ma.root, "Better Sky");
        assert_eq!(ma.plugins, vec!["BetterSky.esp"]);
        assert_eq!(mb.root, "Data");
        store.set_enabled(&ma.id, true).unwrap();
        store.set_enabled(&mb.id, true).unwrap();
        let data = layout.target.clone();
        assert_eq!(store.deploy(&layout).unwrap(), 3);
        // Night Sky is later, so it wins sky.dds.
        assert_eq!(std::fs::read_to_string(data.join("textures/sky.dds")).unwrap(), "B");
        assert!(data.join("meshes/m.nif").exists() && data.join("BetterSky.esp").exists());
        let plugins = std::fs::read_to_string(layout.plugins_txt.as_ref().unwrap()).unwrap();
        // Skyrim SE: official plugins are hardcoded, not listed.
        assert!(plugins.starts_with("# Written by Hearth") && !plugins.contains("Skyrim.esm") && plugins.ends_with("*BetterSky.esp\r\n"), "{plugins:?}");
        // Priority swap: Better Sky now wins.
        store.reorder(&ma.id, true).unwrap();
        store.deploy(&layout).unwrap();
        assert_eq!(std::fs::read_to_string(data.join("textures/sky.dds")).unwrap(), "A");
        // Disable everything: exactly the vanilla game again.
        store.undeploy(&layout).unwrap();
        assert_eq!(std::fs::read_to_string(data.join("textures/sky.dds")).unwrap(), "vanilla");
        assert!(!data.join("meshes").exists() && !data.join("BetterSky.esp").exists());
        assert!(!layout.plugins_txt.as_ref().unwrap().exists());
        assert_eq!(walk(&layout.game_dir), vec!["Data/Skyrim.esm", "Data/textures/sky.dds"]);
    }

    #[test]
    fn user_changes_are_not_deleted_and_fomod_is_refused() {
        let (t, store, layout) = setup();
        let a = archive(t.path(), "a.zip", &[("textures/new.dds", "A")]);
        let m = store.install_archive(&a, Some("Tex"), &layout.target).unwrap();
        store.set_enabled(&m.id, true).unwrap();
        store.deploy(&layout).unwrap();
        // The user replaces our file by hand: undeploy must keep theirs.
        let f = layout.target.join("textures/new.dds");
        std::fs::remove_file(&f).unwrap();
        std::fs::write(&f, "theirs").unwrap();
        store.undeploy(&layout).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "theirs");
        let fo = archive(t.path(), "fo.zip", &[("fomod/ModuleConfig.xml", "<config/>"), ("x/y.esp", "")]);
        assert!(matches!(store.install_archive(&fo, None, &layout.target), Err(ModError::Fomod(_))));
        assert_eq!(store.mods().len(), 1, "a refused mod leaves nothing behind");
    }

    #[test]
    fn fomod_choices_build_the_mod() {
        let (t, store, layout) = setup();
        let xml = r#"<config><moduleName>Sky Choice</moduleName>
          <installSteps><installStep name="Pick"><optionalFileGroups><group name="Size" type="SelectExactlyOne"><plugins order="Explicit">
            <plugin name="Big"><description/><files><folder source="big" destination="textures"/></files><typeDescriptor><type name="Optional"/></typeDescriptor></plugin>
            <plugin name="Small"><description/><files><folder source="small" destination="textures"/><file source="Small.esp"/></files><typeDescriptor><type name="Optional"/></typeDescriptor></plugin>
          </plugins></group></optionalFileGroups></installStep></installSteps></config>"#;
        let a = archive(t.path(), "SkyChoice-2.zip", &[("SkyChoice/fomod/ModuleConfig.xml", xml), ("SkyChoice/big/sky.dds", "BIG"), ("SkyChoice/small/sky.dds", "small"), ("SkyChoice/Small.esp", "p")]);
        let Unpacked::Fomod(p) = store.unpack(&a, None, &layout.target).unwrap() else { panic!("expected a FOMOD") };
        assert_eq!(p.name, "Sky Choice");
        let ctx = store.fomod_context(&layout);
        assert!(ctx.active.contains("skyrim.esm") && ctx.present.contains("skyrim.esm"));
        let mut sel = p.installer.defaults(&ctx);
        assert_eq!(sel[0][0], vec![true, false]);
        p.installer.toggle(&mut sel, &ctx, 0, 0, 1);
        let raw = p.raw.clone();
        let m = store.finish_fomod(*p, &sel, &ctx).unwrap();
        assert!(!raw.exists(), "the unpacked archive is cleaned up");
        assert_eq!(m.plugins, vec!["Small.esp"]);
        assert_eq!(m.choices.as_ref().unwrap()["options"][0]["groups"][0]["choices"][0]["name"], "Small");
        assert_eq!(walk(&store.dir.join("staging").join(&m.id)), vec!["Small.esp", "textures/sky.dds"]);
        store.set_enabled(&m.id, true).unwrap();
        store.deploy(&layout).unwrap();
        assert_eq!(std::fs::read_to_string(layout.target.join("textures/sky.dds")).unwrap(), "small");
        // Headless install still refuses (no one to ask) and leaves nothing.
        assert!(matches!(store.install_archive(&a, Some("again"), &layout.target), Err(ModError::Fomod(_))));
        assert!(!store.dir.join("pending").exists());
    }

    #[test]
    fn sorting_and_saved_plugin_order() {
        let (t, store, layout) = setup();
        let src = t.path().join("plugsrc");
        std::fs::create_dir_all(&src).unwrap();
        plugins::fake_plugin(&src.join("Patch.esp"), 0, &["Skyrim.esm", "Big.esp"], false);
        plugins::fake_plugin(&src.join("Big.esp"), 0, &["Skyrim.esm"], false);
        plugins::fake_plugin(&layout.target.join("Skyrim.esm"), 1, &[], false);
        let tar = |name: &str, file: &str| {
            let out = t.path().join(name);
            assert!(std::process::Command::new("tar").arg("-a").arg("-cf").arg(&out).arg("-C").arg(&src).arg(file).status().unwrap().success());
            out
        };
        let a = store.install_archive(&tar("patch.zip", "Patch.esp"), None, &layout.target).unwrap();
        let b = store.install_archive(&tar("big.zip", "Big.esp"), None, &layout.target).unwrap();
        store.set_enabled(&a.id, true).unwrap();
        store.set_enabled(&b.id, true).unwrap();
        store.deploy(&layout).unwrap();
        // Mod priority puts Patch first: wrong, it needs Big.
        let txt = || std::fs::read_to_string(layout.plugins_txt.as_ref().unwrap()).unwrap();
        assert!(txt().find("Patch.esp").unwrap() < txt().find("Big.esp").unwrap());
        let r = store.sort_plugins(&layout, None).unwrap();
        assert_eq!(&r.order[1..], ["Big.esp", "Patch.esp"]);
        // The other base plugins (Update.esm, DLCs) are not in the scratch game.
        assert!(r.notes.iter().all(|n| !n.text.contains("Big.esp")), "{:?}", r.notes);
        // A user rule (after Patch) wins over masters? No: masters are hard,
        // so a contradicting rule is a cycle and nothing changes.
        let mut rules = store.user_rules();
        rules.plugins.insert("Big.esp".into(), loot::UserRule { after: vec!["Patch.esp".into()], ..loot::UserRule::default() });
        store.set_user_rules(&rules).unwrap();
        let r = store.sort_plugins(&layout, None).unwrap();
        assert!(r.cycle.is_some());
        assert_eq!(&store.load_order(&layout)[1..], ["Big.esp", "Patch.esp"]);
        store.set_user_rules(&loot::UserRules::default()).unwrap();
        // Creation Club plugins the game loads itself: fixed after the base
        // game in the sort, never written to Plugins.txt.
        plugins::fake_plugin(&layout.target.join("ccFish.esm"), 1, &["Skyrim.esm"], false);
        std::fs::write(layout.game_dir.join("Skyrim.ccc"), "ccFish.esm\r\nccMissing.esl\r\n").unwrap();
        assert_eq!(layout.implicit_plugins(), vec!["ccFish.esm"]);
        let r = store.sort_plugins(&layout, None).unwrap();
        assert!(r.cycle.is_none());
        assert_eq!(r.order.iter().filter(|p| *p == "ccFish.esm").count(), 1);
        assert!(!txt().contains("ccFish"));
        assert!(store.dir.join("crc-cache.json").exists());
        assert!(txt().find("Big.esp").unwrap() < txt().find("Patch.esp").unwrap());
        // A collection's order (unknown names skipped) wins over priority.
        store.set_plugin_order(&["Patch.esp".into(), "Nope.esp".into()]).unwrap();
        assert_eq!(&store.load_order(&layout)[2..], ["Patch.esp", "Big.esp"]);
    }

    /// The user's own plugins (installed without Hearth) stay listed with
    /// their on/off state, and their Plugins.txt comes back exactly.
    #[test]
    fn plugins_installed_outside_hearth_are_kept() {
        let (t, store, layout) = setup();
        plugins::fake_plugin(&layout.target.join("FNIS.esp"), 0, &["Skyrim.esm"], false);
        plugins::fake_plugin(&layout.target.join("Mine.esp"), 0, &["Skyrim.esm"], false);
        let pt = layout.plugins_txt.clone().unwrap();
        std::fs::create_dir_all(pt.parent().unwrap()).unwrap();
        let original = b"# This file is used by Skyrim to keep track of your downloaded content.\r\nFNIS.esp\r\n*Mine.esp\r\n".to_vec();
        std::fs::write(&pt, &original).unwrap();
        let a = archive(t.path(), "m.zip", &[("Mod.esp", "x")]);
        let m = store.install_archive(&a, None, &layout.target).unwrap();
        store.set_enabled(&m.id, true).unwrap();
        store.deploy(&layout).unwrap();
        let txt = String::from_utf8(std::fs::read(&pt).unwrap()).unwrap();
        assert!(txt.contains("\r\nFNIS.esp\r\n*Mine.esp\r\n*Mod.esp\r\n"), "{txt:?}");
        let list = store.plugin_list(&layout);
        assert!(list.iter().any(|e| e.name == "FNIS.esp" && !e.active));
        // Read from the backup while deployed: same answer.
        assert_eq!(store.plugin_list(&layout), list);
        store.undeploy(&layout).unwrap();
        assert_eq!(std::fs::read(&pt).unwrap(), original);
    }

    /// OpenMW: plugins from several data folders, `content=` lines as the
    /// load order, masters not forced first, the rest of openmw.cfg kept.
    #[test]
    fn openmw_end_to_end() {
        let t = tempfile::tempdir().unwrap();
        let df = t.path().join("Morrowind/Data Files");
        let extra = t.path().join("modfolder");
        std::fs::create_dir_all(&df).unwrap();
        std::fs::create_dir_all(&extra).unwrap();
        let w = |id: &'static [u8]| -> plugins::FakeRecord<'static> { ("WEAP", Box::leak(Box::new([("NAME", id)]))) };
        plugins::fake_tes3(&df.join("Morrowind.esm"), true, &[], &[w(b"dagger\0")]);
        // A plugin in a second data folder needing a master-flagged plugin
        // that loads after it today.
        plugins::fake_tes3(&extra.join("Needs.esp"), false, &["Morrowind.esm", "Lib.esm"], &[]);
        plugins::fake_tes3(&extra.join("Lib.esm"), true, &["Morrowind.esm"], &[]);
        std::fs::write(extra.join("scripts.omwscripts"), "PLAYER: scripts/x.lua\n").unwrap();
        let cfg = t.path().join("openmw/openmw.cfg");
        std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
        let original = format!("fallback-archive=Morrowind.bsa\ndata=\"{}\"\ndata=\"{}\"\ncontent=Morrowind.esm\ncontent=Needs.esp\ncontent=Lib.esm\ncontent=scripts.omwscripts\n", df.display(), extra.display());
        std::fs::write(&cfg, &original).unwrap();
        let layout = GameLayout::openmw(&cfg);
        assert_eq!(layout.target, df);
        assert_eq!(layout.find_plugin("needs.esp"), Some(extra.join("Needs.esp")));
        let store = ModStore::open(t.path().join("mods")).unwrap();
        assert_eq!(store.load_order(&layout), ["Morrowind.esm", "Needs.esp", "Lib.esm", "scripts.omwscripts"]);
        let r = store.sort_plugins(&layout, None).unwrap();
        assert!(r.cycle.is_none(), "{:?}", r.cycle);
        assert_eq!(r.order, ["Morrowind.esm", "Lib.esm", "Needs.esp", "scripts.omwscripts"], "{:?}", r.notes);
        assert!(r.notes.iter().all(|n| n.level != loot::masterlist::Level::Error), "{:?}", r.notes);
        let txt = std::fs::read_to_string(&cfg).unwrap();
        assert!(txt.starts_with("fallback-archive=Morrowind.bsa\ndata=") && txt.ends_with("content=Morrowind.esm\ncontent=Lib.esm\ncontent=Needs.esp\ncontent=scripts.omwscripts\n"), "{txt}");
        store.undeploy(&layout).unwrap();
        assert_eq!(std::fs::read_to_string(&cfg).unwrap(), original);
    }

    /// LOOT's "sort, then apply or discard", per-plugin on/off and
    /// ghosted plugins.
    #[test]
    fn preview_plugin_states_and_ghosts() {
        let (t, store, layout) = setup();
        plugins::fake_plugin(&layout.target.join("Skyrim.esm"), 1, &[], false);
        plugins::fake_plugin(&layout.target.join("Ghosty.esp.ghost"), 0, &["Skyrim.esm"], false);
        plugins::fake_plugin(&layout.target.join("Mine.esp"), 0, &["Skyrim.esm"], false);
        let pt = layout.plugins_txt.clone().unwrap();
        std::fs::create_dir_all(pt.parent().unwrap()).unwrap();
        let original = "*Mine.esp\r\n";
        std::fs::write(&pt, original).unwrap();
        let src = t.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        plugins::fake_plugin(&src.join("B.esp"), 0, &["Skyrim.esm"], false);
        plugins::fake_plugin(&src.join("A.esp"), 0, &["Skyrim.esm", "B.esp"], false);
        let zip = t.path().join("ab.zip");
        assert!(std::process::Command::new("tar").arg("-a").arg("-cf").arg(&zip).arg("-C").arg(&src).arg("A.esp").arg("B.esp").status().unwrap().success());
        let m = store.install_archive(&zip, None, &layout.target).unwrap();
        store.set_enabled(&m.id, true).unwrap();
        // Preview: the report has the fix, nothing is saved.
        let r = store.sort_plugins_with(&layout, None, false).unwrap();
        let pos = |o: &[String], n: &str| o.iter().position(|x| x == n).unwrap();
        assert!(pos(&r.order, "B.esp") < pos(&r.order, "A.esp"));
        assert!(store.plugin_order().is_empty());
        assert!(r.info["A.esp"].crc.is_some());
        store.apply_order(&layout, &r.order).unwrap();
        assert!(!store.plugin_order().is_empty());
        // One plugin of the mod off, the ghosted one on.
        store.set_plugin_active(&layout, "A.esp", false).unwrap();
        store.set_plugin_active(&layout, "Ghosty.esp", true).unwrap();
        let txt = std::fs::read_to_string(&pt).unwrap();
        assert!(txt.contains("\r\nA.esp\r\n") && txt.contains("*Ghosty.esp") && txt.contains("*Mine.esp"), "{txt:?}");
        assert!(layout.target.join("Ghosty.esp").exists() && !layout.target.join("Ghosty.esp.ghost").exists());
        assert!(store.set_plugin_active(&layout, "Skyrim.esm", false).is_err());
        store.undeploy(&layout).unwrap();
        assert!(layout.target.join("Ghosty.esp.ghost").exists() && !layout.target.join("Ghosty.esp").exists());
        assert_eq!(std::fs::read_to_string(&pt).unwrap(), original);
    }

    /// LOOT's minimum header version: a Skyrim (0.94) plugin in Skyrim SE
    /// (1.70) is warned about; one saved for SE is not.
    #[test]
    fn old_header_versions_are_warned_about() {
        let (t, store, layout) = setup();
        plugins::fake_plugin(&layout.target.join("Skyrim.esm"), 1, &[], false);
        let src = t.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        for (n, v) in [("OldLE.esp", 0.94f32), ("NewSE.esp", 1.71f32)] {
            let f = src.join(n);
            plugins::fake_plugin(&f, 0, &["Skyrim.esm"], false);
            // HEDR data starts after the 24-byte record header and its own
            // 6-byte subrecord header; its first field is the version.
            let mut b = std::fs::read(&f).unwrap();
            b[30..34].copy_from_slice(&v.to_le_bytes());
            std::fs::write(&f, b).unwrap();
        }
        let zip = t.path().join("h.zip");
        assert!(std::process::Command::new("tar").arg("-a").arg("-cf").arg(&zip).arg("-C").arg(&src).arg("OldLE.esp").arg("NewSE.esp").status().unwrap().success());
        let m = store.install_archive(&zip, None, &layout.target).unwrap();
        store.set_enabled(&m.id, true).unwrap();
        let r = store.sort_plugins_with(&layout, None, false).unwrap();
        let old: Vec<_> = r.notes.iter().filter(|n| n.text.contains("header version")).collect();
        assert_eq!(old.len(), 1, "{:?}", r.notes);
        assert!(old[0].text.starts_with("OldLE.esp has a header version of 0.94, lower than this game's minimum of 1.70"));
    }

    /// Starfield: plugin scales, records addressed by the masters' scales,
    /// blueprint masters last, blueprint/BlueprintShips plugins not written
    /// to plugins.txt, BlueprintShips-X.esm active with X.
    #[test]
    fn starfield_rules() {
        let t = tempfile::tempdir().unwrap();
        let game = t.path().join("Starfield");
        let data = game.join("Data");
        std::fs::create_dir_all(&data).unwrap();
        plugins::fake_plugin(&data.join("Starfield.esm"), 1, &[], false);
        // Med.esm is medium (0x400): its records are 0xFD000000 | id.
        plugins::fake_plugin_with(&data.join("Med.esm"), 0x401, &["Starfield.esm"], None, &[0x0000_0005, 0x0100_0800], false);
        plugins::fake_plugin(&data.join("Ships.esm"), 0x801, &["Starfield.esm"], false);
        plugins::fake_plugin(&data.join("Mine.esp"), 0, &["Starfield.esm", "Med.esm"], false);
        plugins::fake_plugin(&data.join("BlueprintShips-Mine.esm"), 0x801, &["Starfield.esm"], false);
        let h = plugins::read_header(&data.join("Med.esm")).unwrap();
        assert_eq!(plugins::starfield_scale("Med.esm", &h), plugins::Scale::Medium);
        assert_eq!(plugins::starfield_scale("x.esl", &plugins::Header::default()), plugins::Scale::Small);
        // A plugin overriding Med.esm's record 0x800 writes it as 0xFD000800.
        let o = t.path().join("O.esp");
        plugins::fake_plugin_with(&o, 0, &["Starfield.esm", "Med.esm"], None, &[0xFD00_0800, 0x0100_0801], false);
        let oh = plugins::read_header(&o).unwrap();
        let r = plugins::read_records_starfield(&o, "O.esp", &oh, plugins::Scale::Full, &[("Starfield.esm".into(), plugins::Scale::Full), ("Med.esm".into(), plugins::Scale::Medium)]).unwrap();
        assert_eq!(r.overrides, Some(1));
        assert_eq!(r.keys[0], plugins::record_key("med.esm", "2048"));
        let pfx = t.path().join("pfx");
        let layout = GameLayout::for_game(&game, Some(loadorder::STARFIELD), Some(&pfx));
        let pt = layout.plugins_txt.clone().unwrap();
        std::fs::create_dir_all(pt.parent().unwrap()).unwrap();
        std::fs::write(&pt, "*Ships.esm\r\n*Mine.esp\r\n*Med.esm\r\n").unwrap();
        let store = ModStore::open(t.path().join("mods")).unwrap();
        let list = store.plugin_list(&layout);
        assert!(list.iter().any(|e| e.name == "BlueprintShips-Mine.esm" && e.active), "{list:?}");
        let r = store.sort_plugins(&layout, None).unwrap();
        assert!(r.cycle.is_none(), "{:?}", r.cycle);
        assert!(r.order.last().is_some_and(|l| l.contains("Ships")), "{:?}", r.order);
        let txt = std::fs::read_to_string(&pt).unwrap();
        assert!(!txt.contains("Ships") && txt.contains("*Mine.esp") && txt.contains("*Med.esm"), "{txt:?}");
        store.undeploy(&layout).unwrap();
        assert_eq!(std::fs::read_to_string(&pt).unwrap(), "*Ships.esm\r\n*Mine.esp\r\n*Med.esm\r\n");
    }

    /// Several applied sorts can be undone one by one; Wine prefix users.
    #[test]
    fn sort_history_and_prefix_users() {
        let (t, store, layout) = setup();
        plugins::fake_plugin(&layout.target.join("Skyrim.esm"), 1, &[], false);
        for n in ["A.esp", "B.esp", "C.esp"] {
            plugins::fake_plugin(&layout.target.join(n), 0, &["Skyrim.esm"], false);
        }
        let pt = layout.plugins_txt.clone().unwrap();
        std::fs::create_dir_all(pt.parent().unwrap()).unwrap();
        std::fs::write(&pt, "*A.esp\r\n*B.esp\r\n*C.esp\r\n").unwrap();
        let o = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        store.apply_order(&layout, &o(&["Skyrim.esm", "B.esp", "A.esp", "C.esp"])).unwrap();
        store.apply_order(&layout, &o(&["Skyrim.esm", "C.esp", "B.esp", "A.esp"])).unwrap();
        assert_eq!(store.load_order(&layout)[1..], o(&["C.esp", "B.esp", "A.esp"]));
        assert_eq!(store.sort_history().len(), 2);
        assert!(store.undo_sort(&layout).unwrap());
        assert_eq!(store.load_order(&layout)[1..], o(&["B.esp", "A.esp", "C.esp"]));
        assert!(store.undo_sort(&layout).unwrap());
        assert_eq!(store.load_order(&layout)[1..], o(&["A.esp", "B.esp", "C.esp"]));
        assert!(!store.undo_sort(&layout).unwrap());
        // Plain Wine prefixes use the Unix user's folder, Proton steamuser.
        let pfx = t.path().join("winepfx");
        std::fs::create_dir_all(pfx.join("drive_c/users/Public")).unwrap();
        std::fs::create_dir_all(pfx.join("drive_c/users/someone")).unwrap();
        assert_eq!(prefix_user(&pfx), "someone");
        std::fs::create_dir_all(pfx.join("drive_c/users/steamuser")).unwrap();
        assert_eq!(prefix_user(&pfx), "steamuser");
        let l = GameLayout::for_game(&t.path().join("game"), loadorder::appid_for_exe("SkyrimSE.exe"), Some(&pfx));
        assert_eq!(l.appid, Some(489830));
        assert!(l.plugins_txt.unwrap().ends_with("drive_c/users/steamuser/AppData/Local/Skyrim Special Edition/Plugins.txt"));
    }

    /// Oblivion-era games: order = modification times, plugins.txt = the
    /// active ones; undeploy puts the times back.
    #[test]
    fn timestamp_games_get_mtimes_and_get_them_back() {
        use std::os::unix::fs::MetadataExt;
        let t = tempfile::tempdir().unwrap();
        let game = t.path().join("game");
        std::fs::create_dir_all(game.join("Data")).unwrap();
        plugins::fake_plugin(&game.join("Data/Oblivion.esm"), 1, &[], true);
        plugins::fake_plugin(&game.join("Data/DLCShiveringIsles.esp"), 0, &["Oblivion.esm"], true);
        loadorder::set_mtime(&game.join("Data/Oblivion.esm"), 1_150_000_000).unwrap();
        loadorder::set_mtime(&game.join("Data/DLCShiveringIsles.esp"), 1_190_000_000).unwrap();
        let layout = GameLayout::for_game(&game, Some(22330), Some(&t.path().join("pfx")));
        let pt = layout.plugins_txt.clone().unwrap();
        std::fs::create_dir_all(pt.parent().unwrap()).unwrap();
        std::fs::write(&pt, "Oblivion.esm\r\nDLCShiveringIsles.esp\r\n").unwrap();
        let store = ModStore::open(t.path().join("mods")).unwrap();
        let src = t.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        plugins::fake_plugin(&src.join("Mod.esp"), 0, &["Oblivion.esm"], true);
        let zip = t.path().join("mod.zip");
        assert!(std::process::Command::new("tar").arg("-a").arg("-cf").arg(&zip).arg("-C").arg(&src).arg("Mod.esp").status().unwrap().success());
        let m = store.install_archive(&zip, None, &layout.target).unwrap();
        store.set_enabled(&m.id, true).unwrap();
        store.set_plugin_order(&["Mod.esp".into(), "DLCShiveringIsles.esp".into()]).unwrap();
        store.deploy(&layout).unwrap();
        let txt = std::fs::read_to_string(&pt).unwrap();
        assert!(txt.contains("Oblivion.esm\r\nMod.esp\r\nDLCShiveringIsles.esp\r\n") && !txt.contains('*'), "{txt:?}");
        let mt = |n: &str| std::fs::metadata(layout.target.join(n)).unwrap().mtime();
        assert!(mt("Oblivion.esm") < mt("Mod.esp") && mt("Mod.esp") < mt("DLCShiveringIsles.esp"));
        // While deployed, the user's own order is still known.
        assert_eq!(store.load_order(&layout), ["Oblivion.esm", "Mod.esp", "DLCShiveringIsles.esp"]);
        store.undeploy(&layout).unwrap();
        assert_eq!(mt("DLCShiveringIsles.esp"), 1_190_000_000);
        assert_eq!(std::fs::read_to_string(&pt).unwrap(), "Oblivion.esm\r\nDLCShiveringIsles.esp\r\n");
    }

    /// Morrowind: TES3 plugins, `Data Files`, `[Game Files]` in
    /// Morrowind.ini, overrides counted against the masters' records.
    #[test]
    fn morrowind_end_to_end() {
        let t = tempfile::tempdir().unwrap();
        let game = t.path().join("Morrowind");
        let df = game.join("Data Files");
        std::fs::create_dir_all(&df).unwrap();
        let w = |id: &'static [u8]| -> (&'static str, &'static [(&'static str, &'static [u8])]) { ("WEAP", Box::leak(Box::new([("NAME", id)]))) };
        plugins::fake_tes3(&df.join("Morrowind.esm"), true, &[], &[w(b"dagger\0"), w(b"sword\0"), w(b"axe\0")]);
        loadorder::set_mtime(&df.join("Morrowind.esm"), 1_020_000_000).unwrap();
        let ini = game.join("Morrowind.ini");
        let original = "[General]\r\nSubtitles=0\r\n[Game Files]\r\nGameFile0=Morrowind.esm\r\n[Archives]\r\nArchive 0=Morrowind.bsa\r\n";
        std::fs::write(&ini, original).unwrap();
        let layout = GameLayout::for_game(&game, Some(22320), None);
        assert_eq!(layout.target, df);
        assert_eq!(layout.plugins_txt.as_deref(), Some(ini.as_path()));
        let store = ModStore::open(t.path().join("mods")).unwrap();
        // Two mods: Few changes one master record, Many changes three.
        let src = t.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        plugins::fake_tes3(&src.join("Few.esp"), false, &["Morrowind.esm"], &[w(b"dagger\0"), w(b"new thing\0")]);
        plugins::fake_tes3(&src.join("Many.esp"), false, &["Morrowind.esm"], &[w(b"dagger\0"), w(b"sword\0"), w(b"axe\0")]);
        for n in ["Few.esp", "Many.esp"] {
            let zip = t.path().join(format!("{n}.zip"));
            assert!(std::process::Command::new("tar").arg("-a").arg("-cf").arg(&zip).arg("-C").arg(&src).arg(n).status().unwrap().success());
            let m = store.install_archive(&zip, None, &layout.target).unwrap();
            store.set_enabled(&m.id, true).unwrap();
        }
        let r = store.sort_plugins(&layout, None).unwrap();
        assert_eq!(r.order, ["Morrowind.esm", "Many.esp", "Few.esp"], "{:?}", r.notes);
        let txt = std::fs::read_to_string(&ini).unwrap();
        assert!(txt.contains("[Game Files]\r\nGameFile0=Morrowind.esm\r\nGameFile1=Many.esp\r\nGameFile2=Few.esp\r\n[Archives]"), "{txt:?}");
        use std::os::unix::fs::MetadataExt;
        let mt = |n: &str| std::fs::metadata(df.join(n)).unwrap().mtime();
        assert!(mt("Morrowind.esm") < mt("Many.esp") && mt("Many.esp") < mt("Few.esp"));
        // Undo the sort: back to mod priority (Few, Many).
        assert!(store.undo_sort(&layout).unwrap());
        assert!(std::fs::read_to_string(&ini).unwrap().contains("GameFile1=Few.esp\r\nGameFile2=Many.esp"));
        assert!(!store.undo_sort(&layout).unwrap(), "nothing older was applied");
        store.undeploy(&layout).unwrap();
        assert_eq!(std::fs::read_to_string(&ini).unwrap(), original);
    }

    /// Light plugins with records outside their range, and the plugin limit.
    #[test]
    fn light_plugin_range_and_plugin_limit() {
        let (t, store, layout) = setup();
        plugins::fake_plugin(&layout.target.join("Skyrim.esm"), 1, &[], false);
        let src = t.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        // ESL-flagged, header version 1.70: own records must be 0x800–0xFFF.
        plugins::fake_plugin_with(&src.join("BadLight.esp"), 0x200, &["Skyrim.esm"], None, &[0x0100_0010], false);
        plugins::fake_plugin_with(&src.join("GoodLight.esp"), 0x200, &["Skyrim.esm"], None, &[0x0100_0810], false);
        let zip = t.path().join("l.zip");
        assert!(std::process::Command::new("tar").arg("-a").arg("-cf").arg(&zip).arg("-C").arg(&src).arg("BadLight.esp").arg("GoodLight.esp").status().unwrap().success());
        let m = store.install_archive(&zip, None, &layout.target).unwrap();
        store.set_enabled(&m.id, true).unwrap();
        let r = store.sort_plugins(&layout, None).unwrap();
        let light: Vec<_> = r.notes.iter().filter(|n| n.text.contains("is a light plugin but")).collect();
        assert_eq!(light.len(), 1, "{:?}", r.notes);
        assert_eq!(light[0].plugin.as_deref(), Some("BadLight.esp"));
        // 255 more full plugins installed outside Hearth and on: too many.
        let pt = layout.plugins_txt.clone().unwrap();
        std::fs::create_dir_all(pt.parent().unwrap()).unwrap();
        store.undeploy(&layout).unwrap();
        let mut txt = String::new();
        for i in 0..255 {
            plugins::fake_plugin(&layout.target.join(format!("P{i}.esp")), 0, &["Skyrim.esm"], false);
            txt.push_str(&format!("*P{i}.esp\r\n"));
        }
        std::fs::write(&pt, txt).unwrap();
        let r = store.sort_plugins(&layout, None).unwrap();
        assert!(r.notes.iter().any(|n| n.text.contains("256 full plugins are on; the game loads at most 254")), "{:?}", r.notes);
    }

    /// Game on another filesystem than Hearth's data (the reported
    /// "Cross-device link" error): backups go next to the game, the old
    /// Plugins.txt is copied, everything comes back.
    #[test]
    fn game_on_another_filesystem() {
        let store_dir = tempfile::tempdir().unwrap();
        let game_root = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target")).unwrap();
        if same_device(store_dir.path(), game_root.path()) {
            eprintln!("skipped: /tmp and the target dir are one filesystem here");
            return;
        }
        let game = game_root.path().join("game");
        std::fs::create_dir_all(game.join("Data/textures")).unwrap();
        plugins::fake_plugin(&game.join("Data/Skyrim.esm"), 1, &[], false);
        std::fs::write(game.join("Data/textures/sky.dds"), "vanilla").unwrap();
        let layout = GameLayout::for_game(&game, Some(489830), Some(&game_root.path().join("pfx")));
        let pt = layout.plugins_txt.clone().unwrap();
        std::fs::create_dir_all(pt.parent().unwrap()).unwrap();
        std::fs::write(&pt, "# theirs\r\n").unwrap();
        let store = ModStore::open(store_dir.path().join("mods")).unwrap();
        let a = archive(store_dir.path(), "a.zip", &[("textures/sky.dds", "modded"), ("A.esp", "p")]);
        let m = store.install_archive(&a, None, &layout.target).unwrap();
        store.set_enabled(&m.id, true).unwrap();
        store.deploy(&layout).unwrap();
        assert_eq!(std::fs::read_to_string(layout.target.join("textures/sky.dds")).unwrap(), "modded");
        assert!(game.join(".hearth-backup/textures/sky.dds").exists());
        store.undeploy(&layout).unwrap();
        assert_eq!(std::fs::read_to_string(layout.target.join("textures/sky.dds")).unwrap(), "vanilla");
        assert_eq!(std::fs::read_to_string(&pt).unwrap(), "# theirs\r\n");
        assert!(!game.join(".hearth-backup").exists());
    }

    /// The same archive installed twice (a repeated download) replaces the
    /// first install instead of adding a second entry.
    #[test]
    fn same_archive_twice_is_one_mod() {
        let (t, store, layout) = setup();
        let a = archive(t.path(), "Downpatcher-1876-v1-0.zip", &[("Tool/patch.bps", "x")]);
        let m1 = store.install_archive(&a, None, &layout.target).unwrap();
        store.set_enabled(&m1.id, true).unwrap();
        let m2 = store.install_archive(&a, None, &layout.target).unwrap();
        assert_eq!(m1.id, m2.id);
        assert!(m2.enabled, "on/off is kept");
        assert_eq!(store.mods().len(), 1);
        assert_eq!(std::fs::read_dir(store.dir.join("staging")).unwrap().count(), 1);
    }

    #[test]
    fn profiles_and_all_off_on() {
        let (t, store, layout) = setup();
        let a = archive(t.path(), "a.zip", &[("textures/a.dds", "A")]);
        let b = archive(t.path(), "b.zip", &[("textures/b.dds", "B")]);
        let ma = store.install_archive(&a, None, &layout.target).unwrap();
        let mb = store.install_archive(&b, None, &layout.target).unwrap();
        store.set_enabled(&ma.id, true).unwrap();
        store.deploy(&layout).unwrap();
        // A new profile starts with everything off; its own choice is kept.
        store.switch_profile("Survival").unwrap();
        assert!(store.mods().iter().all(|m| !m.enabled));
        store.set_enabled(&mb.id, true).unwrap();
        store.deploy(&layout).unwrap();
        assert!(layout.target.join("textures/b.dds").exists() && !layout.target.join("textures/a.dds").exists());
        // Back to Default: A on again, B off.
        store.switch_profile(DEFAULT_PROFILE).unwrap();
        store.deploy(&layout).unwrap();
        assert!(layout.target.join("textures/a.dds").exists() && !layout.target.join("textures/b.dds").exists());
        assert_eq!(store.profiles().profiles.len(), 2);
        assert!(store.delete_profile(DEFAULT_PROFILE).is_err());
        // All off, then back on.
        assert_eq!(store.suspend_all().unwrap(), 1);
        store.undeploy(&layout).unwrap();
        assert!(!layout.target.join("textures/a.dds").exists());
        assert_eq!(store.resume_all().unwrap(), 1);
        store.deploy(&layout).unwrap();
        assert!(layout.target.join("textures/a.dds").exists());
        assert_eq!(store.resume_all().unwrap(), 0);
    }

    #[test]
    fn roots_slugs_and_archives() {
        assert_eq!(slug("SkyUI 5.2 (SE)"), "skyui-5-2-se");
        assert_eq!(slug("!!!"), "mod");
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(t.path().join("Wrap/meshes")).unwrap();
        std::fs::write(t.path().join("Wrap/meshes/a.nif"), "").unwrap();
        assert_eq!(mod_root(t.path(), Path::new("/nonexistent")), "Wrap");
        // A wrapper around a folder the game has stops at the wrapper.
        let game = t.path().join("game");
        std::fs::create_dir_all(game.join("data")).unwrap();
        let st = t.path().join("st");
        std::fs::create_dir_all(st.join("Cool-1.0/data")).unwrap();
        std::fs::write(st.join("Cool-1.0/data/a.ini"), "").unwrap();
        assert_eq!(mod_root(&st, &game), "Cool-1.0");
        // Bethesda: target is Data/, so "Cool-1.0/Data" maps onto it.
        assert_eq!(mod_root(&st, &game.join("data")), "Cool-1.0/data");
        assert!(safe_rel("a/../b").is_err() && safe_rel("a/b").is_ok());
        std::fs::write(t.path().join("x.7z"), "").unwrap();
        std::fs::write(t.path().join("notes.txt"), "").unwrap();
        assert_eq!(archives_in(t.path()), vec![t.path().join("x.7z")]);
    }
}
