//! Wine tools for one game: which prefix and which Wine build it uses
//! (the same ones Play uses), the winetricks verb list, and running a verb
//! or tool with its output in a log. The window (`ui::tricks`) and the CLI
//! (`hearth tricks`) both use this.

use hearth_core::library::GameRow;
use hearth_core::models::{ProviderId, RunnerKind};
use hearth_core::{Config, Database, Paths};
use hearth_runners::tricks::{self, Verb, WineTools};
use std::path::{Path, PathBuf};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc::UnboundedSender;

/// A game's prefix and the Wine that owns it.
#[derive(Debug, Clone)]
pub struct GameWine {
    pub tools: WineTools,
    /// The Wine prefix (has `drive_c` once created).
    pub pfx: PathBuf,
    pub runner: String,
    /// Proton prefixes must be made by Proton (first Play), not by a bare
    /// `wine`, or Proton later treats them as foreign.
    pub proton: bool,
}

impl GameWine {
    pub fn exists(&self) -> bool {
        hearth_runners::launch::is_wine_prefix(&self.pfx)
    }
}

/// Finds the prefix and Wine for `game`.
/// - Steam game: `<library>/steamapps/compatdata/<appid>/pfx` with
///   proton-cachyos (what Steam runs it with here), like protontricks.
/// - Local Windows program or Epic game: the prefix and runner Play would
///   use.
pub fn for_game(db: &mut Database, paths: &Paths, config: &Config, game: &GameRow) -> anyhow::Result<GameWine> {
    let runners = crate::launch::runners(db, config)?;
    match game.provider {
        ProviderId::Steam => {
            let install = game.install.as_ref().filter(|i| !i.offline).ok_or_else(|| anyhow::anyhow!("{} is not installed on a mounted drive", game.title))?;
            // <library>/steamapps/common/<dir> → <library>/steamapps
            let steamapps = install.path.parent().and_then(Path::parent).ok_or_else(|| anyhow::anyhow!("unexpected install path {}", install.path.display()))?;
            let compat = steamapps.join("compatdata").join(&game.provider_game_id);
            // The game's own Proton choice, else the system proton-cachyos.
            let cfg = db.launch_config(game.id)?;
            let chosen = crate::launch::steam_proton(db, &cfg);
            let (_, runner) = runners
                .iter()
                .find(|(_, r)| r.path == chosen)
                .or_else(|| runners.iter().find(|(_, r)| r.kind == RunnerKind::ProtonCachyos))
                .or_else(|| runners.iter().find(|(_, r)| r.path.join("proton").is_file()))
                .ok_or_else(|| anyhow::anyhow!("no Proton runner found (proton-cachyos is expected in {})", hearth_runners::PROTON_CACHYOS_DIR))?;
            Ok(GameWine { tools: WineTools::for_runner(runner)?, pfx: compat.join("pfx"), runner: runner.name.clone(), proton: true })
        }
        ProviderId::Local | ProviderId::Epic => {
            let target = if game.provider == ProviderId::Epic {
                let inst = db.epic_install(&game.provider_game_id)?.ok_or_else(|| anyhow::anyhow!("{} is not installed", game.title))?;
                if !inst.path.is_dir() {
                    anyhow::bail!("{} is installed on a drive that is not mounted", game.title);
                }
                hearth_epic::install::file_path(&inst.path, &inst.launch_exe)?.to_string_lossy().into_owned()
            } else {
                game.target.clone().ok_or_else(|| anyhow::anyhow!("this entry has nothing to start"))?
            };
            if !hearth_runners::pe::is_windows_program(Path::new(&target)) {
                anyhow::bail!("{} is not a Windows program, so it has no Wine prefix", game.title);
            }
            let cfg = db.launch_config(game.id)?;
            let compat = crate::launch::local_compat(db, paths, game.id, &cfg, &target);
            let (_, runner) = hearth_runners::launch::pick_runner(&runners, cfg.runner_id, config.runners.default.as_deref())
                .ok_or_else(|| anyhow::anyhow!("no Wine or Proton runner found"))?;
            // Only makes Hearth's own `pfx` link; never changes the prefix.
            compat.prepare()?;
            let proton = runner.path.join("proton").is_file();
            if proton {
                crate::launch::repair_prefix(&runner.path, &compat.path().join("pfx"));
            }
            Ok(GameWine { tools: WineTools::for_runner(runner)?, pfx: tricks::wine_prefix(compat.path()), runner: runner.name.clone(), proton })
        }
        other => anyhow::bail!("{other} games come in a later phase"),
    }
}

/// Every winetricks verb. Cached in `~/.cache/hearth/winetricks-verbs.txt`
/// until the winetricks script changes (pkg upgrade).
pub fn verbs(paths: &Paths, tools: &WineTools) -> anyhow::Result<Vec<Verb>> {
    let wt = tricks::winetricks().ok_or(tricks::TricksError::NoWinetricks)?;
    let cache = paths.cache_dir.join("winetricks-verbs.txt");
    let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if let (Some(c), Some(w)) = (mtime(&cache), mtime(&wt))
        && c >= w
        && let Ok(text) = std::fs::read_to_string(&cache)
    {
        let v = tricks::parse_list_all(&text);
        if !v.is_empty() {
            return Ok(v);
        }
    }
    let out = tricks::list_all_command(&wt, tools, &paths.cache_dir).output()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let v = tricks::parse_list_all(&text);
    if v.is_empty() {
        anyhow::bail!("winetricks list-all printed no verbs: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    std::fs::create_dir_all(&paths.cache_dir)?;
    std::fs::write(&cache, text)?;
    Ok(v)
}

/// What to do in a prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    Install(Vec<String>),
    Tool(tricks::Tool),
}

impl Job {
    pub fn describe(&self) -> String {
        match self {
            Job::Install(v) => format!("winetricks {}", v.join(" ")),
            Job::Tool(t) => t.label().to_owned(),
        }
    }
}

/// `<state>/hearth/logs/<game>.tricks.log`, next to the game's own log.
pub fn log_file(game_id: i64) -> PathBuf {
    crate::launch::log_file(game_id).with_file_name(format!("{game_id}.tricks.log"))
}

/// Checks that `job` may run in `gw` (prefix made by Proton first; Proton
/// manages DXVK/VKD3D itself) and builds its command.
pub fn command(gw: &GameWine, job: &Job) -> anyhow::Result<std::process::Command> {
    if gw.proton && !gw.exists() {
        anyhow::bail!(tricks::TricksError::NoPrefix(gw.pfx.clone()));
    }
    match job {
        Job::Install(verbs) => {
            if let Some(bad) = verbs.iter().find(|v| !tricks::valid_verb(v)) {
                anyhow::bail!("not a winetricks verb: {bad:?}");
            }
            if gw.proton
                && let Some((v, why)) = verbs.iter().find_map(|v| tricks::proton_managed(v).map(|w| (v, w)))
            {
                anyhow::bail!("{v}: {why}");
            }
            let wt = tricks::winetricks().ok_or(tricks::TricksError::NoWinetricks)?;
            Ok(tricks::install_command(&wt, &gw.tools, &gw.pfx, verbs))
        }
        Job::Tool(t) => Ok(tricks::tool_command(&gw.tools, &gw.pfx, t)?),
    }
}

/// Runs `job`, appending its output to the game's tricks log and passing
/// each line to `lines`. Returns the exit code.
pub async fn run(game_id: i64, gw: GameWine, job: Job, lines: UnboundedSender<String>) -> anyhow::Result<Option<i32>> {
    use std::process::Stdio;
    use tokio::io::AsyncWriteExt;
    let cmd = command(&gw, &job)?;
    let log = log_file(game_id);
    if let Some(d) = log.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut file = tokio::fs::OpenOptions::new().create(true).append(true).open(&log).await?;
    file.write_all(format!("\n=== {} in {} ({})\n", job.describe(), gw.pfx.display(), gw.runner).as_bytes()).await?;
    let mut cmd = tokio::process::Command::from(cmd);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(false);
    let mut child = cmd.spawn()?;
    let (out, err) = (child.stdout.take(), child.stderr.take());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    for pipe in [out.map(|o| Box::new(o) as Box<dyn tokio::io::AsyncRead + Unpin + Send>), err.map(|e| Box::new(e) as _)].into_iter().flatten() {
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut r = BufReader::new(pipe).lines();
            while let Ok(Some(l)) = r.next_line().await {
                let _ = tx.send(l);
            }
        });
    }
    drop(tx);
    while let Some(l) = rx.recv().await {
        file.write_all(l.as_bytes()).await?;
        file.write_all(b"\n").await?;
        let _ = lines.send(l);
    }
    let status = child.wait().await?;
    file.write_all(format!("=== exit {:?}\n", status.code()).as_bytes()).await?;
    // `wineserver -k` exits 1 when no wineserver runs: nothing to stop.
    if job == Job::Tool(tricks::Tool::Kill) && status.code() == Some(1) {
        let _ = lines.send("No Wine programs were running.".into());
        return Ok(Some(0));
    }
    Ok(status.code())
}
