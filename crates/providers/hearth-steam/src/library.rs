//! The owned Steam library and the store's artwork file names.
//!
//! - `Player.GetOwnedGames#1` (steammessages_player.steamclient.proto) with
//!   `include_appinfo`: names, playtime, last played.
//! - `StoreBrowse.GetItems#1` (steammessages_storebrowse.steamclient.proto)
//!   with `include_assets`: the exact file names of each app's library
//!   capsule, hero and header. Newer apps use hashed file names, so the CDN
//!   path cannot be guessed from the appid alone.

use crate::Result;
use steam_vent::{Connection, ConnectionTrait};
use steam_vent_proto_steam::steammessages_clientserver::{
    CMsgClientGetAppOwnershipTicket, CMsgClientGetAppOwnershipTicketResponse,
};
use steam_vent_proto_steam::steammessages_player_steamclient::CPlayer_GetOwnedGames_Request;
use steam_vent_proto_steam::steammessages_storebrowse_steamclient::{
    CStoreBrowse_GetItems_Request, StoreBrowseContext, StoreBrowseItemDataRequest, StoreItemID,
};

/// Where `asset_url_format` paths live. The format string is relative
/// (`steam/apps/<appid>/${FILENAME}?t=...`); Steam's own web pages load them
/// from this host.
pub const ASSET_HOST: &str = "https://shared.akamai.steamstatic.com/store_item_assets/";

/// Apps per `StoreBrowse.GetItems` request.
const STORE_BATCH: usize = 100;

/// One owned game, as Steam reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnedGame {
    pub appid: u32,
    pub name: String,
    pub sort_as: Option<String>,
    pub playtime_minutes: u32,
    /// Unix seconds; `None` if never played.
    pub last_played: Option<i64>,
    /// Hash of the 32x32 community icon (`img_icon_url`).
    pub icon_hash: Option<String>,
}

/// Full URLs of one app's store artwork. Any may be missing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoreArt {
    /// The store's name for the app (used for apps found only on disk).
    pub name: Option<String>,
    pub capsule: Option<String>,
    pub hero: Option<String>,
    pub header: Option<String>,
    pub logo: Option<String>,
    pub icon: Option<String>,
}

/// Everything the library needs for one owned app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryEntry {
    pub game: OwnedGame,
    pub art: StoreArt,
}

/// Owned games of the signed-in account, free games played included.
pub async fn owned_games(conn: &Connection) -> Result<Vec<OwnedGame>> {
    let req = CPlayer_GetOwnedGames_Request {
        steamid: Some(conn.steam_id().into()),
        include_appinfo: Some(true),
        include_played_free_games: Some(true),
        ..Default::default()
    };
    let resp = conn.service_method(req).await?;
    let mut out: Vec<OwnedGame> = resp
        .games
        .iter()
        .filter_map(|g| {
            let appid = u32::try_from(g.appid()).ok()?;
            Some(OwnedGame {
                appid,
                name: g.name().to_owned(),
                sort_as: g.sort_as.clone().filter(|s| !s.is_empty()),
                playtime_minutes: g.playtime_forever().max(0) as u32,
                last_played: Some(g.rtime_last_played() as i64).filter(|t| *t > 0),
                icon_hash: g.img_icon_url.clone().filter(|s| !s.is_empty()),
            })
        })
        .collect();
    out.sort_by_key(|g| g.appid);
    Ok(out)
}

/// Does the signed-in account own `appid` right now?
///
/// Steam's own client asks for an app ownership ticket:
/// `CMsgClientGetAppOwnershipTicket` (857) and its response (858), both in
/// `steammessages_clientserver.proto`. `eresult = 1` (`k_EResultOK`) means
/// a license exists; anything else means it does not. This catches refunds
/// and revocations that a cached `owned` row would miss.
///
/// `Err` means Steam could not answer (offline or timeout); the caller
/// decides whether to trust the last synced library instead.
pub async fn owns_now(conn: &Connection, appid: u32) -> Result<bool> {
    let mut req = CMsgClientGetAppOwnershipTicket::new();
    req.set_app_id(appid);
    let resp: CMsgClientGetAppOwnershipTicketResponse = conn.job(req).await?;
    Ok(resp.eresult() == 1)
}

/// Store artwork for `appids`, in batches. Apps the store does not know
/// (delisted, tools) get the classic per-appid paths as a fallback.
pub async fn store_art(conn: &Connection, appids: &[u32]) -> Result<Vec<(u32, StoreArt)>> {
    let mut out = Vec::with_capacity(appids.len());
    for chunk in appids.chunks(STORE_BATCH) {
        let req = CStoreBrowse_GetItems_Request {
            ids: chunk.iter().map(|&appid| StoreItemID { appid: Some(appid), ..Default::default() }).collect(),
            context: Some(StoreBrowseContext {
                language: Some("english".into()),
                country_code: Some("US".into()),
                ..Default::default()
            })
            .into(),
            data_request: Some(StoreBrowseItemDataRequest { include_assets: Some(true), ..Default::default() }).into(),
            ..Default::default()
        };
        let resp = conn.service_method(req).await?;
        let mut found = std::collections::HashMap::new();
        for item in &resp.store_items {
            let appid = item.appid();
            if appid == 0 {
                continue;
            }
            let mut art = match item.assets.as_ref() {
                Some(a) => art_from_assets(
                    appid,
                    a.asset_url_format(),
                    [a.library_capsule_2x(), a.library_capsule()],
                    [a.library_hero(), a.library_hero_2x()],
                    a.header(),
                ),
                None => classic_art(appid),
            };
            art.name = item.name.clone().filter(|n| !n.is_empty());
            found.insert(appid, art);
        }
        for &appid in chunk {
            out.push((appid, found.remove(&appid).unwrap_or_else(|| classic_art(appid))));
        }
    }
    Ok(out)
}

/// The owned library with artwork URLs, ready to store.
pub async fn fetch(conn: &Connection) -> Result<Vec<LibraryEntry>> {
    let games = owned_games(conn).await?;
    let ids: Vec<u32> = games.iter().map(|g| g.appid).collect();
    let art = store_art(conn, &ids).await?;
    Ok(games
        .into_iter()
        .zip(art)
        .map(|(game, (_, mut art))| {
            art.icon = game.icon_hash.as_deref().map(|h| icon_url(game.appid, h));
            LibraryEntry { game, art }
        })
        .collect())
}

/// Builds full URLs from the store's `asset_url_format` and file names.
/// The first non-empty name of each list wins.
pub fn art_from_assets(appid: u32, format: &str, capsule: [&str; 2], hero: [&str; 2], header: &str) -> StoreArt {
    let pick = |names: &[&str]| -> Option<String> {
        let name = names.iter().find(|n| !n.is_empty())?;
        if format.is_empty() {
            return Some(format!("{ASSET_HOST}steam/apps/{appid}/{name}"));
        }
        Some(format!("{ASSET_HOST}{}", format.replace("${FILENAME}", name)))
    };
    let classic = classic_art(appid);
    StoreArt {
        capsule: pick(&capsule).or(classic.capsule),
        hero: pick(&hero).or(classic.hero),
        header: pick(&[header]).or(classic.header),
        // The store proto has no logo field; the classic path still serves it.
        logo: classic.logo,
        icon: None,
        name: None,
    }
}

/// The fixed per-appid paths older apps use.
pub fn classic_art(appid: u32) -> StoreArt {
    let base = format!("{ASSET_HOST}steam/apps/{appid}");
    StoreArt {
        capsule: Some(format!("{base}/library_600x900_2x.jpg")),
        hero: Some(format!("{base}/library_hero.jpg")),
        header: Some(format!("{base}/header.jpg")),
        logo: Some(format!("{base}/logo.png")),
        icon: None,
        name: None,
    }
}

/// The community icon (`img_icon_url` hash).
pub fn icon_url(appid: u32, hash: &str) -> String {
    format!("https://media.steampowered.com/steamcommunity/public/images/apps/{appid}/{hash}.jpg")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashed_names_use_the_format_string() {
        let a = art_from_assets(
            1928420,
            "steam/apps/1928420/${FILENAME}?t=1700000000",
            ["", "abc123/library_capsule.jpg"],
            ["def/library_hero.jpg", ""],
            "header.jpg",
        );
        assert_eq!(
            a.capsule.as_deref(),
            Some("https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/1928420/abc123/library_capsule.jpg?t=1700000000")
        );
        assert!(a.hero.unwrap().ends_with("def/library_hero.jpg?t=1700000000"));
        assert!(a.logo.unwrap().ends_with("/1928420/logo.png"));
    }

    #[test]
    fn missing_names_fall_back_to_classic_paths() {
        let a = art_from_assets(10, "steam/apps/10/${FILENAME}", ["", ""], ["", ""], "");
        assert_eq!(a, classic_art(10));
    }
}
