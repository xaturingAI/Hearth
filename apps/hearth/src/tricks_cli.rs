//! `hearth tricks <game> ...`: the Wine tools from the terminal.

use crate::context::Context;
use crate::tricks::{self, GameWine, Job};

fn game_wine(ctx: &mut Context, query: &str) -> anyhow::Result<(i64, String, GameWine)> {
    let games = ctx.db.games()?;
    let g = crate::library_cli::find(&games, query)?;
    let gw = tricks::for_game(&mut ctx.db, &ctx.paths, &ctx.config, g)?;
    Ok((g.id, g.title.clone(), gw))
}

pub fn info(ctx: &mut Context, query: &str) -> anyhow::Result<()> {
    let (_, title, gw) = game_wine(ctx, query)?;
    println!("{title}");
    println!("  prefix   {}{}", gw.pfx.display(), if gw.exists() { "" } else { "  (not created yet: start the game once)" });
    println!("  wine     {} ({})", gw.tools.wine.display(), gw.runner);
    let installed = hearth_runners::tricks::installed(&gw.pfx);
    println!("  winetricks: {}", if installed.is_empty() { "nothing installed".into() } else { installed.join(" ") });
    Ok(())
}

pub fn verbs(ctx: &mut Context, query: &str, search: Option<&str>) -> anyhow::Result<()> {
    let (_, _, gw) = game_wine(ctx, query)?;
    let installed = hearth_runners::tricks::installed(&gw.pfx);
    let word = search.map(str::to_lowercase);
    for v in tricks::verbs(&ctx.paths, &gw.tools)? {
        if let Some(w) = &word
            && !v.name.to_lowercase().contains(w)
            && !v.title.to_lowercase().contains(w)
        {
            continue;
        }
        let mark = if installed.contains(&v.name) { "✓" } else { " " };
        println!("{mark} {:<9} {:<24} {}", v.category, v.name, v.title);
    }
    Ok(())
}

pub fn run(ctx: &mut Context, query: &str, job: Job) -> anyhow::Result<()> {
    let (id, title, gw) = game_wine(ctx, query)?;
    println!("{}: {} (log: {})", title, job.describe(), tricks::log_file(id).display());
    let rt = tokio::runtime::Runtime::new()?;
    let code = rt.block_on(async move {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let work = tokio::spawn(tricks::run(id, gw, job, tx));
        while let Some(l) = rx.recv().await {
            println!("  {l}");
        }
        work.await?
    })?;
    match code {
        Some(0) => println!("Done."),
        c => anyhow::bail!("finished with exit code {c:?}"),
    }
    Ok(())
}
