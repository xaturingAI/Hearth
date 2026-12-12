//! The owned library: library items, Windows assets, catalog details.
//!
//! Endpoints and filters follow Legendary (`api/egs.py`
//! `get_library_items`, `get_game_assets`, `get_game_info`; `core.py`
//! `get_game_and_dlc_list`, `get_non_asset_library_items`):
//! - Unreal Engine marketplace items (`namespace == "ue"`) are skipped;
//! - items without an `appName`, the broken app name `"1"`, and
//!   `sandboxType == "PRIVATE"` items are skipped;
//! - catalog items with `mainGameItem` are DLC, and items in the `mods`
//!   category are mods: neither is a library entry of its own.

use crate::{Client, EpicError, Result, Session, decode};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

const LIBRARY: &str = "https://library-service.live.use1a.on.epicgames.com/library/api/public/items";
const ASSETS: &str = "https://launcher-public-service-prod06.ol.epicgames.com/launcher/api/public/assets/Windows";
const CATALOG: &str = "https://catalog-public-service-prod06.ol.epicgames.com/catalog/api/shared/namespace";

/// One record of the library service.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryItem {
    #[serde(default)]
    pub app_name: Option<String>,
    #[serde(default)]
    pub namespace: String,
    #[serde(default)]
    pub catalog_item_id: String,
    #[serde(default)]
    pub sandbox_type: Option<String>,
}

/// One installable build (Windows, label Live).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Asset {
    pub app_name: String,
    #[serde(default)]
    pub namespace: String,
    #[serde(default)]
    pub catalog_item_id: String,
    #[serde(default)]
    pub build_version: String,
}

/// A game (or app) the account owns, with what Hearth needs from the
/// catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpicGame {
    pub app_name: String,
    pub namespace: String,
    pub catalog_item_id: String,
    pub title: String,
    pub kind: Kind,
    /// Has a Windows build Epic will hand out (installable).
    pub windows_build: Option<String>,
    /// `customAttributes.OwnershipToken == "true"`: the game wants an
    /// ownership token file at launch (Legendary `requires_ot`).
    pub requires_ot: bool,
    /// `customAttributes.CanRunOffline` (Legendary defaults it to true).
    pub can_run_offline: bool,
    pub art: Art,
    pub developer: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Game,
    App,
    Dlc,
    Mod,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Game => "game",
            Kind::App => "app",
            Kind::Dlc => "dlc",
            Kind::Mod => "mod",
        }
    }
    pub fn parse(s: &str) -> Kind {
        match s {
            "app" => Kind::App,
            "dlc" => Kind::Dlc,
            "mod" => Kind::Mod,
            _ => Kind::Game,
        }
    }
    /// Shown as its own library entry.
    pub fn listed(self) -> bool {
        matches!(self, Kind::Game | Kind::App)
    }
}

/// Art URLs from the catalog's `keyImages`.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, Deserialize)]
pub struct Art {
    /// Portrait box art (grid capsule).
    pub tall: Option<String>,
    /// Landscape box art (game page backdrop and header).
    pub wide: Option<String>,
    pub logo: Option<String>,
    /// Small picture for list rows.
    pub thumb: Option<String>,
}

#[derive(Deserialize)]
struct Page {
    records: Vec<LibraryItem>,
    #[serde(rename = "responseMetadata", default)]
    meta: PageMeta,
}

#[derive(Deserialize, Default)]
struct PageMeta {
    #[serde(rename = "nextCursor", default)]
    next_cursor: Option<String>,
}

/// The items worth a library entry: one per app name, in order.
pub fn owned_items(items: &[LibraryItem]) -> Vec<LibraryItem> {
    let mut seen = std::collections::HashSet::new();
    items
        .iter()
        .filter(|i| i.namespace != "ue")
        .filter(|i| i.sandbox_type.as_deref() != Some("PRIVATE"))
        .filter(|i| i.app_name.as_deref().is_some_and(|a| !a.is_empty() && a != "1"))
        .filter(|i| seen.insert(i.app_name.clone()))
        .cloned()
        .collect()
}

/// Reads one catalog item (the value under its id in the bulk answer).
pub fn game_from_catalog(item: &LibraryItem, catalog: &Value, asset: Option<&Asset>) -> EpicGame {
    let attr = |k: &str| catalog.pointer(&format!("/customAttributes/{k}/value")).and_then(Value::as_str).map(str::to_ascii_lowercase);
    let categories: Vec<&str> =
        catalog.get("categories").and_then(Value::as_array).map(|a| a.iter().filter_map(|c| c.get("path").and_then(Value::as_str)).collect()).unwrap_or_default();
    let kind = if catalog.get("mainGameItem").is_some_and(|v| !v.is_null()) {
        Kind::Dlc
    } else if categories.contains(&"mods") {
        Kind::Mod
    } else if categories.contains(&"applications") && !categories.contains(&"games") {
        Kind::App
    } else {
        Kind::Game
    };
    let title = catalog.get("title").and_then(Value::as_str).filter(|t| !t.trim().is_empty()).map(str::to_owned);
    EpicGame {
        app_name: item.app_name.clone().unwrap_or_default(),
        namespace: item.namespace.clone(),
        catalog_item_id: item.catalog_item_id.clone(),
        title: title.unwrap_or_else(|| item.app_name.clone().unwrap_or_default()),
        kind,
        windows_build: asset.map(|a| a.build_version.clone()),
        requires_ot: attr("OwnershipToken").as_deref() == Some("true"),
        can_run_offline: attr("CanRunOffline").as_deref() != Some("false"),
        art: art(catalog),
        developer: catalog.get("developer").and_then(Value::as_str).map(str::to_owned),
    }
}

/// Picks box art by Epic's image type names, falling back to the shape.
pub fn art(catalog: &Value) -> Art {
    let imgs: Vec<(&str, &str, u64, u64)> = catalog
        .get("keyImages")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|i| {
                    Some((
                        i.get("type").and_then(Value::as_str).unwrap_or(""),
                        i.get("url").and_then(Value::as_str).filter(|u| u.starts_with("https://"))?,
                        i.get("width").and_then(Value::as_u64).unwrap_or(0),
                        i.get("height").and_then(Value::as_u64).unwrap_or(0),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let by_type = |types: &[&str]| types.iter().find_map(|t| imgs.iter().find(|i| i.0 == *t)).map(|i| i.1.to_owned());
    let by_shape = |tall: bool| {
        imgs.iter().filter(|i| i.2 > 0 && i.3 > 0 && (i.3 > i.2) == tall && i.0 != "DieselGameBoxLogo").max_by_key(|i| i.2 * i.3).map(|i| i.1.to_owned())
    };
    Art {
        tall: by_type(&["DieselGameBoxTall", "OfferImageTall", "DieselStoreFrontTall", "Thumbnail"]).or_else(|| by_shape(true)),
        wide: by_type(&["DieselGameBox", "OfferImageWide", "DieselStoreFrontWide", "featuredMedia"]).or_else(|| by_shape(false)),
        logo: by_type(&["DieselGameBoxLogo"]),
        thumb: by_type(&["Thumbnail", "DieselGameBoxTall"]),
    }
}

impl Client {
    /// Every library record (all pages).
    pub async fn library_items(&self, s: &Session) -> Result<Vec<LibraryItem>> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..200 {
            let mut q = vec![("includeMetadata", "true".to_owned())];
            if let Some(c) = &cursor {
                q.push(("cursor", c.clone()));
            }
            let r = self.http().get(LIBRARY).bearer_auth(s.access_token.expose()).query(&q).send().await?;
            let status = r.status().as_u16();
            let page: Page = decode(status, &r.bytes().await?)?;
            out.extend(page.records);
            match page.meta.next_cursor.filter(|c| !c.is_empty() && Some(c) != cursor.as_ref()) {
                Some(c) => cursor = Some(c),
                None => return Ok(out),
            }
        }
        Err(EpicError::Parse("the library never ended (over 200 pages)".into()))
    }

    /// Windows builds the account can install, by app name.
    pub async fn windows_assets(&self, s: &Session) -> Result<BTreeMap<String, Asset>> {
        let r = self.http().get(ASSETS).bearer_auth(s.access_token.expose()).query(&[("label", "Live")]).send().await?;
        let status = r.status().as_u16();
        let list: Vec<Asset> = decode(status, &r.bytes().await?)?;
        Ok(list.into_iter().map(|a| (a.app_name.clone(), a)).collect())
    }

    /// The catalog item (title, art, attributes); `None` if Epic has none.
    pub async fn catalog_item(&self, s: &Session, namespace: &str, id: &str, country: &str, locale: &str) -> Result<Option<Value>> {
        let url = format!("{CATALOG}/{namespace}/bulk/items");
        let r = self
            .http()
            .get(url)
            .bearer_auth(s.access_token.expose())
            .query(&[("id", id), ("includeDLCDetails", "true"), ("includeMainGameDetails", "true"), ("country", country), ("locale", locale)])
            .send()
            .await?;
        let status = r.status().as_u16();
        let mut all: BTreeMap<String, Value> = decode(status, &r.bytes().await?)?;
        Ok(all.remove(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn item(app: &str, ns: &str) -> LibraryItem {
        LibraryItem { app_name: Some(app.into()), namespace: ns.into(), catalog_item_id: format!("cat-{app}"), sandbox_type: Some("PUBLIC".into()) }
    }

    #[test]
    fn library_pages_parse_and_filter() {
        let page: Page = serde_json::from_value(json!({
            "responseMetadata": {"nextCursor": "abc", "stateToken": "x"},
            "records": [
                {"namespace": "fn", "catalogItemId": "c1", "appName": "Fortnite", "productId": "p", "sandboxName": "Live", "sandboxType": "PUBLIC", "recordType": "APPLICATION", "acquisitionDate": "2020-01-01T00:00:00.000Z"},
                {"namespace": "ue", "catalogItemId": "c2", "appName": "UnrealThing", "sandboxType": "PUBLIC"},
                {"namespace": "priv", "catalogItemId": "c3", "appName": "Secret", "sandboxType": "PRIVATE"},
                {"namespace": "x", "catalogItemId": "c4", "sandboxType": "PUBLIC"},
                {"namespace": "y", "catalogItemId": "c5", "appName": "1", "sandboxType": "PUBLIC"},
                {"namespace": "fn", "catalogItemId": "c1", "appName": "Fortnite", "sandboxType": "PUBLIC"}
            ]
        }))
        .unwrap();
        assert_eq!(page.meta.next_cursor.as_deref(), Some("abc"));
        let owned = owned_items(&page.records);
        assert_eq!(owned.iter().map(|i| i.app_name.as_deref().unwrap()).collect::<Vec<_>>(), ["Fortnite"]);
        let last: Page = serde_json::from_value(json!({"records": [], "responseMetadata": {}})).unwrap();
        assert!(last.meta.next_cursor.is_none());
    }

    #[test]
    fn catalog_items_become_games() {
        let cat = json!({
            "id": "cat-Sugar", "title": "Sugar Rush", "developer": "Studio",
            "categories": [{"path": "games"}, {"path": "games/edition/base"}, {"path": "applications"}],
            "customAttributes": {"CanRunOffline": {"type": "STRING", "value": "false"}, "OwnershipToken": {"type": "STRING", "value": "True"}},
            "keyImages": [
                {"type": "DieselGameBoxLogo", "url": "https://cdn1.epicgames.com/logo.png", "width": 400, "height": 200},
                {"type": "DieselGameBox", "url": "https://cdn1.epicgames.com/wide.jpg", "width": 2560, "height": 1440},
                {"type": "DieselGameBoxTall", "url": "https://cdn1.epicgames.com/tall.jpg", "width": 1200, "height": 1600},
                {"type": "Thumbnail", "url": "https://cdn1.epicgames.com/thumb.jpg", "width": 400, "height": 400}
            ]
        });
        let asset = Asset { app_name: "Sugar".into(), namespace: "ns".into(), catalog_item_id: "cat-Sugar".into(), build_version: "1.2.3-Win".into() };
        let g = game_from_catalog(&item("Sugar", "ns"), &cat, Some(&asset));
        assert_eq!(g.title, "Sugar Rush");
        assert_eq!(g.kind, Kind::Game);
        assert!(g.requires_ot);
        assert!(!g.can_run_offline);
        assert_eq!(g.windows_build.as_deref(), Some("1.2.3-Win"));
        assert_eq!(g.art.tall.as_deref(), Some("https://cdn1.epicgames.com/tall.jpg"));
        assert_eq!(g.art.wide.as_deref(), Some("https://cdn1.epicgames.com/wide.jpg"));
        assert_eq!(g.art.logo.as_deref(), Some("https://cdn1.epicgames.com/logo.png"));
        assert_eq!(g.art.thumb.as_deref(), Some("https://cdn1.epicgames.com/thumb.jpg"));

        let dlc = game_from_catalog(&item("SugarDLC", "ns"), &json!({"title": "Extra", "mainGameItem": {"id": "cat-Sugar"}}), None);
        assert_eq!(dlc.kind, Kind::Dlc);
        assert!(!dlc.kind.listed());
        let m = game_from_catalog(&item("Mod1", "ns"), &json!({"title": "A mod", "categories": [{"path": "mods"}]}), None);
        assert_eq!(m.kind, Kind::Mod);
        let app = game_from_catalog(&item("Tool", "ns"), &json!({"title": "Tool", "categories": [{"path": "applications"}]}), None);
        assert_eq!(app.kind, Kind::App);
        // No catalog title or art: the app name, defaults, no art.
        let bare = game_from_catalog(&item("Bare", "ns"), &json!({}), None);
        assert_eq!(bare.title, "Bare");
        assert!(bare.can_run_offline && !bare.requires_ot);
        assert_eq!(bare.art, Art::default());
    }

    #[test]
    fn art_falls_back_to_shapes_and_skips_bad_urls() {
        let cat = json!({"keyImages": [
            {"type": "Screenshot", "url": "https://x/land.jpg", "width": 1920, "height": 1080},
            {"type": "Other", "url": "https://x/port.jpg", "width": 600, "height": 900},
            {"type": "DieselGameBoxTall", "url": "http://insecure/tall.jpg", "width": 600, "height": 900}
        ]});
        let a = art(&cat);
        assert_eq!(a.tall.as_deref(), Some("https://x/port.jpg"));
        assert_eq!(a.wide.as_deref(), Some("https://x/land.jpg"));
        assert_eq!(a.logo, None);
    }

    #[test]
    fn assets_parse() {
        let list: Vec<Asset> = serde_json::from_value(json!([
            {"appName": "Sugar", "labelName": "Live-Windows", "buildVersion": "1.2.3", "catalogItemId": "c", "namespace": "n", "assetId": "Sugar", "metadata": {}}
        ]))
        .unwrap();
        assert_eq!(list[0].build_version, "1.2.3");
    }
}
