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
