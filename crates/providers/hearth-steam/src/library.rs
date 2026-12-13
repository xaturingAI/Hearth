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
    Ok(ownership_ticket(conn, appid).await?.is_some())
}

/// Valve's signed app ownership ticket for `appid` (what Steam's client
/// hands a game through `ISteamAppTicket`), or `None` when Valve says the
/// account has no licence. A ticket for another app is refused.
pub async fn ownership_ticket(conn: &Connection, appid: u32) -> Result<Option<Vec<u8>>> {
    let mut req = CMsgClientGetAppOwnershipTicket::new();
    req.set_app_id(appid);
    let resp: CMsgClientGetAppOwnershipTicketResponse = conn.job(req).await?;
    if resp.eresult() != 1 {
        return Ok(None);
    }
    if resp.app_id() != appid {
        return Err(crate::SteamError::Content(format!("Steam sent an ownership ticket for app {} instead of {appid}", resp.app_id())));
    }
    Ok(Some(resp.ticket().to_vec()))
}

/// Tells Valve what this account is playing (`CMsgClientGamesPlayed`,
/// as Steam's client sends when a game starts); `None` = nothing (sent
/// when it ends). Friends and the profile show it.
pub async fn set_playing(conn: &Connection, appid: Option<u32>) -> Result<()> {
    // Steam's client (and SteamKit, node-steam-user) send it under
    // `ClientGamesPlayedWithDataBlob` (5410).
    use steam_vent_proto_steam::enums_clientserver::EMsg;
    conn.send_with_kind(games_played(appid), EMsg::k_EMsgClientGamesPlayedWithDataBlob).await?;
    Ok(())
}

/// The persona state the user chose in Steam's friends list (0 offline,
/// 1 online, 2 busy, 3 away, 4 snooze, 7 invisible), saved in
/// `userdata/<account>/config/localconfig.vdf` as
/// `"FriendStoreLocalPrefs_<account>" "{\"ePersonaState\":1,…}"`.
/// `None` when the file does not say.
pub fn saved_persona_state(localconfig: &str, account: u32) -> Option<u32> {
    let key = format!("\"FriendStoreLocalPrefs_{account}\"");
    let line = localconfig.lines().find(|l| l.trim_start().starts_with(&key))?;
    let rest = &line[line.find("ePersonaState")? + "ePersonaState".len()..];
    let rest = rest.trim_start_matches(['\\', '"', ':', ' ']);
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok().filter(|s| *s <= 7 && *s != 5 && *s != 6)
}

/// Sets this session's persona state (what Steam's client sends at sign-in
/// from the user's saved choice). Returns Valve's answer for this account:
/// (persona state, app being played), or `None` if Valve did not answer.
pub async fn set_persona(conn: &Connection, state: u32) -> Result<Option<(u32, u32)>> {
    use steam_vent_proto_steam::steammessages_clientserver_friends::{CMsgClientChangeStatus, CMsgClientPersonaState};
    let mut m = CMsgClientChangeStatus::new();
    m.set_persona_state(state);
    m.set_need_persona_response(true);
    let answers = Box::pin(conn.on::<CMsgClientPersonaState>());
    conn.send(m).await?;
    Ok(own_entry(conn, answers).await.map(|f| (f.persona_state(), f.game_played_app_id())))
}

/// This account's entry from the persona messages that follow (messages
/// about other users are skipped), within 5 s.
async fn own_entry(
    conn: &Connection,
    mut answers: impl futures_util::Stream<Item = std::result::Result<steam_vent_proto_steam::steammessages_clientserver_friends::CMsgClientPersonaState, steam_vent::NetworkError>> + Unpin,
) -> Option<steam_vent_proto_steam::steammessages_clientserver_friends::cmsg_client_persona_state::Friend> {
    use futures_util::StreamExt;
    let me = u64::from(conn.steam_id());
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while let Some(Ok(p)) = answers.next().await {
            if let Some(f) = p.friends.into_iter().find(|f| f.friendid() == me) {
                return Some(f);
            }
        }
        None
    })
    .await
    .ok()
    .flatten()
}

/// The account's Steam name (persona name), from Valve. `None` when Valve
/// sends none.
pub async fn persona_name(conn: &Connection) -> Result<Option<String>> {
    use steam_vent_proto_steam::steammessages_clientserver_friends::{CMsgClientPersonaState, CMsgClientRequestFriendData};
    let me = u64::from(conn.steam_id());
    let mut req = CMsgClientRequestFriendData::new();
    // PlayerName.
    req.set_persona_state_requested(2);
    req.friends.push(me);
    let answers = Box::pin(conn.on::<CMsgClientPersonaState>());
    conn.send(req).await?;
    Ok(own_entry(conn, answers).await.map(|f| f.player_name().to_owned()).filter(|n| !n.is_empty() && !n.contains(['\n', '\r', '\0'])))
}

/// The message [`set_playing`] sends.
pub fn games_played(appid: Option<u32>) -> steam_vent_proto_steam::steammessages_clientserver::CMsgClientGamesPlayed {
    use steam_vent_proto_steam::steammessages_clientserver::{CMsgClientGamesPlayed, cmsg_client_games_played::GamePlayed};
    let mut m = CMsgClientGamesPlayed::new();
    // Linux, as the login says (steam-vent logs on with os type 203).
    m.set_client_os_type(203);
    if let Some(appid) = appid {
        let mut g = GamePlayed::new();
        g.set_game_id(u64::from(appid));
        g.set_process_id(std::process::id());
        m.games_played.push(g);
    }
    m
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

    /// gp-persona: the saved choice is read only from this account's entry
    /// and only as a real persona state.
    #[test]
    fn saved_persona_state_is_this_accounts_choice() {
        let cfg = "\t\t\"FriendStoreLocalPrefs_93635276\"\t\t\"{\\\"ePersonaState\\\":1,\\\"strNonFriendsAllowedToMsg\\\":\\\"\\\"}\"\n";
        assert_eq!(saved_persona_state(cfg, 93635276), Some(1));
        assert_eq!(saved_persona_state(cfg, 1), None);
        assert_eq!(saved_persona_state(&cfg.replace(":1,", ":7,"), 93635276), Some(7));
        assert_eq!(saved_persona_state(&cfg.replace(":1,", ":0,"), 93635276), Some(0));
        for bad in [":9,", ":5,", ":x,", ":,"] {
            assert_eq!(saved_persona_state(&cfg.replace(":1,", bad), 93635276), None, "{bad}");
        }
        assert_eq!(saved_persona_state("", 93635276), None);
    }

    /// gp-message: playing names exactly this app; stopping names none.
    #[test]
    fn games_played_names_only_this_app() {
        let on = games_played(Some(2386250));
        assert_eq!(on.games_played.len(), 1);
        assert_eq!(on.games_played[0].game_id(), 2386250);
        assert_eq!(on.games_played[0].process_id(), std::process::id());
        assert!(games_played(None).games_played.is_empty());
    }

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
