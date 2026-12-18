//! `hearth epic status|login|code|logout|sync`.

use crate::context::Context;
use crate::epic;
use hearth_core::models::{AuthState, ProviderId};

pub fn status(ctx: &Context) -> anyhow::Result<()> {
    let Some(a) = epic::account(&ctx.db).filter(|a| a.state != AuthState::SignedOut) else {
        println!("Not signed in to Epic Games. Run: hearth epic login");
        return Ok(());
    };
    let name = a.display_name.clone().unwrap_or_default();
    let rt = tokio::runtime::Runtime::new()?;
    let client = epic::client()?;
    match rt.block_on(async {
        let s = epic::session(&ctx.secrets, &client).await?;
        client.verify(&s).await.map(|_| s)
    }) {
        Ok(s) => {
            let games = ctx.db.games()?.into_iter().filter(|g| g.provider == ProviderId::Epic && g.owned).count();
            println!("Signed in to Epic Games as {} (verified with Epic just now) · {games} games in the library", s.display_name);
        }
        Err(e) if e.is_signed_out() => {
            ctx.db.upsert_account(&hearth_core::db::AccountRow { state: AuthState::Expired, ..a })?;
            println!("The Epic sign-in for {name} has ended. Run: hearth epic login");
        }
        Err(e) => println!("Signed in to Epic Games as {name}, but Epic could not be checked: {e}"),
    }
    Ok(())
}

/// The browser way: prints the link, waits until the user confirms.
pub fn login(ctx: &mut Context, open: bool) -> anyhow::Result<()> {
    let rt = tokio::runtime::Runtime::new()?;
    let client = epic::client()?;
    let d = rt.block_on(client.start_device_login())?;
    println!("Sign in to Epic Games here, then press Confirm:\n  {}\n(code {}, valid {} minutes)", d.verification_uri_complete, d.user_code, d.expires_in / 60);
    if open && let Err(e) = crate::nexus::open_url(&d.verification_uri_complete) {
        println!("(could not open the browser: {e})");
    }
    println!("Waiting for Epic…");
    let s = rt.block_on(client.wait_for_device_login(&d, || false))?;
    finish(ctx, &rt, s)
}

/// The code way: `authorizationCode` (or the whole page) from
/// `hearth_epic::code_login_url()`.
pub fn code(ctx: &mut Context, pasted: Option<String>) -> anyhow::Result<()> {
    let Some(pasted) = pasted else {
        println!("Sign in here, then run `hearth epic code '<the whole page>'`:\n  {}", hearth_epic::code_login_url());
        return Ok(());
    };
    let code = hearth_epic::parse_auth_code(&pasted)?;
    let rt = tokio::runtime::Runtime::new()?;
    let s = rt.block_on(epic::client()?.sign_in_with_code(&code))?;
    finish(ctx, &rt, s)
}

fn finish(ctx: &mut Context, rt: &tokio::runtime::Runtime, s: hearth_epic::Session) -> anyhow::Result<()> {
    rt.block_on(epic::client()?.verify(&s))?;
    let name = s.display_name.clone();
    let row = rt.block_on(epic::signed_in(&ctx.secrets, s))?;
    ctx.db.upsert_account(&row)?;
    println!("Signed in to Epic Games as {name}. Loading your games…");
    sync(ctx, rt)
}

pub fn sync_cmd(ctx: &mut Context) -> anyhow::Result<()> {
    let rt = tokio::runtime::Runtime::new()?;
    sync(ctx, &rt)
}

fn sync(ctx: &mut Context, rt: &tokio::runtime::Runtime) -> anyhow::Result<()> {
    let r = rt.block_on(epic::sync_library(&mut ctx.db, &ctx.secrets))?;
    print!("{} Epic entries in your library ({} of them Unreal Engine content or Fab assets, hidden unless shown)", r.listed, r.unreal);
    if r.catalog_failed > 0 {
        print!(" ({} without details yet; tried again next sync)", r.catalog_failed);
    }
    println!(". Art comes with the next `hearth library sync` or in the window.");
    Ok(())
}

pub fn logout(ctx: &Context) -> anyhow::Result<()> {
    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(epic::sign_out(&ctx.secrets))?;
    if let Some(a) = epic::account(&ctx.db) {
        ctx.db.upsert_account(&hearth_core::db::AccountRow { state: AuthState::SignedOut, ..a })?;
    }
    println!("Signed out of Epic Games.");
    Ok(())
}

/// Epic's catalog entry for one cached app name, as JSON (no tokens).
pub fn catalog(ctx: &Context, app_name: &str) -> anyhow::Result<()> {
    let row = ctx.db.epic_rows()?.into_iter().find(|r| r.app_name == app_name).ok_or_else(|| anyhow::anyhow!("{app_name} is not in the Epic cache"))?;
    let rt = tokio::runtime::Runtime::new()?;
    let client = epic::client()?;
    let (loc, country) = epic::locale();
    let v = rt.block_on(async {
        let s = epic::session(&ctx.secrets, &client).await?;
        client.catalog_item(&s, &row.namespace, &row.catalog_item_id, &country, &loc).await
    })?;
    println!("{}", serde_json::to_string_pretty(&v)?);
    Ok(())
}

/// Summary of the current build's manifest (sizes, files, launch exe).
pub fn manifest(ctx: &Context, app_name: &str, dir: Option<&std::path::Path>) -> anyhow::Result<()> {
    let row = ctx.db.epic_rows()?.into_iter().find(|r| r.app_name == app_name).ok_or_else(|| anyhow::anyhow!("{app_name} is not in the Epic cache"))?;
    let rt = tokio::runtime::Runtime::new()?;
    let client = epic::client()?;
    let b = rt.block_on(async {
        let s = epic::session(&ctx.secrets, &client).await?;
        client.build(&s, &row.namespace, &row.catalog_item_id, &row.app_name).await
    })?;
    let m = &b.manifest;
    println!("{} build {} (manifest v{}, feature level {})", row.title, m.build_version, m.version, m.feature_level);
    println!("  launch: {} {}", m.launch_exe, m.launch_command);
    println!("  {} files, {:.2} GB installed, {} chunks, {:.2} GB to download", m.files.len(), m.install_size() as f64 / 1e9, m.chunks.len(), m.download_size() as f64 / 1e9);
    if !m.prereq_ids.is_empty() {
        println!("  prerequisite: {} ({} {})", m.prereq_name, m.prereq_path, m.prereq_args);
    }
    println!("  chunk hosts: {}", b.base_urls.iter().filter_map(|u| u.split('/').nth(2)).collect::<Vec<_>>().join(", "));
    if let Some(dir) = dir {
        let (mut same, mut missing, mut differ) = (0, Vec::new(), Vec::new());
        for f in &m.files {
            match std::fs::metadata(dir.join(&f.name)) {
                Ok(md) if md.len() == f.size() => same += 1,
                Ok(md) => differ.push(format!("{} ({} vs {})", f.name, md.len(), f.size())),
                Err(_) => missing.push(f.name.clone()),
            }
        }
        println!("  {}: {same} files match by size, {} differ, {} missing", dir.display(), differ.len(), missing.len());
        for d in differ.iter().take(10) {
            println!("    differs: {d}");
        }
        for d in missing.iter().take(10) {
            println!("    missing: {d}");
        }
    }
    Ok(())
}

/// An Epic game by app name or (part of) its title; games before DLC/apps.
pub fn find(ctx: &Context, q: &str) -> anyhow::Result<hearth_core::epic::EpicRow> {
    let rows = ctx.db.epic_rows()?;
    if let Some(r) = rows.iter().find(|r| r.app_name == q) {
        return Ok(r.clone());
    }
    let ql = q.to_lowercase();
    let mut hits: Vec<_> = rows.into_iter().filter(|r| r.title.to_lowercase().contains(&ql) && !r.unreal).collect();
    hits.sort_by_key(|r| (r.title.to_lowercase() != ql, r.kind != "game", r.title.len()));
    hits.dedup_by(|a, b| a.catalog_item_id == b.catalog_item_id);
    match hits.len() {
        0 => anyhow::bail!("no Epic game matches {q:?} (run: hearth epic sync)"),
        _ if hits[0].title.to_lowercase() == ql => Ok(hits.swap_remove(0)),
        1 => Ok(hits.swap_remove(0)),
        _ => anyhow::bail!("{q:?} matches several: {}", hits.iter().take(8).map(|r| r.title.as_str()).collect::<Vec<_>>().join(", ")),
    }
}

/// Runs an install/update/verify/link with progress on the terminal.
pub fn job(ctx: &mut Context, q: &str, mode: impl FnOnce(&hearth_core::epic::EpicRow) -> crate::epic_install::Mode) -> anyhow::Result<()> {
    use crate::steam_install::Event;
    let row = find(ctx, q)?;
    let mode = mode(&row);
    println!("{}: {:?}", row.title, mode);
    let job = crate::epic_install::Job { paths: ctx.paths.clone(), secrets: ctx.secrets.clone(), app_name: row.app_name.clone(), mode, pace: hearth_core::pace::Pace::from_config(&ctx.config.downloads) };
    let rt = tokio::runtime::Runtime::new()?;
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let started = std::time::Instant::now();
    rt.block_on(async move {
        let work = tokio::spawn(crate::epic_install::run(job, tx, cancel));
        let mut last_pct = u64::MAX;
        while let Some(ev) = rx.recv().await {
            match ev {
                Event::Phase(p) => println!("{p}"),
                Event::Progress { done, total, downloaded } => {
                    let pct = done * 100 / total.max(1);
                    if pct != last_pct && (pct % 5 == 0 || pct == 100) {
                        last_pct = pct;
                        let secs = started.elapsed().as_secs_f64().max(1.0);
                        if downloaded > 0 {
                            println!("  {pct}%  {:.0} / {:.0} MB  {:.1} MB/s", done as f64 / 1e6, total as f64 / 1e6, downloaded as f64 / 1e6 / secs);
                        } else {
                            println!("  {pct}%");
                        }
                    }
                }
                Event::Done { downloaded } => println!("Done ({:.0} MB downloaded, {:.0} s).", downloaded as f64 / 1e6, started.elapsed().as_secs_f64()),
                Event::Failed(e) => {
                    let _ = work.await;
                    anyhow::bail!(e)
                }
            }
        }
        let _ = work.await;
        Ok(())
    })
}

pub fn uninstall(ctx: &mut Context, q: &str) -> anyhow::Result<()> {
    let row = find(ctx, q)?;
    let freed = crate::epic_install::uninstall(&ctx.paths, &mut ctx.db, &row.app_name)?;
    println!("Removed {} ({:.1} GB freed; its Wine prefix and saves are kept).", row.title, freed as f64 / 1e9);
    Ok(())
}
