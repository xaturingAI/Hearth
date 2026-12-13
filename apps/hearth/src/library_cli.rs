//! `hearth library sync | list`.

use crate::context::Context;
use crate::library_sync::{self, Progress, SyncInput};
use hearth_core::models::Category;

pub fn sync(ctx: &Context) -> anyhow::Result<()> {
    let rt = tokio::runtime::Runtime::new()?;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let input = SyncInput { paths: ctx.paths.clone(), config: ctx.config.clone(), secrets: ctx.secrets.clone() };
    let report = rt.block_on(async move {
        let printer = tokio::spawn(async move {
            let mut last_pct = usize::MAX;
            while let Some(p) = rx.recv().await {
                match p {
                    Progress::Step(s) => eprintln!("{s}"),
                    Progress::Art { done, total } => {
                        let pct = done * 100 / total.max(1);
                        if pct / 10 != last_pct / 10 || done == total {
                            eprintln!("  artwork {done}/{total}");
                            last_pct = pct;
                        }
                    }
                }
            }
        });
        let r = library_sync::run(input, tx).await;
        let _ = printer.await;
        r
    })?;
    println!("{report}");
    for w in &report.warnings {
        println!("  warning: {w}");
    }
    Ok(())
}

pub fn list(ctx: &Context, installed_only: bool) -> anyhow::Result<()> {
    let games = ctx.db.games()?;
    let mut n = 0;
    for g in games.iter().filter(|g| !installed_only || g.install.is_some()) {
        n += 1;
        let inst = match &g.install {
            Some(i) if i.offline => "offline drive",
            Some(_) => "installed",
            None => "",
        };
        let cat = if g.category == Category::Game { String::new() } else { format!(" [{}]", g.category) };
        let hours = g.playtime_minutes as f64 / 60.0;
        println!("{:>8}  {:<48} {:>7.1} h  {}{}", g.provider_game_id, g.title, hours, inst, cat);
    }
    println!("{n} entries");
    Ok(())
}

/// Finds one entry by appid / local id, exact title, or a unique part of
/// the title.
pub fn find<'a>(games: &'a [hearth_core::library::GameRow], query: &str) -> anyhow::Result<&'a hearth_core::library::GameRow> {
    let q = query.trim();
    if let Some(g) = games.iter().find(|g| g.provider_game_id == q) {
        return Ok(g);
    }
    let lower = q.to_lowercase();
    if let Some(g) = games.iter().find(|g| g.title.to_lowercase() == lower) {
        return Ok(g);
    }
    let hits: Vec<_> = games.iter().filter(|g| g.title.to_lowercase().contains(&lower)).collect();
    match hits.as_slice() {
        [one] => Ok(one),
        [] => anyhow::bail!("nothing in the library matches {q:?}"),
        many => anyhow::bail!(
            "{q:?} matches {} entries: {}",
            many.len(),
            many.iter().take(6).map(|g| format!("{} ({})", g.title, g.provider_game_id)).collect::<Vec<_>>().join(", ")
        ),
    }
}

/// `hearth launch <query>`: starts the entry and waits until it exits.
pub fn launch(ctx: &mut Context, query: &str, hearth_client: bool) -> anyhow::Result<()> {
    use crate::launch::{self, Event};
    let games = ctx.db.games()?;
    let game = find(&games, query)?.clone();
    let plan = if hearth_client { launch::hearth_client_plan(&mut ctx.db, &ctx.paths, &ctx.config, &game)? } else { launch::plan(&mut ctx.db, &ctx.paths, &ctx.config, &game)? };
    match &plan {
        launch::Plan::Steam { url, .. } => eprintln!("{}: {url}", game.title),
        launch::Plan::Process { spec, .. } => {
            eprintln!("{}: {} {:?}", game.title, spec.program.display(), hearth_core::redact::args_for_log(&spec.args.iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>()));
            if let Some(p) = &spec.prefix {
                eprintln!("  prefix {}", p.display());
            }
            eprintln!("  log    {}", launch::log_file(game.id).display());
        }
    }
    let rt = tokio::runtime::Runtime::new()?;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let paths = ctx.paths.clone();
    let secrets = ctx.secrets.clone();
    rt.block_on(async move {
        // The launch task also cleans up after the game (Steam told the game
        // ended, session file and link removed): wait for all of it; the
        // channel closes when it is done.
        let task = tokio::spawn(launch::run(paths, secrets, game, plan, tx));
        let mut failed = None;
        while let Some(ev) = rx.recv().await {
            match ev {
                Event::Waiting(s) => eprintln!("{s}"),
                Event::Started { .. } => eprintln!("running…"),
                Event::Exited { code, minutes } => {
                    eprintln!("exited{}; Hearth playtime {minutes} min", code.map(|c| format!(" with code {c}")).unwrap_or_default());
                }
                Event::Failed(e) => failed = Some(e),
            }
        }
        let _ = task.await;
        match failed {
            Some(e) => anyhow::bail!(e),
            None => Ok(()),
        }
    })
}

/// `hearth library add <title> <target> [args...]`.
pub fn add(ctx: &mut Context, title: &str, target: &str, args: &[String]) -> anyhow::Result<()> {
    let is_url = target.contains("://");
    let target = if is_url { target.to_owned() } else { std::fs::canonicalize(target)?.to_string_lossy().into_owned() };
    let entry = hearth_core::library::LocalEntry {
        title: title.to_owned(),
        category: Category::Game,
        target,
        args: args.to_vec(),
        working_dir: None,
    };
    let id = ctx.db.add_local(&entry)?;
    let pgid: String = ctx.db.connection().query_row("SELECT provider_game_id FROM games WHERE id = ?1", [id], |r| r.get(0))?;
    println!("added {title:?} as local id {pgid}; start it with `hearth launch {pgid}` or from the window");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hearth_core::library::{ArtPaths, GameRow};
    use hearth_core::models::ProviderId;

    fn g(id: &str, title: &str) -> GameRow {
        GameRow {
            id: 1,
            provider: ProviderId::Steam,
            provider_game_id: id.into(),
            title: title.into(),
            sort_key: title.to_lowercase(),
            category: Category::Game,
            favorite: false,
            owned: true,
            playtime_minutes: 0,
            last_played: None,
            install: None,
            target: None,
            art: ArtPaths::default(),
            tag: None,
        }
    }

    #[test]
    fn finds_by_id_exact_title_or_unique_part() {
        let games = vec![g("1928420", "Farlight 84"), g("374320", "DARK SOULS III"), g("335300", "DARK SOULS II")];
        assert_eq!(find(&games, "1928420").unwrap().title, "Farlight 84");
        assert_eq!(find(&games, "farlight").unwrap().title, "Farlight 84");
        assert_eq!(find(&games, "dark souls ii").unwrap().provider_game_id, "335300", "exact title beats partial");
        assert!(find(&games, "dark").is_err(), "ambiguous");
        assert!(find(&games, "zzz").is_err());
    }
}
