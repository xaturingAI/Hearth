//! Epic Games Store in Hearth (non-UI part): the saved sign-in, one shared
//! session per process, and the library sync.
//!
//! Only the refresh token is saved (hearth-secrets, key [`SECRET`]); Epic
//! replaces it on every refresh, so refreshes are serialized and the new
//! one is saved at once.

use hearth_core::Database;
use hearth_core::db::AccountRow;
use hearth_core::epic::EpicRow;
use hearth_core::library::StoreGame;
use hearth_core::models::{ArtSlot, AuthState, Category, ProviderId};
use hearth_epic::library::{self, Art, Kind};
use hearth_epic::{Client, EpicError, Session};
use hearth_secrets::SecretStore;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

pub const SECRET: &str = "epic:session";
/// Catalog details are asked again after this long.
const CATALOG_DAYS: i64 = 7;
/// Catalog requests at a time.
const PARALLEL: usize = 8;

#[derive(Serialize, Deserialize)]
struct Saved {
    refresh_token: String,
    account_id: String,
    display_name: String,
}

/// The session in use by this process (refreshed when it runs out).
static CURRENT: tokio::sync::Mutex<Option<Session>> = tokio::sync::Mutex::const_new(None);

pub fn client() -> Result<Client, EpicError> {
    Client::new(crate::nexus::VERSION)
}

/// Saves a new sign-in and makes it the current session.
pub async fn signed_in(secrets: &Arc<dyn SecretStore>, s: Session) -> anyhow::Result<AccountRow> {
    save(secrets, &s)?;
    let row = account_row(&s, AuthState::SignedIn);
    *CURRENT.lock().await = Some(s);
    Ok(row)
}

fn save(secrets: &Arc<dyn SecretStore>, s: &Session) -> anyhow::Result<()> {
    let refresh = s.refresh_token.as_ref().ok_or_else(|| anyhow::anyhow!("Epic gave no refresh token"))?;
    let saved = Saved { refresh_token: refresh.expose().clone(), account_id: s.account_id.clone(), display_name: s.display_name.clone() };
    secrets.set(SECRET, &serde_json::to_string(&saved)?)?;
    Ok(())
}

fn saved(secrets: &Arc<dyn SecretStore>) -> Option<Saved> {
    let raw = secrets.get(SECRET).ok().flatten()?;
    serde_json::from_str(raw.expose()).ok()
}

pub fn account_row(s: &Session, state: AuthState) -> AccountRow {
    AccountRow {
        provider: ProviderId::Epic,
        account_id: s.account_id.clone(),
        display_name: Some(s.display_name.clone()),
        state,
        secret_ref: Some(SECRET.into()),
    }
}

/// The signed-in Epic account in the database, if any.
pub fn account(db: &Database) -> Option<AccountRow> {
    db.accounts(ProviderId::Epic).ok()?.into_iter().next()
}

/// A usable session: the current one, else a refresh of the saved token.
/// When another Hearth process refreshed first, the token it saved is
/// tried once more.
pub async fn session(secrets: &Arc<dyn SecretStore>, client: &Client) -> Result<Session, EpicError> {
    let mut cur = CURRENT.lock().await;
    if let Some(s) = cur.as_ref()
        && s.fresh(hearth_epic::now(), 120)
    {
        return Ok(s.clone());
    }
    let first = saved(secrets).ok_or_else(|| EpicError::Input("not signed in to Epic".into()))?;
    let s = match client.refresh(&first.refresh_token).await {
        Ok(s) => s,
        Err(e) if e.is_signed_out() => match saved(secrets) {
            Some(again) if again.refresh_token != first.refresh_token => client.refresh(&again.refresh_token).await?,
            _ => return Err(e),
        },
        Err(e) => return Err(e),
    };
    if let Err(e) = save(secrets, &s) {
        tracing::warn!("saving the new Epic sign-in: {e}");
    }
    *cur = Some(s.clone());
    Ok(s)
}

/// Signs out: ends the session at Epic (best effort) and forgets the token.
pub async fn sign_out(secrets: &Arc<dyn SecretStore>) -> anyhow::Result<()> {
    let s = CURRENT.lock().await.take();
    if let Some(s) = s
        && let Ok(c) = client()
    {
        c.end_session(&s).await;
    }
    secrets.delete(SECRET)?;
    Ok(())
}

/// Catalog language and country from `LANG` (`en_US.UTF-8` → `en-US`, `US`).
pub fn locale() -> (String, String) {
    let lang = std::env::var("LC_ALL").ok().filter(|v| !v.is_empty()).or_else(|| std::env::var("LANG").ok()).unwrap_or_default();
    parse_locale(&lang)
}

fn parse_locale(lang: &str) -> (String, String) {
    let base = lang.split(['.', '@']).next().unwrap_or("");
    match base.split_once('_') {
        Some((l, c)) if l.len() == 2 && c.len() == 2 => (format!("{l}-{c}"), c.to_owned()),
        _ => ("en-US".into(), "US".into()),
    }
}

/// What an Epic sync did.
#[derive(Debug, Default)]
pub struct SyncResult {
    /// Games and apps listed in the library.
    pub listed: usize,
    /// Catalog lookups that failed (tried again next sync).
    pub catalog_failed: usize,
    /// Of the listed, Unreal Engine content (tagged, hidden by default).
    pub unreal: usize,
}

/// Owned Epic games into the library, with art URLs. Catalog details are
/// cached in `epic_games` and asked again only for new or old entries.
pub async fn sync_library(db: &mut Database, secrets: &Arc<dyn SecretStore>) -> Result<SyncResult, EpicError> {
    let client = client()?;
    let s = session(secrets, &client).await?;
    let items = client.library_items(&s).await?;
    let assets = client.windows_assets(&s).await?;
    let owned = library::owned_items(&items);
    let cached: HashMap<String, EpicRow> = db.epic_rows().map_err(db_err)?.into_iter().map(|r| (r.app_name.clone(), r)).collect();
    let now = hearth_epic::now();
    // Owned app names per catalog item: Epic lists one app name per engine
    // version of the same item, the catalog is asked once per item.
    let mut groups: BTreeMap<(String, String), Vec<library::LibraryItem>> = BTreeMap::new();
    for i in &owned {
        groups.entry((i.namespace.clone(), i.catalog_item_id.clone())).or_default().push(i.clone());
    }
    let stale: Vec<Vec<library::LibraryItem>> = groups
        .values()
        .filter(|g| {
            g.iter().any(|i| {
                let app = i.app_name.as_deref().unwrap_or("");
                cached.get(app).is_none_or(|r| r.catalog_item_id != i.catalog_item_id || now - r.catalog_fetched_at > CATALOG_DAYS * 86400)
            })
        })
        .cloned()
        .collect();

    let (loc, country) = locale();
    let mut result = SyncResult::default();
    let mut fresh = Vec::new();
    {
        use iced::futures::StreamExt;
        let jobs: Vec<_> = stale
            .into_iter()
            .map(|group| {
                let (client, s, loc, country) = (client.clone(), s.clone(), loc.clone(), country.clone());
                async move {
                    let first = &group[0];
                    let r = client.catalog_item(&s, &first.namespace, &first.catalog_item_id, &country, &loc).await;
                    (group, r)
                }
            })
            .collect();
        let fetched: Vec<_> = iced::futures::stream::iter(jobs).buffer_unordered(PARALLEL).collect().await;
        for (group, r) in fetched {
            match r {
                Ok(cat) => {
                    let cat = cat.unwrap_or(serde_json::Value::Null);
                    for i in &group {
                        let app = i.app_name.clone().unwrap_or_default();
                        let g = library::game_from_catalog(i, &cat, assets.get(&app));
                        fresh.push(EpicRow {
                            app_name: g.app_name,
                            namespace: g.namespace,
                            catalog_item_id: g.catalog_item_id,
                            title: g.title,
                            kind: g.kind.as_str().into(),
                            windows_build: g.windows_build,
                            requires_ot: g.requires_ot,
                            can_run_offline: g.can_run_offline,
                            art: serde_json::to_string(&g.art).ok(),
                            developer: g.developer,
                            catalog_fetched_at: now,
                            categories: serde_json::to_string(&g.categories).ok(),
                            unreal: g.unreal,
                        });
                    }
                }
                Err(e) if e.is_signed_out() => return Err(e),
                Err(e) => {
                    result.catalog_failed += 1;
                    tracing::debug!(catalog = %group[0].catalog_item_id, "Epic catalog: {e}");
                }
            }
        }
    }
    db.upsert_epic(&fresh).map_err(db_err)?;
    let builds: Vec<(String, Option<String>)> = owned
        .iter()
        .filter_map(|i| i.app_name.clone())
        .map(|a| {
            let b = assets.get(&a).map(|x| x.build_version.clone());
            (a, b)
        })
        .collect();
    db.set_epic_builds(&builds).map_err(db_err)?;

    let rows: HashMap<String, EpicRow> = db.epic_rows().map_err(db_err)?.into_iter().map(|r| (r.app_name.clone(), r)).collect();
    let listed = entries(&groups, &rows);
    let games: Vec<StoreGame> = listed.iter().map(|r| store_game(r)).collect();
    result.unreal = games.iter().filter(|g| g.tag.is_some()).count();
    db.sync_owned(ProviderId::Epic, &games).map_err(db_err)?;
    db.set_store_art(ProviderId::Epic, &art_slots(&listed)).map_err(db_err)?;
    result.listed = games.len();
    Ok(result)
}

/// One cached row per catalog item (see [`library::pick_entry`]), games
/// and apps only (DLC and mods belong to their game).
fn entries<'a>(groups: &BTreeMap<(String, String), Vec<library::LibraryItem>>, rows: &'a HashMap<String, EpicRow>) -> Vec<&'a EpicRow> {
    groups
        .values()
        .filter_map(|g| {
            let names: Vec<(&str, bool)> = g
                .iter()
                .filter_map(|i| rows.get(i.app_name.as_deref()?))
                .map(|r| (r.app_name.as_str(), r.windows_build.is_some()))
                .collect();
            rows.get(library::pick_entry(&names)?)
        })
        .filter(|r| Kind::parse(&r.kind).listed())
        .collect()
}

/// The library row for a cached Epic item: Unreal Engine content is a tool
/// with the Unreal Engine tag (hidden unless shown), other software an app.
fn store_game(r: &EpicRow) -> StoreGame {
    let categories: Vec<String> = r.categories.as_deref().and_then(|c| serde_json::from_str(c).ok()).unwrap_or_default();
    let (category, tag) = if r.unreal || library::unreal_category(&categories) {
        (Category::Tool, Some(hearth_core::library::TAG_UNREAL.to_owned()))
    } else if library::is_engine_asset(&categories) {
        (Category::Tool, Some(hearth_core::library::TAG_FAB.to_owned()))
    } else if r.kind == "app" {
        (Category::App, None)
    } else {
        (Category::Game, None)
    };
    StoreGame { provider_game_id: r.app_name.clone(), title: r.title.clone(), sort_title: None, category, playtime_minutes: None, last_played: None, tag }
}

/// Epic box art in Hearth's slots: tall = grid capsule, wide = page
/// backdrop and header, logo, thumbnail = list icon.
fn art_slots(rows: &[&EpicRow]) -> Vec<(String, ArtSlot, String)> {
    let mut out = Vec::new();
    for r in rows {
        let Some(a) = r.art.as_deref().and_then(|j| serde_json::from_str::<Art>(j).ok()) else { continue };
        for (slot, url) in [(ArtSlot::Capsule, &a.tall), (ArtSlot::Hero, &a.wide), (ArtSlot::Header, &a.wide), (ArtSlot::Logo, &a.logo), (ArtSlot::Icon, &a.thumb)] {
            if let Some(u) = url {
                out.push((r.app_name.clone(), slot, u.clone()));
            }
        }
    }
    out
}

fn db_err(e: hearth_core::db::DbError) -> EpicError {
    EpicError::Input(format!("database: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_from_lang() {
        let parse = parse_locale;
        assert_eq!(parse("de_DE.UTF-8"), ("de-DE".to_owned(), "DE".to_owned()));
        assert_eq!(parse("C.UTF-8"), ("en-US".to_owned(), "US".to_owned()));
        assert_eq!(parse(""), ("en-US".to_owned(), "US".to_owned()));
    }

    #[test]
    fn art_goes_to_slots() {
        let art = Art { tall: Some("https://t".into()), wide: Some("https://w".into()), logo: None, thumb: Some("https://s".into()) };
        let row = EpicRow {
            app_name: "Sugar".into(),
            namespace: "n".into(),
            catalog_item_id: "c".into(),
            title: "Sugar".into(),
            kind: "game".into(),
            windows_build: None,
            requires_ot: false,
            can_run_offline: true,
            art: serde_json::to_string(&art).ok(),
            developer: None,
            catalog_fetched_at: 0,
            categories: None,
            unreal: false,
        };
        let slots = art_slots(&[&row]);
        assert_eq!(store_game(&row).category, Category::Game);
        let ue = EpicRow { unreal: true, kind: "app".into(), ..row.clone() };
        let g = store_game(&ue);
        assert_eq!((g.category, g.tag.as_deref()), (Category::Tool, Some(hearth_core::library::TAG_UNREAL)));
        let fab = EpicRow { categories: Some(r#"["asset-format/game-engine/unity","asset-format/game-engine"]"#.into()), ..row.clone() };
        assert_eq!(store_game(&fab).tag.as_deref(), Some(hearth_core::library::TAG_FAB));
        let app = EpicRow { kind: "app".into(), ..row.clone() };
        assert_eq!(store_game(&app).category, Category::App);
        assert_eq!(slots.len(), 4);
        assert!(slots.contains(&("Sugar".into(), ArtSlot::Capsule, "https://t".into())));
        assert!(slots.contains(&("Sugar".into(), ArtSlot::Header, "https://w".into())));
        assert!(!slots.iter().any(|s| s.1 == ArtSlot::Logo));
    }
}
