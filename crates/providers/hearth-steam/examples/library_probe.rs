//! Live check: owned games + store artwork URLs for the saved account.
//! `cargo run -p hearth-steam --example library_probe -- <account>`
//! Prints counts and the first few entries; no tokens are printed.

use hearth_steam::{SteamAuth, library};
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let account = std::env::args().nth(1).ok_or("usage: library_probe <account>")?;
    let paths = hearth_core::Paths::for_user().ok_or("no home")?;
    let (store, _) = hearth_secrets::open_default(&paths.data_dir.join("secrets"))?;
    let auth = SteamAuth::new(Arc::from(store));
    let conn = auth.session(&account).await?;
    let lib = library::fetch(&conn).await?;
    let hashed = lib.iter().filter(|e| e.art.capsule.as_deref().is_some_and(|u| !u.ends_with("library_600x900_2x.jpg"))).count();
    println!("{} games, {} with store-provided capsule names", lib.len(), hashed);
    for e in lib.iter().take(5) {
        println!("{} {:?} {}min last={:?}\n  capsule {:?}\n  hero {:?}", e.game.appid, e.game.name, e.game.playtime_minutes, e.game.last_played, e.art.capsule, e.art.hero);
    }
    if let Some(e) = lib.iter().find(|e| e.game.appid == 1928420) {
        println!("Farlight 84: {:?}", e.art.capsule);
    }
    Ok(())
}
