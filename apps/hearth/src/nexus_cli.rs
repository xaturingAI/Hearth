//! `hearth --nxm <link>` and `hearth nexus ...`.

use crate::context::Context;
use crate::nexus;
use hearth_nexus::NxmLink;

/// What the browser runs for a "Mod Manager Download" button: hand the
/// link to a running Hearth, else download and install it here.
pub fn handle_link(link: &str) -> anyhow::Result<()> {
    let paths = hearth_core::Paths::for_user().ok_or_else(|| anyhow::anyhow!("no home directory"))?;
    if nexus::send_to_running(&paths, link) {
        println!("Sent to the running Hearth.");
        return Ok(());
    }
    let mut ctx = Context::open()?;
    match nexus::parse(link).map_err(anyhow::Error::msg)? {
        NxmLink::Mod { game, mod_id, file_id, key, expires, .. } => {
            let rt = tokio::runtime::Runtime::new()?;
            let games = ctx.db.games()?;
            let client = nexus::client(&ctx.secrets)?;
            let game_id = rt.block_on(nexus::library_game_for_domain(&ctx.paths, &client, &game, &games)).map_err(anyhow::Error::msg)?;
            install_file(&mut ctx, &rt, &client, game_id, &game, mod_id, file_id, key.as_deref(), expires)
        }
        NxmLink::Collection { slug, .. } => {
            anyhow::bail!("collection {slug}: open Hearth (Manage → Mods → Collections) to install collections")
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn install_file(
    ctx: &mut Context,
    rt: &tokio::runtime::Runtime,
    client: &hearth_nexus::Client,
    game_id: i64,
    domain: &str,
    mod_id: u64,
    file_id: u64,
    key: Option<&str>,
    expires: Option<u64>,
) -> anyhow::Result<()> {
    let game = ctx.db.games()?.into_iter().find(|g| g.id == game_id).ok_or_else(|| anyhow::anyhow!("game not found"))?;
    let (store, layout) = crate::mods::for_game(&mut ctx.db, &ctx.paths, &ctx.config, &game)?;
    let downloads = store.dir.join("downloads");
    let mut last = 0;
    let file = rt
        .block_on(nexus::download_file(client, domain, mod_id, file_id, key, expires, &downloads, &mut |d, t| {
            let pct = t.map_or(0, |t| d * 100 / t.max(1));
            if pct >= last + 10 {
                last = pct;
                println!("  {pct}%");
            }
        }))
        .map_err(anyhow::Error::msg)?;
    let m = store.install_archive(&file, None, &layout.target)?;
    store.set_enabled(&m.id, true)?;
    let n = store.deploy(&layout)?;
    println!("{}: installed {} and turned it on ({n} files in the game)", game.title, m.name);
    if let Some(s) = crate::loaders::after_install(&store.dir, &layout, &m) {
        println!("{s}");
    }
    Ok(())
}

pub fn status(ctx: &Context) -> anyhow::Result<()> {
    match nexus::default_browser() {
        Some((id, name)) => println!("Browser: {name} ({id})"),
        None => println!("Browser: unknown (xdg-settings has no default)"),
    }
    println!("Handles Nexus 'Mod Manager Download' links: {}", if nexus::handler_registered() { "yes" } else { "no (`hearth nexus register-handler`)" });
    println!(
        "Sign in with Nexus (SSO): {}",
        if ctx.config.nexus.sso_application.is_empty() { "not available yet (Nexus Mods issues the application id)" } else { "available" }
    );
    if nexus::api_key(&ctx.secrets).is_none() {
        println!("Not signed in. Get your key at {} and run `hearth nexus login <key>`.", hearth_nexus::urls::API_KEY_PAGE);
        return Ok(());
    }
    let rt = tokio::runtime::Runtime::new()?;
    let a = rt.block_on(nexus::client(&ctx.secrets)?.validate())?;
    println!("Signed in as {} ({})", a.name, if a.is_premium { "Premium: direct downloads" } else { "free account: downloads go through the website button" });
    Ok(())
}

pub fn login(ctx: &Context, key: &str) -> anyhow::Result<()> {
    let rt = tokio::runtime::Runtime::new()?;
    let a = rt.block_on(hearth_nexus::Client::new(nexus::VERSION, Some(key.to_owned()))?.validate())?;
    nexus::save_key(&ctx.secrets, key)?;
    println!("Signed in to Nexus Mods as {}{}", a.name, if a.is_premium { " (Premium)" } else { "" });
    Ok(())
}

pub fn search(ctx: &mut Context, game: &str, words: &[String]) -> anyhow::Result<()> {
    let games = ctx.db.games()?;
    let g = crate::library_cli::find(&games, game)?.clone();
    let rt = tokio::runtime::Runtime::new()?;
    let client = nexus::client(&ctx.secrets)?;
    let (_, domain) = rt.block_on(nexus::game_for(&ctx.paths, &client, g.id, &g.title, steam_appid(&g))).map_err(anyhow::Error::msg)?;
    let q = words.join(" ");
    let (mods, total) = rt.block_on(client.search_mods(&domain, Some(&q).filter(|q| !q.is_empty()).map(|s| s.as_str()), 0, 20))?;
    println!("{} on Nexus Mods ({domain}): {total} mods{}", g.title, if q.is_empty() { String::new() } else { format!(" matching {q:?}") });
    for m in mods {
        println!("  {:>7}  {:<40} {:>8} endorsements  {}", m.mod_id, m.name, m.endorsements, m.author.unwrap_or_default());
    }
    Ok(())
}

pub fn files(ctx: &mut Context, game: &str, mod_id: u64) -> anyhow::Result<()> {
    let games = ctx.db.games()?;
    let g = crate::library_cli::find(&games, game)?.clone();
    let rt = tokio::runtime::Runtime::new()?;
    let client = nexus::client(&ctx.secrets)?;
    let (gid, domain) = rt.block_on(nexus::game_for(&ctx.paths, &client, g.id, &g.title, steam_appid(&g))).map_err(anyhow::Error::msg)?;
    for f in rt.block_on(client.mod_files(gid, mod_id))? {
        println!("  {:>8}  {:<13} {:<40} {}", f.file_id, f.category.unwrap_or_default(), f.name, f.version.unwrap_or_default());
    }
    println!("Download page: {}", hearth_nexus::urls::files_tab(&domain, mod_id));
    Ok(())
}

/// Premium accounts: download a file directly. Free accounts are sent to
/// the file's page to press "Mod Manager Download".
pub fn download(ctx: &mut Context, game: &str, mod_id: u64, file_id: u64) -> anyhow::Result<()> {
    let games = ctx.db.games()?;
    let g = crate::library_cli::find(&games, game)?.clone();
    let rt = tokio::runtime::Runtime::new()?;
    let client = nexus::client(&ctx.secrets)?;
    let account = rt.block_on(client.validate())?;
    let (_, domain) = rt.block_on(nexus::game_for(&ctx.paths, &client, g.id, &g.title, steam_appid(&g))).map_err(anyhow::Error::msg)?;
    if !account.is_premium {
        let page = hearth_nexus::urls::file_page(&domain, mod_id, file_id);
        println!("Free Nexus accounts download through the website. Opening {page}");
        println!("Press \"Mod Manager Download\" there; Hearth takes it from there.");
        nexus::open_url(&page)?;
        return Ok(());
    }
    install_file(ctx, &rt, &client, g.id, &domain, mod_id, file_id, None, None)
}

pub fn steam_appid(g: &hearth_core::library::GameRow) -> Option<u32> {
    (g.provider == hearth_core::models::ProviderId::Steam).then(|| g.provider_game_id.parse().ok()).flatten()
}
