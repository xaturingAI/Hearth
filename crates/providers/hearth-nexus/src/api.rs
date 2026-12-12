//! Requests to Nexus Mods: GraphQL v2 (search, files, collections; no login
//! needed) and API v1 (key check, download links; needs the user's key).

use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

const GRAPHQL: &str = "https://api.nexusmods.com/v2/graphql";
/// API host (node-nexus-api `parameters.ts`: BASE_URL, API_URL = BASE_URL/v1).
const BASE: &str = "https://api.nexusmods.com";
const V1: &str = "https://api.nexusmods.com/v1";

#[derive(Debug, thiserror::Error)]
pub enum NexusError {
    #[error("Nexus Mods: {0}")]
    Http(String),
    #[error("Nexus Mods: {0}")]
    Api(String),
    #[error("sign in to Nexus Mods first (API key)")]
    NoKey,
    #[error("Nexus Mods refused the API key (401); sign in again")]
    BadKey,
    #[error("Nexus Mods request limit reached; try again in an hour")]
    RateLimited,
    #[error("{0}")]
    Io(String),
}

/// The signed-in account (`/v1/users/validate`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Account {
    pub user_id: u64,
    pub name: String,
    pub is_premium: bool,
    #[serde(default)]
    pub is_supporter: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Game {
    pub id: u64,
    pub name: String,
    pub domain_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModInfo {
    pub mod_id: u64,
    pub name: String,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub endorsements: u64,
    #[serde(default)]
    pub downloads: u64,
    #[serde(default)]
    pub picture_url: Option<String>,
}

impl ModInfo {
    /// A mod known only by its id (e.g. from a link); the files page
    /// loads the rest.
    pub fn by_id(mod_id: u64, name: &str) -> ModInfo {
        ModInfo { mod_id, name: name.to_owned(), summary: None, version: None, author: None, endorsements: 0, downloads: 0, picture_url: None }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileInfo {
    pub file_id: u64,
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
    /// MAIN, UPDATE, OPTIONAL, OLD_VERSION, MISCELLANEOUS, ARCHIVED, ...
    #[serde(default)]
    pub category: Option<String>,
    /// KiB as Nexus reports it for modFiles.
    #[serde(default)]
    pub size: u64,
    /// Archive file name.
    #[serde(default)]
    pub uri: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CollectionSummary {
    pub slug: String,
    pub name: String,
}

/// One file of a collection revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionFile {
    pub mod_id: u64,
    pub file_id: u64,
    pub mod_name: String,
    pub file_name: String,
    pub archive: String,
    pub optional: bool,
    pub game: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collection {
    pub slug: String,
    pub revision: u64,
    pub files: Vec<CollectionFile>,
    /// Path of the collection archive's download-link endpoint
    /// (`downloadLink`, e.g. `/v2/collections/335/revisions/467/download_link`).
    pub download_link: Option<String>,
}

/// Requests left, from the `x-rl-*-remaining` headers (node-nexus-api).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Quota {
    pub hourly: Option<u64>,
    pub daily: Option<u64>,
}

pub struct Client {
    http: reqwest::Client,
    version: String,
    key: Option<String>,
}

impl Client {
    /// `version` = Hearth's version (sent as Application-Version).
    pub fn new(version: &str, api_key: Option<String>) -> Result<Client, NexusError> {
        let http = reqwest::Client::builder()
            .user_agent(format!("Hearth/{version} ({}; {}) game launcher", std::env::consts::OS, std::env::consts::ARCH))
            .build()
            .map_err(|e| NexusError::Http(e.to_string()))?;
        Ok(Client { http, version: version.to_owned(), key: api_key.filter(|k| !k.trim().is_empty()) })
    }

    fn req(&self, b: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        let b = b.header("Application-Name", "Hearth").header("Application-Version", &self.version);
        match &self.key {
            Some(k) => b.header("APIKEY", k),
            None => b,
        }
    }

    async fn graphql(&self, query: &str, vars: Value) -> Result<Value, NexusError> {
        let r = self.req(self.http.post(GRAPHQL)).json(&json!({ "query": query, "variables": vars })).send().await.map_err(http)?;
        let status = r.status();
        if status.as_u16() == 429 {
            return Err(NexusError::RateLimited);
        }
        let v: Value = r.json().await.map_err(http)?;
        if let Some(e) = v.get("errors").and_then(|e| e.get(0)) {
            return Err(NexusError::Api(e["message"].as_str().unwrap_or("error").to_owned()));
        }
        if !status.is_success() {
            return Err(NexusError::Api(format!("HTTP {status}")));
        }
        Ok(v["data"].clone())
    }

    async fn v1(&self, path: &str) -> Result<(Value, Quota), NexusError> {
        self.get_keyed(&format!("{V1}{path}")).await
    }

    /// GET on api.nexusmods.com with the key (never anywhere else).
    async fn get_keyed(&self, url: &str) -> Result<(Value, Quota), NexusError> {
        if self.key.is_none() {
            return Err(NexusError::NoKey);
        }
        if !url.starts_with(&format!("{BASE}/")) {
            return Err(NexusError::Api("refusing to send the API key outside api.nexusmods.com".into()));
        }
        let r = self.req(self.http.get(url)).send().await.map_err(http)?;
        let h = |n: &str| r.headers().get(n).and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
        let quota = Quota { hourly: h("x-rl-hourly-remaining"), daily: h("x-rl-daily-remaining") };
        match r.status().as_u16() {
            401 => return Err(NexusError::BadKey),
            429 => return Err(NexusError::RateLimited),
            s if !(200..300).contains(&s) => {
                let body: Value = r.json().await.unwrap_or(Value::Null);
                return Err(NexusError::Api(body["message"].as_str().map(str::to_owned).unwrap_or_else(|| format!("HTTP {s}"))));
            }
            _ => {}
        }
        Ok((r.json().await.map_err(http)?, quota))
    }

    /// Checks the key and returns the account.
    pub async fn validate(&self) -> Result<Account, NexusError> {
        let (v, _) = self.v1("/users/validate.json").await?;
        serde_json::from_value(v).map_err(|e| NexusError::Api(e.to_string()))
    }

    /// Nexus' game for a library title (exact name match first).
    pub async fn find_game(&self, title: &str) -> Result<Option<Game>, NexusError> {
        let q = "query($n: String!) { games(filter: {name: [{value: $n, op: MATCHES}]}, count: 5) { nodes { id name domainName } } }";
        let d = self.graphql(q, json!({ "n": title })).await?;
        let games: Vec<Game> = serde_json::from_value(d["games"]["nodes"].clone()).unwrap_or_default();
        let norm = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
        Ok(games.iter().find(|g| norm(&g.name) == norm(title)).or(games.first()).cloned())
    }

    pub async fn game_by_domain(&self, domain: &str) -> Result<Option<Game>, NexusError> {
        let d = self.graphql("query($d: String!) { game(domainName: $d) { id name domainName } }", json!({ "d": domain })).await?;
        Ok(serde_json::from_value(d["game"].clone()).ok())
    }

    /// Mods of a game, most endorsed first; `search` filters by name.
    pub async fn search_mods(&self, domain: &str, search: Option<&str>, offset: u64, count: u64) -> Result<(Vec<ModInfo>, u64), NexusError> {
        let mut filter = json!({ "gameDomainName": [{ "value": domain, "op": "EQUALS" }] });
        if let Some(s) = search.map(str::trim).filter(|s| !s.is_empty()) {
            filter["name"] = json!([{ "value": s, "op": "WILDCARD" }]);
        }
        let q = "query($f: ModsFilter, $o: Int, $c: Int) { mods(filter: $f, sort: [{endorsements: {direction: DESC}}], offset: $o, count: $c) { totalCount nodes { modId name summary version author endorsements downloads pictureUrl } } }";
        let d = self.graphql(q, json!({ "f": filter, "o": offset, "c": count })).await?;
        let mods = serde_json::from_value(d["mods"]["nodes"].clone()).unwrap_or_default();
        Ok((mods, d["mods"]["totalCount"].as_u64().unwrap_or(0)))
    }

    /// Files of a mod, newest first, main files first.
    pub async fn mod_files(&self, game_id: u64, mod_id: u64) -> Result<Vec<FileInfo>, NexusError> {
        let q = "query($m: ID!, $g: ID!) { modFiles(modId: $m, gameId: $g) { fileId name version category size uri } }";
        let d = self.graphql(q, json!({ "m": mod_id, "g": game_id })).await?;
        let mut files: Vec<FileInfo> = serde_json::from_value(d["modFiles"].clone()).unwrap_or_default();
        let rank = |c: &Option<String>| match c.as_deref() {
            Some("MAIN") => 0,
            Some("UPDATE") => 1,
            Some("OPTIONAL") => 2,
            Some("MISCELLANEOUS") => 3,
            Some("OLD_VERSION") => 4,
            _ => 5,
        };
        files.sort_by_key(|f| (rank(&f.category), std::cmp::Reverse(f.file_id)));
        Ok(files)
    }

    pub async fn search_collections(&self, domain: &str, count: u64) -> Result<Vec<CollectionSummary>, NexusError> {
        let q = "query($d: String!, $c: Int) { collectionsV2(filter: {gameDomain: [{value: $d, op: EQUALS}]}, count: $c) { nodes { slug name } } }";
        let d = self.graphql(q, json!({ "d": domain, "c": count })).await?;
        Ok(serde_json::from_value(d["collectionsV2"]["nodes"].clone()).unwrap_or_default())
    }

    /// The files of a collection revision (latest when `revision` is None).
    pub async fn collection(&self, domain: &str, slug: &str, revision: Option<u64>) -> Result<Collection, NexusError> {
        let q = "query($s: String!, $d: String, $r: Int) { collectionRevision(slug: $s, domainName: $d, revision: $r) { revisionNumber downloadLink modFiles { optional file { modId fileId name uri game { domainName } mod { name } } } } }";
        let d = self.graphql(q, json!({ "s": slug, "d": domain, "r": revision })).await?;
        let r = &d["collectionRevision"];
        if r.is_null() {
            return Err(NexusError::Api(format!("collection {slug} not found")));
        }
        let files = parse_collection_files(&r["modFiles"]);
        Ok(Collection {
            slug: slug.to_owned(),
            revision: r["revisionNumber"].as_u64().unwrap_or(0),
            files,
            download_link: r["downloadLink"].as_str().map(str::to_owned),
        })
    }

    /// Download URLs for a file. Free accounts need `key`/`expires` from an
    /// nxm link (the website's "Mod Manager Download" button).
    /// A mod's name (v1 `/games/{domain}/mods/{id}.json`).
    pub async fn mod_name(&self, domain: &str, mod_id: u64) -> Result<String, NexusError> {
        let (v, _) = self.v1(&format!("/games/{domain}/mods/{mod_id}.json")).await?;
        v["name"].as_str().map(str::to_owned).filter(|n| !n.trim().is_empty()).ok_or_else(|| NexusError::Api(format!("mod {mod_id} has no name")))
    }

    pub async fn download_links(&self, domain: &str, mod_id: u64, file_id: u64, key: Option<&str>, expires: Option<u64>) -> Result<(Vec<String>, Quota), NexusError> {
        let mut path = format!("/games/{domain}/mods/{mod_id}/files/{file_id}/download_link.json");
        if let (Some(k), Some(e)) = (key, expires) {
            path.push_str(&format!("?key={}&expires={e}", url_encode(k)));
        }
        let (v, q) = self.v1(&path).await?;
        let links = v.as_array().map(|a| a.iter().filter_map(|x| x["URI"].as_str().map(str::to_owned)).collect()).unwrap_or_default();
        Ok((links, q))
    }

    /// Download URLs of a collection archive (it holds `collection.json`
    /// with the curator's installer choices and plugin order). The path
    /// comes from [`Collection::download_link`]; node-nexus-api
    /// `getCollectionDownloadLink` GETs it on the API host and reads
    /// `download_links` (or `download_link`) of `{URI, ...}`.
    pub async fn collection_archive_links(&self, download_link: &str) -> Result<Vec<String>, NexusError> {
        if !download_link.starts_with("/v2/collections/") || download_link.contains("..") {
            return Err(NexusError::Api(format!("unexpected collection link {download_link}")));
        }
        let (v, _) = self.get_keyed(&format!("{BASE}{download_link}")).await?;
        let list = v.get("download_links").and_then(|l| l.as_array()).cloned().or_else(|| v.get("download_link").map(|l| vec![l.clone()])).unwrap_or_default();
        Ok(list.iter().filter_map(|x| x["URI"].as_str().map(str::to_owned)).collect())
    }

    /// Downloads `url` to `to` via `<to>.part`, calling `progress(done, total)`.
    pub async fn download(&self, url: &str, to: &Path, progress: &mut (dyn FnMut(u64, Option<u64>) + Send)) -> Result<(), NexusError> {
        use tokio::io::AsyncWriteExt;
        let mut r = self.http.get(url).send().await.and_then(|r| r.error_for_status()).map_err(http)?;
        let total = r.content_length();
        let part = to.with_extension("part");
        let mut f = tokio::fs::File::create(&part).await.map_err(|e| NexusError::Io(e.to_string()))?;
        let mut done = 0;
        while let Some(chunk) = r.chunk().await.map_err(http)? {
            f.write_all(&chunk).await.map_err(|e| NexusError::Io(e.to_string()))?;
            done += chunk.len() as u64;
            progress(done, total);
        }
        f.flush().await.map_err(|e| NexusError::Io(e.to_string()))?;
        if let Some(t) = total
            && t != done
        {
            return Err(NexusError::Http(format!("download ended at {done} of {t} bytes")));
        }
        tokio::fs::rename(&part, to).await.map_err(|e| NexusError::Io(e.to_string()))
    }
}

fn http(e: reqwest::Error) -> NexusError {
    // Never print URLs with keys: reqwest errors carry the URL.
    NexusError::Http(e.without_url().to_string())
}

fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

fn parse_collection_files(v: &Value) -> Vec<CollectionFile> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|m| {
                    let f = &m["file"];
                    Some(CollectionFile {
                        mod_id: f["modId"].as_u64()?,
                        file_id: f["fileId"].as_u64()?,
                        mod_name: f["mod"]["name"].as_str().unwrap_or("").to_owned(),
                        file_name: f["name"].as_str().unwrap_or("").to_owned(),
                        archive: f["uri"].as_str().unwrap_or("").to_owned(),
                        optional: m["optional"].as_bool().unwrap_or(false),
                        game: f["game"]["domainName"].as_str().unwrap_or("").to_owned(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collection_files_parse_from_the_live_shape() {
        // Shape returned by collectionRevision (checked 2026-12-10).
        let v: Value = serde_json::from_str(r#"[{"optional":false,"file":{"modId":16788,"fileId":52498,"name":"Immersive Weapons","uri":"Immersive Weapons-16788-2.7z","game":{"domainName":"skyrimspecialedition"},"mod":{"name":"Immersive Weapons"}}},{"optional":true,"file":{"modId":1,"fileId":2,"name":"x","uri":"x.zip","game":{"domainName":"g"},"mod":{"name":"X"}}}]"#).unwrap();
        let f = parse_collection_files(&v);
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].mod_id, 16788);
        assert_eq!(f[0].archive, "Immersive Weapons-16788-2.7z");
        assert!(f[1].optional);
        assert_eq!(url_encode("a b+c/"), "a%20b%2Bc%2F");
    }

    /// Live: `HEARTH_TEST_NEXUS=1 cargo test -p hearth-nexus -- --ignored`
    #[tokio::test]
    #[ignore]
    async fn live_search_without_login() {
        if std::env::var_os("HEARTH_TEST_NEXUS").is_none() {
            return;
        }
        let c = Client::new("0.1.0", None).unwrap();
        let g = c.find_game("Skyrim Special Edition").await.unwrap().unwrap();
        assert_eq!(g.domain_name, "skyrimspecialedition");
        let (mods, total) = c.search_mods(&g.domain_name, Some("SkyUI"), 0, 3).await.unwrap();
        assert!(total > 0 && mods.iter().any(|m| m.mod_id == 12604));
        let files = c.mod_files(g.id, 12604).await.unwrap();
        assert!(!files.is_empty());
        assert!(matches!(c.validate().await, Err(NexusError::NoKey)));
    }
}
