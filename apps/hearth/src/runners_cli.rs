//! `hearth runners ...`: installed runners and FreeBSD runner downloads.

use crate::context::Context;
use hearth_runners::catalog::{self, Candidate, Location, Source};
use std::path::PathBuf;

pub fn runners_dir(ctx: &Context) -> PathBuf {
    ctx.paths.data_dir.join("runners")
}

/// Every runner build the configured sources offer (folders and URLs).
pub async fn available(ctx: &Context) -> (Vec<Candidate>, Vec<String>) {
    available_from(&ctx.config.runners.repos, &ctx.paths.cache_dir).await
}

/// Same, from the `[runners] repos` list and Hearth's cache folder.
pub async fn available_from(repos: &[String], cache_dir: &std::path::Path) -> (Vec<Candidate>, Vec<String>) {
    let host = catalog::host_abi();
    let (mut out, mut errors) = (Vec::new(), Vec::new());
    for s in repos {
        let r = match Source::parse(s) {
            Source::Dir(d) => catalog::list_dir(&d, &host),
            Source::Url(u) => catalog::list_url(&u, &host, &cache_dir.join("runner-repo")).await,
        };
        match r {
            Ok(v) => out.extend(v),
            Err(e) => errors.push(format!("{s}: {e}")),
        }
    }
    // The same build from several sources: the first source wins.
    let mut seen = std::collections::HashSet::new();
    out.retain(|c| seen.insert(c.dir_name()));
    (out, errors)
}

pub fn list(ctx: &mut Context) -> anyhow::Result<()> {
    println!("This machine: {}", catalog::host_abi());
    for (_, r) in crate::launch::runners(&mut ctx.db, &ctx.config)? {
        println!("  installed  {:<32} {}", r.name, r.path.display());
    }
    let rt = tokio::runtime::Runtime::new()?;
    let (cands, errors) = rt.block_on(available(ctx));
    if ctx.config.runners.repos.is_empty() {
        println!("No runner sources set: add `repos = [\"<pkg repo URL or folder>\"]` under [runners] in config.toml.");
    }
    for c in &cands {
        let note = c.unfit.as_deref().map(|w| format!("  (not for this machine: {w})")).unwrap_or_default();
        println!("  available  {:<32} {}{note}", c.dir_name(), c.info.abi);
    }
    for e in errors {
        println!("  source error: {e}");
    }
    Ok(())
}

pub fn install(ctx: &mut Context, which: &str) -> anyhow::Result<()> {
    let rt = tokio::runtime::Runtime::new()?;
    let (cands, errors) = rt.block_on(available(ctx));
    for e in &errors {
        eprintln!("source error: {e}");
    }
    let c = cands
        .into_iter()
        .find(|c| c.dir_name() == which || c.info.name == which)
        .ok_or_else(|| anyhow::anyhow!("no runner {which:?} in the configured sources (see `hearth runners list`)"))?;
    if let Some(why) = &c.unfit {
        anyhow::bail!("{} cannot run here: {why}", c.dir_name());
    }
    let dir = runners_dir(ctx);
    let mut last = 0;
    let record = rt
        .block_on(fetch_and_unpack(&dir, &c, &mut |done, total| {
            let pct = total.map_or(0, |t| done * 100 / t.max(1));
            if pct >= last + 10 {
                last = pct;
                println!("  {pct}%");
            }
        }))
        .map_err(anyhow::Error::msg)?;
    ctx.db.upsert_runners(std::slice::from_ref(&record))?;
    println!("Installed {} in {}", record.name, record.path.display());
    Ok(())
}

/// Downloads (URL sources) and unpacks a checked FreeBSD runner build into
/// `dir`. The caller records it in the database.
pub async fn fetch_and_unpack(
    dir: &std::path::Path,
    c: &Candidate,
    progress: &mut (dyn FnMut(u64, Option<u64>) + Send),
) -> Result<hearth_core::models::RunnerRecord, String> {
    if let Some(why) = &c.unfit {
        return Err(format!("{} cannot run here: {why}", c.dir_name()));
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let file = match &c.location {
        Location::File(p) => p.clone(),
        Location::Url(u) => {
            let to = dir.join(format!(".{}.pkg", c.dir_name()));
            catalog::download(u, &to, c.info.pkgsize, progress).await?;
            to
        }
    };
    let (dir2, info, file2) = (dir.to_path_buf(), c.info.clone(), file.clone());
    let r = tokio::task::spawn_blocking(move || catalog::install_pkg(&file2, Some(&info), &dir2, &catalog::host_abi()))
        .await
        .map_err(|e| e.to_string())?;
    if matches!(c.location, Location::Url(_)) {
        let _ = std::fs::remove_file(&file);
    }
    r
}
