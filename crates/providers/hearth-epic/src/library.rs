//! The owned library: library items, Windows assets, catalog details.
//!
//! Endpoints and filters follow Legendary (`api/egs.py`
//! `get_library_items`, `get_game_assets`, `get_game_info`; `core.py`
//! `get_game_and_dlc_list`, `get_non_asset_library_items`):
//! - Unreal Engine content is kept (Legendary skips `namespace == "ue"`)
//!   but flagged ([`is_unreal`]): the user wants it tagged and hidden by
//!   default, not removed (2026-12-12);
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
const MANIFESTS: &str = "https://launcher-public-service-prod06.ol.epicgames.com/launcher/api/public/assets/v2/platform/Windows/namespace";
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
    /// Unreal Engine content (plugin, Blueprint, sample project, engine).
    pub unreal: bool,
    /// Catalog category paths, as Epic sends them.
    pub categories: Vec<String>,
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
        .filter(|i| i.sandbox_type.as_deref() != Some("PRIVATE"))
        .filter(|i| i.app_name.as_deref().is_some_and(|a| !a.is_empty() && a != "1"))
        .filter(|i| seen.insert(i.app_name.clone()))
        .cloned()
        .collect()
}

/// Epic's marker for Unreal Engine content: a category under
/// `asset-format/game-engine/unreal-engine`, a release made for an engine
/// version (`compatibleApps: ["UE_5.4"]`), the engine namespace `ue`, or
/// Epic's `engines` category (Unreal-based editors: "UT Editor" has
/// `engines/ue4`, "ARK ModKit (UE4)" has `engines`).
/// Seen live 2026-12-12 on plugins and sample projects (namespace
/// `89efe5924d3d467c839449ab6ab52e7f`).
pub fn is_unreal(namespace: &str, catalog: &Value) -> bool {
    let paths: Vec<&str> =
        catalog.get("categories").and_then(Value::as_array).map(|a| a.iter().filter_map(|c| c.get("path").and_then(Value::as_str)).collect()).unwrap_or_default();
    let category = unreal_category(&paths);
    let for_engine = catalog.get("releaseInfo").and_then(Value::as_array).is_some_and(|r| {
        r.iter()
            .filter_map(|x| x.get("compatibleApps").and_then(Value::as_array))
            .flatten()
            .filter_map(Value::as_str)
            .any(|a| a.starts_with("UE_"))
    });
    namespace == "ue" || category || for_engine
}

/// The category part of [`is_unreal`] (also used on cached categories).
pub fn unreal_category<S: AsRef<str>>(paths: &[S]) -> bool {
    paths.iter().map(AsRef::as_ref).any(|p| p.starts_with("asset-format/game-engine/unreal-engine") || p == "engines" || p.starts_with("engines/"))
}

/// A Fab asset: every Fab item seen live (2026-12-12) has `asset-format`
/// and `type/format-item` categories (Unity packs, FBX models, "additional
/// files"; titles end in "Format Audience"); games never do.
pub fn is_engine_asset(categories: &[String]) -> bool {
    categories.iter().any(|c| c == "asset-format" || c.starts_with("asset-format/") || c == "type/format-item")
}

/// Reads one catalog item (the value under its id in the bulk answer).
pub fn game_from_catalog(item: &LibraryItem, catalog: &Value, asset: Option<&Asset>) -> EpicGame {
    let attr = |k: &str| catalog.pointer(&format!("/customAttributes/{k}/value")).and_then(Value::as_str).map(str::to_ascii_lowercase);
    let categories: Vec<&str> =
        catalog.get("categories").and_then(Value::as_array).map(|a| a.iter().filter_map(|c| c.get("path").and_then(Value::as_str)).collect()).unwrap_or_default();
    let unreal = is_unreal(&item.namespace, catalog);
    let kind = if catalog.get("mainGameItem").is_some_and(|v| !v.is_null()) {
        Kind::Dlc
    } else if categories.contains(&"mods") {
        Kind::Mod
    } else if unreal || (categories.contains(&"applications") && !categories.contains(&"games")) {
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
        unreal,
        categories: categories.iter().map(|c| (*c).to_owned()).collect(),
    }
}

/// Epic lists one app name per engine version of the same item ("Action
/// RPG" 4.20 … 4.27); Hearth shows one entry per catalog item. Picks the
/// entry to keep: one with a Windows build, then the newest-looking name
/// (numbers compared as numbers), so the choice is stable between syncs.
pub fn pick_entry<'a>(names: &[(&'a str, bool)]) -> Option<&'a str> {
    names.iter().max_by(|a, b| a.1.cmp(&b.1).then_with(|| natural(a.0, b.0))).map(|x| x.0)
}

fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |s: &str| -> Vec<(String, u64)> {
        let mut out = Vec::new();
        let mut cur = String::new();
        let mut digits = false;
        for ch in s.chars() {
            if ch.is_ascii_digit() != digits && !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            digits = ch.is_ascii_digit();
            cur.push(ch);
        }
        if !cur.is_empty() {
            out.push(cur);
        }
        out.into_iter().map(|p| { let n = p.parse().unwrap_or(0); (p, n) }).collect()
    };
    let (pa, pb) = (parts(a), parts(b));
    for (x, y) in pa.iter().zip(pb.iter()) {
        let o = if x.0.chars().all(|c| c.is_ascii_digit()) && y.0.chars().all(|c| c.is_ascii_digit()) { x.1.cmp(&y.1) } else { x.0.cmp(&y.0) };
        if o != std::cmp::Ordering::Equal {
            return o;
        }
    }
    pa.len().cmp(&pb.len())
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

/// A build's manifest as downloaded, read, with where its chunks are.
#[derive(Debug, Clone)]
pub struct Build {
    pub manifest: crate::manifest::Manifest,
    pub raw: Vec<u8>,
    pub base_urls: Vec<String>,
}

impl Client {
    /// The current Windows build's manifest (Legendary `get_cdn_manifest`):
    /// tries each manifest URL, checks the file's SHA-1 against Epic's.
    pub async fn build(&self, s: &Session, namespace: &str, catalog_item_id: &str, app_name: &str) -> Result<Build> {
        let url = format!("{MANIFESTS}/{namespace}/catalogItem/{catalog_item_id}/app/{app_name}/label/Live");
        let r = self.http().get(url).bearer_auth(s.access_token.expose()).send().await?;
        let status = r.status().as_u16();
        let answer: Value = decode(status, &r.bytes().await?)?;
        let loc = crate::manifest::locations(&answer).map_err(|e| EpicError::Parse(e.to_string()))?;
        let mut last = String::from("no manifest address");
        for u in &loc.manifest_urls {
            // The manifest CDN is not Epic's account service: no token.
            match self.http().get(u).send().await {
                Ok(r) if r.status().is_success() => {
                    let raw = r.bytes().await?.to_vec();
                    let got: String = crate::manifest::sha1_of(&raw).iter().map(|b| format!("{b:02x}")).collect();
                    if !loc.hash.is_empty() && got != loc.hash {
                        last = "the manifest's SHA-1 does not match Epic's".into();
                        continue;
                    }
                    let manifest = crate::manifest::parse(&raw).map_err(|e| EpicError::Parse(e.to_string()))?;
                    return Ok(Build { manifest, raw, base_urls: loc.base_urls });
                }
                Ok(r) => last = format!("HTTP {}", r.status().as_u16()),
                Err(e) => last = e.to_string(),
            }
        }
        Err(EpicError::Parse(format!("could not download the game's manifest: {last}")))
    }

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
        assert_eq!(owned.iter().map(|i| i.app_name.as_deref().unwrap()).collect::<Vec<_>>(), ["Fortnite", "UnrealThing"]);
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
    fn unreal_content_is_recognised_and_listed_once() {
        // Shapes seen live (Blockout Tools Plugin, Action RPG).
        let plugin = json!({"title": "Blockout Tools Plugin", "categories": [{"path": "plugins/engine"}, {"path": "plugins"}, {"path": "asset-format/game-engine"}, {"path": "asset-format/game-engine/unreal-engine"}],
            "releaseInfo": [{"appId": "BlockoutToolsPlugin_4.22", "compatibleApps": ["UE_4.22"]}]});
        let g = game_from_catalog(&item("BlockoutToolsPlugin_4.22", "89efe5924d3d467c839449ab6ab52e7f"), &plugin, None);
        assert!(g.unreal);
        assert_eq!(g.kind, Kind::App);
        let only_release = json!({"title": "Sample", "categories": [{"path": "projects"}], "releaseInfo": [{"compatibleApps": ["UE_5.1"]}]});
        assert!(is_unreal("x", &only_release));
        assert!(is_unreal("ue", &json!({})));
        assert!(is_unreal("ut", &json!({"categories": [{"path": "engines"}, {"path": "engines/ue4"}, {"path": "applications"}]})));
        let unity = json!({"title": "FARM ANIMALS PACK Format Audience", "categories": [{"path": "asset-format/game-engine/unity"}, {"path": "asset-format/game-engine"}]});
        assert!(!is_unreal("89efe5924d3d467c839449ab6ab52e7f", &unity));
        assert!(is_engine_asset(&game_from_catalog(&item("Farm", "n"), &unity, None).categories));
        assert!(!is_engine_asset(&["games".to_owned(), "applications".to_owned()]));
        assert!(is_engine_asset(&["asset-format/3d-exchange/fbx".to_owned()]));
        assert!(is_engine_asset(&["type/format-item".to_owned()]));
        let game = json!({"title": "A game", "categories": [{"path": "games"}], "releaseInfo": [{"appId": "Game", "compatibleApps": []}]});
        assert!(!is_unreal("ns", &game));
        assert_eq!(game_from_catalog(&item("Game", "ns"), &game, None).kind, Kind::Game);

        let names = [("ActionRPG_4.20", false), ("ActionRPG_4.27", false), ("ActionRPG_4.9", false)];
        assert_eq!(pick_entry(&names), Some("ActionRPG_4.27"));
        assert_eq!(pick_entry(&[("Blockout_5.10", false), ("Blockout_5.9", false)]), Some("Blockout_5.10"));
        assert_eq!(pick_entry(&[("GameZ", false), ("GameA", true)]), Some("GameA"));
        assert_eq!(pick_entry(&[]), None);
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
