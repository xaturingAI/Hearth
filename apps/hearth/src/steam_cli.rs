//! `hearth steam status | relogin | logout`: checks without the window.

use crate::context::Context;
use hearth_core::models::{AuthState, ProviderId};
use hearth_steam::SteamAuth;

/// The account to act on: the most recently used signed-in Steam account.
fn current(ctx: &Context) -> anyhow::Result<Option<hearth_core::db::AccountRow>> {
    Ok(ctx.db.accounts(ProviderId::Steam)?.into_iter().find(|a| a.state == AuthState::SignedIn))
}

pub fn status(ctx: &Context) -> anyhow::Result<()> {
    let auth = SteamAuth::new(ctx.secrets.clone());
    let accounts = ctx.db.accounts(ProviderId::Steam)?;
    if accounts.is_empty() {
        println!("No Steam account yet. Run `hearth` and sign in from the window.");
    }
    for a in accounts {
        let name = a.display_name.clone().unwrap_or_default();
        print!("{name} (SteamID {}): {}", a.account_id, a.state);
        if a.state == AuthState::SignedIn {
            match auth.saved_token_expiry(&name) {
                Ok(Some(exp)) => {
                    let days = (exp - hearth_core::db::unix_now()) / 86_400;
                    print!(", saved sign-in valid for about {days} more days");
                }
                Ok(None) => print!(", saved sign-in has no expiry"),
                Err(e) => print!(", saved sign-in: {e}"),
            }
        }
        println!();
    }
    Ok(())
}

pub fn relogin(ctx: &Context) -> anyhow::Result<()> {
    let a = current(ctx)?.ok_or_else(|| anyhow::anyhow!("no signed-in Steam account"))?;
    let name = a.display_name.unwrap_or_default();
    let auth = SteamAuth::new(ctx.secrets.clone());
    let rt = tokio::runtime::Runtime::new()?;
    let (signed, row) = rt.block_on(auth.sign_in_saved(&name))?;
    ctx.db.upsert_account(&row)?;
    println!(
        "Signed in again without a password: {} (SteamID {}), {} games owned.",
        signed.account, signed.steam_id, signed.games_owned
    );
    Ok(())
}

pub fn logout(ctx: &Context) -> anyhow::Result<()> {
    let a = current(ctx)?.ok_or_else(|| anyhow::anyhow!("no signed-in Steam account"))?;
    let name = a.display_name.clone().unwrap_or_default();
    let auth = SteamAuth::new(ctx.secrets.clone());
    let rt = tokio::runtime::Runtime::new()?;
    let mut row = rt.block_on(auth.sign_out(&name))?;
    row.account_id = a.account_id;
    ctx.db.upsert_account(&row)?;
    println!("Signed out of Steam ({name}); saved tokens removed.");
    Ok(())
}

/// `hearth steam owns <appid>`: ask Steam for the live ownership ticket.
pub fn owns(ctx: &Context, appid: u32) -> anyhow::Result<()> {
    let a = current(ctx)?.ok_or_else(|| anyhow::anyhow!("no signed-in Steam account"))?;
    let name = a.display_name.unwrap_or_default();
    let auth = SteamAuth::new(ctx.secrets.clone());
    let rt = tokio::runtime::Runtime::new()?;
    let owned = rt.block_on(async move {
        let conn = auth.session(&name).await?;
        hearth_steam::library::owns_now(&conn, appid).await
    })?;
    println!("app {appid}: {}", if owned { "owned" } else { "not owned by this account" });
    Ok(())
}

/// `hearth steam playing <appid>`: tells Valve this account plays the app
/// (with the persona state saved in Steam) and prints what Valve then
/// shows. Debug for the presence part of Hearth's Steam client.
pub fn playing(ctx: &Context, appid: u32) -> anyhow::Result<()> {
    let a = current(ctx)?.ok_or_else(|| anyhow::anyhow!("no signed-in Steam account"))?;
    let name = a.display_name.unwrap_or_default();
    let auth = SteamAuth::new(ctx.secrets.clone());
    let rt = tokio::runtime::Runtime::new()?;
    let shown = rt.block_on(async move {
        let conn = auth.session(&name).await?;
        Ok::<_, anyhow::Error>(crate::launch::announce_playing(&conn, u64::from(conn.steam_id()), Some(appid)).await)
    })?;
    match shown {
        Some((state, app)) if app != 0 => println!("Steam shows this account playing app {app} (persona state {state})"),
        Some((state, _)) => println!("Steam shows no game (persona state {state}; 0 = offline hides games)"),
        None => println!("Steam sent no persona update"),
    }
    Ok(())
}

/// `hearth steam stats <appid>`: Valve's stats for this account and app,
/// and whether the game-side table reads back (debug).
pub fn stats(ctx: &Context, appid: u32) -> anyhow::Result<()> {
    let a = current(ctx)?.ok_or_else(|| anyhow::anyhow!("no signed-in Steam account"))?;
    let name = a.display_name.unwrap_or_default();
    let auth = SteamAuth::new(ctx.secrets.clone());
    let rt = tokio::runtime::Runtime::new()?;
    let u = rt.block_on(async move {
        let conn = auth.session(&name).await?;
        hearth_steam::stats::get_user_stats(&conn, appid, u64::from(conn.steam_id()), &crate::launch::steam_language()).await
    })?;
    println!("result {}  crc {}  stats {}  achievements {}", u.eresult, u.crc, u.defs.len(), u.defs.iter().map(|d| d.bits.len()).sum::<usize>());
    let t = crate::steamlink::table_from(&u);
    let text = t.encode(u.eresult);
    match hearth_steamclient::userstats::Table::decode(&text) {
        Some(_) => println!("the game's client reads it: ok ({} bytes)", text.len()),
        None => {
            println!("the game's client REFUSES it; first bad line:");
            let mut ok = String::new();
            for l in text.lines() {
                let try_text = format!("{ok}{l}\nend\n");
                if l != "end" && hearth_steamclient::userstats::Table::decode(&try_text).is_none() {
                    println!("  {l}");
                    break;
                }
                ok.push_str(l);
                ok.push('\n');
            }
        }
    }
    Ok(())
}

/// `hearth steam install|verify <game>`: download without the Steam client.
pub fn install(ctx: &Context, query: &str, library: Option<std::path::PathBuf>) -> anyhow::Result<()> {
    use crate::steam_install::{self, Event, Job};
    let games: Vec<_> = ctx.db.games()?.into_iter().filter(|g| g.provider == ProviderId::Steam).collect();
    let game = crate::library_cli::find(&games, query)?;
    let appid: u32 = game.provider_game_id.parse()?;
    let library = library.or_else(|| game.install.as_ref().filter(|i| !i.offline).and_then(|i| steam_install::library_of(&i.path)));
    let job = Job { paths: ctx.paths.clone(), config: ctx.config.clone(), secrets: ctx.secrets.clone(), appid, library, limit: Default::default() };
    let rt = tokio::runtime::Runtime::new()?;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    rt.block_on(async move {
        tokio::spawn(steam_install::run(job, tx, Default::default()));
        let (mut last, start) = (101, std::time::Instant::now());
        while let Some(ev) = rx.recv().await {
            match ev {
                Event::Phase(p) => eprintln!("{p}"),
                Event::Progress { done, total, downloaded } => {
                    let pct = done * 100 / total.max(1);
                    if pct / 5 != last / 5 {
                        let mbps = downloaded as f64 / 1e6 / start.elapsed().as_secs_f64().max(0.1);
                        eprintln!("  {pct:>3}%  {:.1} MB downloaded  {mbps:.1} MB/s", downloaded as f64 / 1e6);
                        last = pct;
                    }
                }
                Event::Done { downloaded } => {
                    println!("Done: {:.1} MB downloaded in {:.0?}.", downloaded as f64 / 1e6, start.elapsed());
                }
                Event::Failed(e) => anyhow::bail!(e),
            }
        }
        Ok(())
    })
}
