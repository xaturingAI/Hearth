//! Library rows: games from stores and disks, their installs and artwork.
//! Providers hand in plain records; the window reads `GameRow`s.

use crate::db::{Database, DbError, unix_now};
use crate::models::{ArtSlot, Category, ProviderId};
use rusqlite::{OptionalExtension, params};
use std::path::PathBuf;

/// `games.tag` of Unreal Engine content (plugins, Blueprints, sample
/// projects, the engine). Hidden in the library unless the user shows it.
pub const TAG_UNREAL: &str = "unreal_engine";
/// `games.tag` of Fab assets for other game engines (Unity packs). Hidden
/// together with Unreal Engine content.
pub const TAG_FAB: &str = "fab_asset";

/// Words for a tag in the UI.
pub fn tag_label(tag: &str) -> &str {
    match tag {
        TAG_UNREAL => "Unreal Engine",
        TAG_FAB => "Fab asset",
        other => other,
    }
}

/// One game the store says the account owns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreGame {
    pub provider_game_id: String,
    pub title: String,
    pub sort_title: Option<String>,
    pub category: Category,
    pub playtime_minutes: Option<u32>,
    pub last_played: Option<i64>,
    /// Store tag ([`TAG_UNREAL`]), None for most games.
    pub tag: Option<String>,
}

/// One install found on disk (e.g. a Steam appmanifest).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundInstall {
    pub provider_game_id: String,
    /// Title to use if the game is not in the owned list (shared, tools).
    pub title: String,
    pub category: Category,
    pub path: PathBuf,
    pub size_bytes: Option<u64>,
    pub version: Option<String>,
    /// The drive is not mounted; the install is known from the store's list.
    pub offline: bool,
}

/// A local/manual entry added by the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalEntry {
    pub title: String,
    pub category: Category,
    /// Executable, script, `.exe` or URL.
    pub target: String,
    pub args: Vec<String>,
    pub working_dir: Option<PathBuf>,
}

/// A wanted piece of art: where it comes from and whether it is cached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtJob {
    pub game_id: i64,
    pub provider: ProviderId,
    pub provider_game_id: String,
    pub slot: ArtSlot,
    pub url: String,
}

/// What the window shows for one entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameRow {
    pub id: i64,
    pub provider: ProviderId,
    pub provider_game_id: String,
    pub title: String,
    pub sort_key: String,
    pub category: Category,
    pub favorite: bool,
    pub owned: bool,
    pub playtime_minutes: u32,
    pub last_played: Option<i64>,
    pub install: Option<InstallInfo>,
    pub target: Option<String>,
    pub art: ArtPaths,
    /// Store tag, e.g. [`TAG_UNREAL`].
    pub tag: Option<String>,
}

impl GameRow {
    pub fn is_unreal(&self) -> bool {
        self.tag.as_deref() == Some(TAG_UNREAL)
    }

    /// Unreal Engine content or another engine's Fab asset: not a game,
    /// hidden unless the user shows it.
    pub fn is_engine_content(&self) -> bool {
        matches!(self.tag.as_deref(), Some(TAG_UNREAL | TAG_FAB))
    }
}

/// Title as compared across stores: letters and digits only, lower case,
/// without ™/®/© ("BioShock™ Remastered" = "Bioshock Remastered").
pub fn title_key(title: &str) -> String {
    title.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Which copy of a game owned on several stores is shown: one installed
/// here, then one installed on a drive that is offline, then the one
/// played most, then Steam before Epic before GOG, then the oldest row.
fn copy_rank(g: &GameRow) -> (bool, bool, u32, std::cmp::Reverse<u8>, std::cmp::Reverse<i64>) {
    let store = match g.provider {
        ProviderId::Steam => 0,
        ProviderId::Epic => 1,
        ProviderId::Gog => 2,
        ProviderId::Local => 3,
    };
    (g.installed_here(), g.install.is_some(), g.playtime_minutes, std::cmp::Reverse(store), std::cmp::Reverse(g.id))
}

/// Keeps one copy of each store game with the same title (see
/// [`copy_rank`]); order is kept. Entries the user added are never merged.
pub fn one_per_title(rows: Vec<&GameRow>) -> Vec<&GameRow> {
    let mut best: std::collections::HashMap<String, &GameRow> = std::collections::HashMap::new();
    for g in rows.iter().filter(|g| g.provider != ProviderId::Local) {
        let e = best.entry(title_key(&g.title)).or_insert(g);
        if copy_rank(g) > copy_rank(e) {
            *e = g;
        }
    }
    rows.into_iter().filter(|g| g.provider == ProviderId::Local || best.get(&title_key(&g.title)).is_some_and(|b| b.id == g.id)).collect()
}

/// For each store game, the other stores it is also owned on (same title).
pub fn other_stores(games: &[GameRow]) -> std::collections::HashMap<i64, Vec<ProviderId>> {
    let mut by_title: std::collections::HashMap<String, Vec<&GameRow>> = std::collections::HashMap::new();
    for g in games.iter().filter(|g| g.provider != ProviderId::Local && !g.is_engine_content()) {
        by_title.entry(title_key(&g.title)).or_default().push(g);
    }
    let mut out = std::collections::HashMap::new();
    for group in by_title.values().filter(|v| v.len() > 1) {
        for g in group {
            let mut others: Vec<ProviderId> = group.iter().filter(|o| o.provider != g.provider).map(|o| o.provider).collect();
            others.dedup();
            if !others.is_empty() {
                out.insert(g.id, others);
            }
        }
    }
    out
}

impl GameRow {
    /// Can it be started from this machine right now? Store games: installed
    /// on a mounted drive. Local entries: they have something to start.
    /// The UI shows art of entries that are not in full colour (greyed).
    pub fn installed_here(&self) -> bool {
        match self.provider {
            ProviderId::Local => self.target.is_some(),
            _ => self.install.as_ref().is_some_and(|i| !i.offline),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallInfo {
    pub path: PathBuf,
    pub size_bytes: Option<u64>,
    pub offline: bool,
}

/// Cached files per slot; user art wins over store art.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArtPaths {
    pub capsule: Option<PathBuf>,
    pub hero: Option<PathBuf>,
    pub logo: Option<PathBuf>,
    pub header: Option<PathBuf>,
    pub icon: Option<PathBuf>,
}

impl ArtPaths {
    fn set(&mut self, slot: ArtSlot, path: PathBuf) {
        let s = match slot {
            ArtSlot::Capsule => &mut self.capsule,
            ArtSlot::Hero => &mut self.hero,
            ArtSlot::Logo => &mut self.logo,
            ArtSlot::Header => &mut self.header,
            ArtSlot::Icon => &mut self.icon,
            ArtSlot::Video => return,
        };
        *s = Some(path);
    }
}

/// Sort key: the store's `sort_as`, else the title without a leading
/// "The "/"A ", lower-cased.
pub fn sort_key(title: &str, sort_as: Option<&str>) -> String {
    let base = sort_as.unwrap_or(title).trim();
    let lower = base.to_lowercase();
    for article in ["the ", "a "] {
        if let Some(rest) = lower.strip_prefix(article)
            && !rest.is_empty()
        {
            return rest.to_owned();
        }
    }
    lower
}

impl Database {
    /// Replaces a provider's owned list: new games are added, known ones
    /// updated, games no longer owned keep their row with `owned = 0`.
    pub fn sync_owned(&mut self, provider: ProviderId, games: &[StoreGame]) -> Result<(), DbError> {
        let now = unix_now();
        let tx = self.conn_mut().transaction()?;
        tx.execute("UPDATE games SET owned = 0 WHERE provider = ?1", params![provider.as_str()])?;
        for g in games {
            tx.execute(
                "INSERT INTO games (provider, provider_game_id, title, sort_title, category, owned,
                                    store_playtime_minutes, store_last_played, added_at, updated_at, tag)
                 VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?7, ?8, ?8, ?9)
                 ON CONFLICT (provider, provider_game_id) DO UPDATE SET
                     title = excluded.title, sort_title = excluded.sort_title, owned = 1,
                     category = excluded.category, tag = excluded.tag,
                     store_playtime_minutes = excluded.store_playtime_minutes,
                     store_last_played = excluded.store_last_played, updated_at = excluded.updated_at",
                params![
                    provider.as_str(),
                    g.provider_game_id,
                    g.title,
                    sort_key(&g.title, g.sort_title.as_deref()),
                    g.category.as_str(),
                    g.playtime_minutes,
                    g.last_played,
                    now,
                    g.tag
                ],
            )?;
        }
        tx.execute(
            "INSERT INTO sync_state (provider, synced_at) VALUES (?1, ?2)
             ON CONFLICT (provider) DO UPDATE SET synced_at = excluded.synced_at",
            params![provider.as_str(), now],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// When the provider's owned list was last synced.
    pub fn last_sync(&self, provider: ProviderId) -> Result<Option<i64>, DbError> {
        Ok(self
            .connection()
            .query_row("SELECT synced_at FROM sync_state WHERE provider = ?1", params![provider.as_str()], |r| r.get(0))
            .optional()?)
    }

    /// Replaces the provider's disk-found installs with `found`. Games found
    /// on disk but not owned get a row (`owned = 0`).
    pub fn sync_installs(&mut self, provider: ProviderId, found: &[FoundInstall]) -> Result<(), DbError> {
        let now = unix_now();
        let tx = self.conn_mut().transaction()?;
        // Rows still found are updated in place (keeping what was learned
        // about them, like `uses_steam_api`); the rest are removed below.
        let mut kept = Vec::with_capacity(found.len());
        for f in found {
            tx.execute(
                "INSERT INTO games (provider, provider_game_id, title, sort_title, category, owned, added_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?6)
                 ON CONFLICT (provider, provider_game_id) DO NOTHING",
                params![
                    provider.as_str(),
                    f.provider_game_id,
                    f.title,
                    sort_key(&f.title, None),
                    f.category.as_str(),
                    now
                ],
            )?;
            let game_id: i64 = tx.query_row(
                "SELECT id FROM games WHERE provider = ?1 AND provider_game_id = ?2",
                params![provider.as_str(), f.provider_game_id],
                |r| r.get(0),
            )?;
            tx.execute(
                "INSERT INTO installs (game_id, path, size_bytes, version, source, offline, detected_at)
                 VALUES (?1, ?2, ?3, ?4, 'steam_manifest', ?5, ?6)
                 ON CONFLICT (game_id, path) DO UPDATE SET size_bytes = excluded.size_bytes,
                     version = excluded.version, offline = excluded.offline, detected_at = excluded.detected_at",
                params![
                    game_id,
                    f.path.to_string_lossy(),
                    f.size_bytes.map(|s| s as i64),
                    f.version,
                    f.offline,
                    now
                ],
            )?;
            kept.push(tx.query_row(
                "SELECT id FROM installs WHERE game_id = ?1 AND path = ?2",
                params![game_id, f.path.to_string_lossy()],
                |r| r.get::<_, i64>(0),
            )?);
        }
        tx.execute("CREATE TEMP TABLE IF NOT EXISTS kept_installs (id INTEGER PRIMARY KEY)", [])?;
        tx.execute("DELETE FROM kept_installs", [])?;
        for id in &kept {
            tx.execute("INSERT OR IGNORE INTO kept_installs (id) VALUES (?1)", params![id])?;
        }
        tx.execute(
            "DELETE FROM installs WHERE source = 'steam_manifest'
               AND game_id IN (SELECT id FROM games WHERE provider = ?1)
               AND id NOT IN (SELECT id FROM kept_installs)",
            params![provider.as_str()],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Store names for games found only on disk (they start as "App <id>").
    pub fn set_unowned_titles(&self, provider: ProviderId, names: &[(String, String)]) -> Result<(), DbError> {
        for (pgid, title) in names {
            self.connection().execute(
                "UPDATE games SET title = ?3, sort_title = ?4 WHERE provider = ?1 AND provider_game_id = ?2 AND owned = 0",
                params![provider.as_str(), pgid, title, sort_key(title, None)],
            )?;
        }
        Ok(())
    }

    /// Adds a manual entry; returns its game id.
    pub fn add_local(&mut self, e: &LocalEntry) -> Result<i64, DbError> {
        let now = unix_now();
        let tx = self.conn_mut().transaction()?;
        // Local ids only need to be unique within 'local'.
        let next: i64 = tx.query_row(
            "SELECT coalesce(max(CAST(provider_game_id AS INTEGER)), 0) + 1 FROM games WHERE provider = 'local'",
            [],
            |r| r.get(0),
        )?;
        tx.execute(
            "INSERT INTO games (provider, provider_game_id, title, sort_title, category, owned, target, added_at, updated_at)
             VALUES ('local', ?1, ?2, ?3, ?4, 1, ?5, ?6, ?6)",
            params![next.to_string(), e.title, sort_key(&e.title, None), e.category.as_str(), e.target, now],
        )?;
        let id = tx.last_insert_rowid();
        let args = if e.args.is_empty() { None } else { Some(json_array(&e.args)) };
        tx.execute(
            "INSERT INTO launch_configs (game_id, args, working_dir) VALUES (?1, ?2, ?3)",
            params![id, args, e.working_dir.as_ref().map(|p| p.to_string_lossy().into_owned())],
        )?;
        tx.commit()?;
        Ok(id)
    }

    /// Removes an entry. Only local entries can be removed; store games
    /// come back on the next sync anyway.
    pub fn remove_local(&self, game_id: i64) -> Result<bool, DbError> {
        Ok(self.connection().execute("DELETE FROM games WHERE id = ?1 AND provider = 'local'", params![game_id])? > 0)
    }

    pub fn set_favorite(&self, game_id: i64, favorite: bool) -> Result<(), DbError> {
        self.connection().execute("UPDATE games SET favorite = ?2 WHERE id = ?1", params![game_id, favorite])?;
        Ok(())
    }

    /// Records the URL a store wants for a slot. A changed URL (Steam adds
    /// `?t=<version>`) clears the cached file so it is fetched again.
    pub fn set_store_art(&mut self, provider: ProviderId, art: &[(String, ArtSlot, String)]) -> Result<(), DbError> {
        let tx = self.conn_mut().transaction()?;
        for (pgid, slot, url) in art {
            let Some(game_id): Option<i64> = tx
                .query_row(
                    "SELECT id FROM games WHERE provider = ?1 AND provider_game_id = ?2",
                    params![provider.as_str(), pgid],
                    |r| r.get(0),
                )
                .optional()?
            else {
                continue;
            };
            tx.execute(
                "INSERT INTO artwork (game_id, slot, source, url) VALUES (?1, ?2, 'store', ?3)
                 ON CONFLICT (game_id, slot, source) DO UPDATE SET
                     url = excluded.url,
                     cache_path = CASE WHEN artwork.url = excluded.url THEN artwork.cache_path END,
                     fetched_at = CASE WHEN artwork.url = excluded.url THEN artwork.fetched_at END",
                params![game_id, slot.as_str(), url],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Like `set_store_art`, but only for slots that have no store URL yet
    /// (fallbacks for games found on disk but not in the owned list).
    pub fn add_missing_store_art(&mut self, provider: ProviderId, art: &[(String, ArtSlot, String)]) -> Result<(), DbError> {
        let tx = self.conn_mut().transaction()?;
        for (pgid, slot, url) in art {
            tx.execute(
                "INSERT INTO artwork (game_id, slot, source, url)
                 SELECT id, ?3, 'store', ?4 FROM games WHERE provider = ?1 AND provider_game_id = ?2
                 ON CONFLICT (game_id, slot, source) DO NOTHING",
                params![provider.as_str(), pgid, slot.as_str(), url],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// User-chosen art file for a slot.
    pub fn set_user_art(&self, game_id: i64, slot: ArtSlot, path: &std::path::Path) -> Result<(), DbError> {
        self.connection().execute(
            "INSERT INTO artwork (game_id, slot, source, cache_path, fetched_at) VALUES (?1, ?2, 'user', ?3, ?4)
             ON CONFLICT (game_id, slot, source) DO UPDATE SET cache_path = excluded.cache_path, fetched_at = excluded.fetched_at",
            params![game_id, slot.as_str(), path.to_string_lossy(), unix_now()],
        )?;
        Ok(())
    }

    /// Store art not yet in the cache, skipping URLs in back-off.
    /// Capsules first (the grid needs them), then the rest.
    pub fn art_to_fetch(&self) -> Result<Vec<ArtJob>, DbError> {
        let mut st = self.connection().prepare(
            "SELECT a.game_id, g.provider_game_id, a.slot, a.url, g.provider FROM artwork a JOIN games g ON g.id = a.game_id
             WHERE a.source = 'store' AND a.cache_path IS NULL AND a.url IS NOT NULL
               AND NOT EXISTS (SELECT 1 FROM art_misses m WHERE m.url = a.url AND m.until > ?1)
             ORDER BY CASE a.slot WHEN 'capsule' THEN 0 WHEN 'icon' THEN 1 ELSE 2 END, g.sort_title",
        )?;
        let rows = st.query_map(params![unix_now()], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (game_id, provider_game_id, slot, url, provider) = row?;
            if let (Ok(slot), Ok(provider)) = (slot.parse(), provider.parse()) {
                out.push(ArtJob { game_id, provider, provider_game_id, slot, url });
            }
        }
        Ok(out)
    }

    pub fn art_cached(&self, job: &ArtJob, path: &std::path::Path, size: Option<(u32, u32)>) -> Result<(), DbError> {
        self.connection().execute(
            "UPDATE artwork SET cache_path = ?3, width = ?4, height = ?5, fetched_at = ?6
             WHERE game_id = ?1 AND slot = ?2 AND source = 'store'",
            params![job.game_id, job.slot.as_str(), path.to_string_lossy(), size.map(|s| s.0), size.map(|s| s.1), unix_now()],
        )?;
        Ok(())
    }

    /// The URL failed; do not try it again for `days`.
    pub fn art_missed(&self, url: &str, days: i64) -> Result<(), DbError> {
        self.connection().execute(
            "INSERT INTO art_misses (url, until) VALUES (?1, ?2) ON CONFLICT (url) DO UPDATE SET until = excluded.until",
            params![url, unix_now() + days * 86_400],
        )?;
        Ok(())
    }

    /// Every visible entry (owned, or installed on a disk) with install and
    /// art, sorted by title.
    pub fn games(&self) -> Result<Vec<GameRow>, DbError> {
        let conn = self.connection();
        let mut st = conn.prepare(
            "SELECT g.id, g.provider, g.provider_game_id, g.title, coalesce(g.sort_title, lower(g.title)),
                    g.category, g.favorite, g.owned, g.target,
                    max(coalesce(g.store_playtime_minutes, 0),
                        coalesce((SELECT sum(ended_at - started_at) / 60 FROM play_sessions s
                                  WHERE s.game_id = g.id AND ended_at IS NOT NULL), 0)),
                    max(coalesce(g.store_last_played, 0),
                        coalesce((SELECT max(started_at) FROM play_sessions s WHERE s.game_id = g.id), 0)),
                    i.path, i.size_bytes, i.offline, g.tag
             FROM games g
             LEFT JOIN installs i ON i.id = (SELECT id FROM installs WHERE game_id = g.id ORDER BY offline, id LIMIT 1)
             WHERE g.hidden = 0 AND (g.owned = 1 OR i.path IS NOT NULL)
             ORDER BY 5",
        )?;
        let rows = st.query_map([], |r| {
            let provider: String = r.get(1)?;
            let category: String = r.get(5)?;
            let last: i64 = r.get(10)?;
            let path: Option<String> = r.get(11)?;
            Ok(GameRow {
                id: r.get(0)?,
                provider: provider.parse().unwrap_or(ProviderId::Local),
                provider_game_id: r.get(2)?,
                title: r.get(3)?,
                sort_key: r.get(4)?,
                category: category.parse().unwrap_or(Category::Game),
                favorite: r.get(6)?,
                owned: r.get(7)?,
                target: r.get(8)?,
                playtime_minutes: r.get::<_, i64>(9)?.max(0) as u32,
                last_played: (last > 0).then_some(last),
                install: match path {
                    Some(p) => Some(InstallInfo {
                        path: p.into(),
                        size_bytes: r.get::<_, Option<i64>>(12)?.map(|s| s as u64),
                        offline: r.get(13)?,
                    }),
                    None => None,
                },
                art: ArtPaths::default(),
                tag: r.get(14)?,
            })
        })?;
        let mut games: Vec<GameRow> = rows.collect::<Result<_, _>>()?;

        // Art: one pass, user art overriding store art.
        let mut index = std::collections::HashMap::with_capacity(games.len());
        for (i, g) in games.iter().enumerate() {
            index.insert(g.id, i);
        }
        let mut st = conn.prepare(
            "SELECT game_id, slot, cache_path FROM artwork WHERE cache_path IS NOT NULL
             ORDER BY CASE source WHEN 'user' THEN 1 ELSE 0 END",
        )?;
        let art = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
        for row in art {
            let (game_id, slot, path) = row?;
            if let (Some(&i), Ok(slot)) = (index.get(&game_id), slot.parse()) {
                games[i].art.set(slot, path.into());
            }
        }
        Ok(games)
    }
}

fn json_array(items: &[String]) -> String {
    serde_json::to_string(items).unwrap_or_else(|_| "[]".into())
}

/// Per-game launch settings (`launch_configs`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchConfig {
    /// Steam games: "auto" (default), "steam" or "direct".
    pub steam_mode: Option<String>,
    pub runner_id: Option<i64>,
    pub prefix_id: Option<i64>,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub working_dir: Option<PathBuf>,
}

impl Database {
    /// Known runners with their row ids, newest-detected order irrelevant.
    pub fn runners(&self) -> Result<Vec<(i64, crate::models::RunnerRecord)>, DbError> {
        let mut st = self.connection().prepare("SELECT id, kind, name, version, path, detected FROM runners ORDER BY id")?;
        let rows = st.query_map([], |r| {
            let kind: String = r.get(1)?;
            Ok((
                r.get::<_, i64>(0)?,
                kind,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, bool>(5)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, kind, name, version, path, detected) = row?;
            if let Ok(kind) = kind.parse() {
                out.push((id, crate::models::RunnerRecord { kind, name, version, path: path.into(), detected }));
            }
        }
        Ok(out)
    }

    pub fn launch_config(&self, game_id: i64) -> Result<LaunchConfig, DbError> {
        let row = self
            .connection()
            .query_row(
                "SELECT runner_id, prefix_id, args, env, working_dir, steam_mode FROM launch_configs WHERE game_id = ?1",
                params![game_id],
                |r| {
                    Ok((
                        r.get::<_, Option<i64>>(0)?,
                        r.get::<_, Option<i64>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, Option<String>>(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((runner_id, prefix_id, args, env, wd, steam_mode)) = row else { return Ok(LaunchConfig::default()) };
        let args = args.and_then(|a| serde_json::from_str(&a).ok()).unwrap_or_default();
        let env: Vec<(String, String)> = env
            .and_then(|e| serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&e).ok())
            .map(|m| m.into_iter().map(|(k, v)| (k, v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string()))).collect())
            .unwrap_or_default();
        Ok(LaunchConfig { steam_mode, runner_id, prefix_id, args, env, working_dir: wd.map(PathBuf::from) })
    }

    /// Hides an entry from the library (or shows it again). Nothing is
    /// deleted: playtime, settings and the install stay.
    pub fn set_hidden(&self, game_id: i64, hidden: bool) -> Result<(), DbError> {
        self.connection().execute("UPDATE games SET hidden = ?2 WHERE id = ?1", params![game_id, hidden])?;
        Ok(())
    }

    /// Entries the user hid: (id, title, store).
    pub fn hidden_games(&self) -> Result<Vec<(i64, String, ProviderId)>, DbError> {
        let mut st = self.connection().prepare("SELECT id, title, provider FROM games WHERE hidden = 1 ORDER BY coalesce(sort_title, lower(title))")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (id, title, p) = row?;
            out.push((id, title, p.parse().unwrap_or(ProviderId::Local)));
        }
        Ok(out)
    }

    /// Moves what belongs to the player from one entry to another (the
    /// same game in another store): play sessions, favourite, and the launch
    /// settings (runner, Wine prefix with the saves, args, env) when the
    /// target has none of its own yet.
    pub fn move_history(&self, from: i64, to: i64) -> Result<(), DbError> {
        let c = self.connection();
        c.execute("UPDATE play_sessions SET game_id = ?2 WHERE game_id = ?1", params![from, to])?;
        c.execute("UPDATE games SET favorite = 1 WHERE id = ?2 AND (SELECT favorite FROM games WHERE id = ?1) = 1", params![from, to])?;
        let has_own: bool = c.query_row("SELECT count(*) FROM launch_configs WHERE game_id = ?1", params![to], |r| r.get::<_, i64>(0))? > 0;
        if !has_own {
            let mut cfg = self.launch_config(from)?;
            // The working folder belonged to the old entry's own program.
            cfg.working_dir = None;
            self.save_launch_config(to, &cfg)?;
        }
        Ok(())
    }

    pub fn save_launch_config(&self, game_id: i64, c: &LaunchConfig) -> Result<(), DbError> {
        let args = (!c.args.is_empty()).then(|| json_array(&c.args));
        let env = (!c.env.is_empty()).then(|| {
            let m: serde_json::Map<String, serde_json::Value> =
                c.env.iter().map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone()))).collect();
            serde_json::Value::Object(m).to_string()
        });
        self.connection().execute(
            "INSERT INTO launch_configs (game_id, runner_id, prefix_id, args, env, working_dir, steam_mode)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (game_id) DO UPDATE SET runner_id = excluded.runner_id, prefix_id = excluded.prefix_id,
                 args = excluded.args, env = excluded.env, working_dir = excluded.working_dir,
                 steam_mode = excluded.steam_mode",
            params![
                game_id,
                c.runner_id,
                c.prefix_id,
                args,
                env,
                c.working_dir.as_ref().map(|p| p.to_string_lossy().into_owned()),
                c.steam_mode
            ],
        )?;
        Ok(())
    }

    /// Stores PICS app info (opaque JSON from hearth-steam).
    pub fn set_steam_app(&self, appid: u32, change_number: u32, info_json: &str) -> Result<(), DbError> {
        self.connection().execute(
            "INSERT INTO steam_apps (appid, change_number, info, fetched_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (appid) DO UPDATE SET change_number = excluded.change_number, info = excluded.info,
                 fetched_at = excluded.fetched_at",
            params![appid, change_number, info_json, unix_now()],
        )?;
        Ok(())
    }

    pub fn steam_app(&self, appid: u32) -> Result<Option<String>, DbError> {
        Ok(self
            .connection()
            .query_row("SELECT info FROM steam_apps WHERE appid = ?1", params![appid], |r| r.get(0))
            .optional()?)
    }

    /// Records whether an install ships Steam's API library.
    pub fn set_uses_steam_api(&self, game_id: i64, uses: bool) -> Result<(), DbError> {
        self.connection().execute("UPDATE installs SET uses_steam_api = ?2 WHERE game_id = ?1", params![game_id, uses])?;
        Ok(())
    }

    pub fn uses_steam_api(&self, game_id: i64) -> Result<Option<bool>, DbError> {
        Ok(self
            .connection()
            .query_row(
                "SELECT uses_steam_api FROM installs WHERE game_id = ?1 AND uses_steam_api IS NOT NULL LIMIT 1",
                params![game_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Records the game's prefix (creating the row) and returns its id.
    pub fn ensure_prefix(&self, game_id: i64, path: &std::path::Path, runner_id: Option<i64>) -> Result<i64, DbError> {
        let conn = self.connection();
        conn.execute(
            "INSERT INTO prefixes (path, runner_id, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (path) DO UPDATE SET runner_id = excluded.runner_id",
            params![path.to_string_lossy(), runner_id, unix_now()],
        )?;
        let id: i64 = conn.query_row("SELECT id FROM prefixes WHERE path = ?1", params![path.to_string_lossy()], |r| r.get(0))?;
        let mut c = self.launch_config(game_id)?;
        if c.prefix_id != Some(id) {
            c.prefix_id = Some(id);
            self.save_launch_config(game_id, &c)?;
        }
        Ok(id)
    }

    pub fn prefix_path(&self, prefix_id: i64) -> Result<Option<PathBuf>, DbError> {
        Ok(self
            .connection()
            .query_row("SELECT path FROM prefixes WHERE id = ?1", params![prefix_id], |r| r.get::<_, String>(0))
            .optional()?
            .map(PathBuf::from))
    }

    /// A play session begins; returns its id.
    pub fn session_start(&self, game_id: i64, runner_id: Option<i64>) -> Result<i64, DbError> {
        self.connection().execute(
            "INSERT INTO play_sessions (game_id, runner_id, started_at) VALUES (?1, ?2, ?3)",
            params![game_id, runner_id, unix_now()],
        )?;
        Ok(self.connection().last_insert_rowid())
    }

    pub fn session_end(&self, session_id: i64, exit_code: Option<i32>) -> Result<(), DbError> {
        self.connection().execute(
            "UPDATE play_sessions SET ended_at = ?2, exit_code = ?3 WHERE id = ?1 AND ended_at IS NULL",
            params![session_id, unix_now(), exit_code],
        )?;
        Ok(())
    }

    /// Minutes Hearth itself has recorded for a game.
    pub fn hearth_minutes(&self, game_id: i64) -> Result<u32, DbError> {
        let secs: i64 = self.connection().query_row(
            "SELECT coalesce(sum(ended_at - started_at), 0) FROM play_sessions WHERE game_id = ?1 AND ended_at IS NOT NULL",
            params![game_id],
            |r| r.get(0),
        )?;
        Ok((secs.max(0) / 60) as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(id: &str, title: &str) -> StoreGame {
        StoreGame {
            provider_game_id: id.into(),
            title: title.into(),
            sort_title: None,
            category: Category::Game,
            playtime_minutes: Some(60),
            last_played: Some(1_700_000_000),
            tag: None,
        }
    }

    fn row(id: i64, provider: ProviderId, title: &str, installed: bool, minutes: u32) -> GameRow {
        GameRow {
            id,
            provider,
            provider_game_id: id.to_string(),
            title: title.into(),
            sort_key: title.to_lowercase(),
            category: Category::Game,
            favorite: false,
            owned: true,
            playtime_minutes: minutes,
            last_played: None,
            install: installed.then(|| InstallInfo { path: "/x".into(), size_bytes: None, offline: false }),
            target: None,
            art: ArtPaths::default(),
            tag: None,
        }
    }

    #[test]
    fn games_owned_twice_show_once() {
        let rows = [
            row(1, ProviderId::Steam, "BioShock™ Remastered", false, 0),
            row(2, ProviderId::Epic, "Bioshock Remastered", true, 0),
            row(3, ProviderId::Epic, "Alan Wake", false, 0),
            row(4, ProviderId::Steam, "Hades", false, 5),
            row(5, ProviderId::Epic, "Hades", false, 0),
            row(6, ProviderId::Local, "Hades", false, 0),
            row(7, ProviderId::Steam, "Control", false, 0),
            row(8, ProviderId::Epic, "Control", false, 0),
        ];
        let kept: Vec<i64> = one_per_title(rows.iter().collect()).iter().map(|g| g.id).collect();
        // Installed copy wins; played copy wins; Steam wins a tie; local stays.
        assert_eq!(kept, [2, 3, 4, 6, 7]);
        let also = other_stores(&rows);
        assert_eq!(also.get(&2), Some(&vec![ProviderId::Steam]));
        assert_eq!(also.get(&7), Some(&vec![ProviderId::Epic]));
        assert!(!also.contains_key(&3) && !also.contains_key(&6));
        assert_eq!(title_key("BioShock™ 2: Remastered"), "bioshock2remastered");
    }

    #[test]
    fn hiding_and_moving_history() {
        let mut db = Database::open_in_memory().unwrap();
        db.sync_owned(ProviderId::Epic, &[game("Ghost", "Ghostrunner")]).unwrap();
        let local = db.add_local(&LocalEntry { title: "Ghostrunner".into(), target: "/g/Ghostrunner.exe".into(), category: Category::Game, args: vec![], working_dir: None }).unwrap();
        let epic = db.games().unwrap().into_iter().find(|g| g.provider == ProviderId::Epic).unwrap().id;
        let s = db.session_start(local, None).unwrap();
        db.session_end(s, Some(0)).unwrap();
        db.save_launch_config(local, &LaunchConfig { runner_id: None, prefix_id: None, args: vec!["-dx11".into()], env: vec![], working_dir: Some("/g".into()), steam_mode: None }).unwrap();
        db.move_history(local, epic).unwrap();
        let cfg = db.launch_config(epic).unwrap();
        assert_eq!((cfg.args, cfg.working_dir), (vec!["-dx11".to_owned()], None));
        let n: i64 = db.connection().query_row("SELECT count(*) FROM play_sessions WHERE game_id = ?1", [epic], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        db.set_hidden(local, true).unwrap();
        assert!(db.games().unwrap().iter().all(|g| g.id != local));
        assert_eq!(db.hidden_games().unwrap(), vec![(local, "Ghostrunner".to_owned(), ProviderId::Local)]);
        db.set_hidden(local, false).unwrap();
        assert!(db.hidden_games().unwrap().is_empty());
    }

    #[test]
    fn resync_updates_category_and_tag() {
        let mut db = Database::open_in_memory().unwrap();
        db.sync_owned(ProviderId::Epic, &[game("Blockout_5.4", "Blockout Tools Plugin")]).unwrap();
        let mut g = game("Blockout_5.4", "Blockout Tools Plugin");
        g.category = Category::Tool;
        g.tag = Some(TAG_UNREAL.into());
        db.sync_owned(ProviderId::Epic, &[g]).unwrap();
        let rows = db.games().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].category, Category::Tool);
        assert!(rows[0].is_unreal());
        // Gone from the owned list and not installed: not shown any more.
        db.sync_owned(ProviderId::Epic, &[]).unwrap();
        assert!(db.games().unwrap().is_empty());
    }

    #[test]
    fn sort_keys_drop_articles() {
        assert_eq!(sort_key("The Witcher 3", None), "witcher 3");
        assert_eq!(sort_key("A Hat in Time", None), "hat in time");
        assert_eq!(sort_key("The", None), "the");
        assert_eq!(sort_key("Portal", Some("portal 1")), "portal 1");
    }

    #[test]
    fn owned_sync_marks_removed_games() {
        let mut db = Database::open_in_memory().unwrap();
        db.sync_owned(ProviderId::Steam, &[game("1", "B"), game("2", "A")]).unwrap();
        db.sync_owned(ProviderId::Steam, &[game("2", "A")]).unwrap();
        let g = db.games().unwrap();
        assert_eq!(g.len(), 1, "a game no longer owned and not installed is not shown");
        assert_eq!(g[0].title, "A");
        assert!(g[0].owned);
        assert_eq!(g[0].playtime_minutes, 60);
        assert!(db.last_sync(ProviderId::Steam).unwrap().is_some());
    }

    #[test]
    fn installs_add_unowned_games_and_replace_old_ones() {
        let mut db = Database::open_in_memory().unwrap();
        db.sync_owned(ProviderId::Steam, &[game("10", "Owned")]).unwrap();
        let inst = |id: &str, offline| FoundInstall {
            provider_game_id: id.into(),
            title: format!("Tool {id}"),
            category: Category::Tool,
            path: format!("/lib/{id}").into(),
            size_bytes: Some(5),
            version: None,
            offline,
        };
        db.sync_installs(ProviderId::Steam, &[inst("10", false), inst("228980", true)]).unwrap();
        let g = db.games().unwrap();
        assert_eq!(g.len(), 2);
        let tool = g.iter().find(|x| x.provider_game_id == "228980").unwrap();
        assert!(!tool.owned && tool.install.as_ref().unwrap().offline);
        db.sync_installs(ProviderId::Steam, &[inst("10", false)]).unwrap();
        let g = db.games().unwrap();
        assert!(g.iter().all(|x| x.provider_game_id != "228980"));
    }

    #[test]
    fn rescans_keep_scan_results_and_follow_moved_games() {
        let mut db = Database::open_in_memory().unwrap();
        db.sync_owned(ProviderId::Steam, &[game("10", "Moved")]).unwrap();
        let inst = |path: &str, offline| FoundInstall {
            provider_game_id: "10".into(),
            title: "Moved".into(),
            category: Category::Game,
            path: path.into(),
            size_bytes: None,
            version: None,
            offline,
        };
        // Old drive not mounted, the game is listed there only.
        db.sync_installs(ProviderId::Steam, &[inst("/mnt/old/common", true)]).unwrap();
        assert!(!db.games().unwrap()[0].installed_here());
        // It now lives on a mounted drive: shown installed, old row gone.
        db.sync_installs(ProviderId::Steam, &[inst("/mnt/new/common/Moved", false)]).unwrap();
        let id = db.games().unwrap()[0].id;
        assert!(db.games().unwrap()[0].installed_here());
        db.set_uses_steam_api(id, true).unwrap();
        // A rescan that finds the same install keeps what was learned.
        db.sync_installs(ProviderId::Steam, &[inst("/mnt/new/common/Moved", false)]).unwrap();
        assert_eq!(db.uses_steam_api(id).unwrap(), Some(true));
        let row = &db.games().unwrap()[0];
        assert_eq!(row.install.as_ref().unwrap().path, std::path::Path::new("/mnt/new/common/Moved"));
    }

    #[test]
    fn art_url_change_refetches_and_user_art_wins() {
        let mut db = Database::open_in_memory().unwrap();
        db.sync_owned(ProviderId::Steam, &[game("1", "G")]).unwrap();
        db.set_store_art(ProviderId::Steam, &[("1".into(), ArtSlot::Capsule, "u?t=1".into())]).unwrap();
        let jobs = db.art_to_fetch().unwrap();
        assert_eq!(jobs.len(), 1);
        db.art_cached(&jobs[0], std::path::Path::new("/c/1.jpg"), Some((600, 900))).unwrap();
        assert!(db.art_to_fetch().unwrap().is_empty());
        // Same URL: stays cached. New version: fetched again.
        db.set_store_art(ProviderId::Steam, &[("1".into(), ArtSlot::Capsule, "u?t=1".into())]).unwrap();
        assert!(db.art_to_fetch().unwrap().is_empty());
        db.set_store_art(ProviderId::Steam, &[("1".into(), ArtSlot::Capsule, "u?t=2".into())]).unwrap();
        assert_eq!(db.art_to_fetch().unwrap().len(), 1);
        db.art_missed("u?t=2", 7).unwrap();
        assert!(db.art_to_fetch().unwrap().is_empty());
        let id = db.games().unwrap()[0].id;
        db.set_user_art(id, ArtSlot::Capsule, std::path::Path::new("/mine.png")).unwrap();
        assert_eq!(db.games().unwrap()[0].art.capsule.as_deref(), Some(std::path::Path::new("/mine.png")));
    }

    #[test]
    fn launch_configs_prefixes_and_sessions() {
        let mut db = Database::open_in_memory().unwrap();
        db.sync_owned(ProviderId::Steam, &[game("1", "G")]).unwrap();
        let id = db.games().unwrap()[0].id;
        assert_eq!(db.launch_config(id).unwrap(), LaunchConfig::default());
        let c = LaunchConfig {
            steam_mode: Some("direct".into()),
            runner_id: None,
            prefix_id: None,
            args: vec!["-dx11".into()],
            env: vec![("DXVK_HUD".into(), "fps".into())],
            working_dir: Some("/g".into()),
        };
        db.save_launch_config(id, &c).unwrap();
        assert_eq!(db.launch_config(id).unwrap(), c);
        let p = db.ensure_prefix(id, std::path::Path::new("/pfx/1"), None).unwrap();
        assert_eq!(db.ensure_prefix(id, std::path::Path::new("/pfx/1"), None).unwrap(), p);
        assert_eq!(db.launch_config(id).unwrap().prefix_id, Some(p));
        assert_eq!(db.launch_config(id).unwrap().args, c.args, "prefix update keeps the rest");
        let s = db.session_start(id, None).unwrap();
        db.connection().execute("UPDATE play_sessions SET started_at = started_at - 600 WHERE id = ?1", [s]).unwrap();
        db.session_end(s, Some(0)).unwrap();
        assert_eq!(db.hearth_minutes(id).unwrap(), 10);
        assert_eq!(db.games().unwrap()[0].playtime_minutes, 60, "Steam's 60 min is larger");
    }

    #[test]
    fn local_entries_round_trip() {
        let mut db = Database::open_in_memory().unwrap();
        let e = LocalEntry {
            title: "My Tool".into(),
            category: Category::App,
            target: "/usr/local/bin/foo".into(),
            args: vec!["--x".into(), "a \"b\"".into()],
            working_dir: None,
        };
        let id = db.add_local(&e).unwrap();
        let id2 = db.add_local(&e).unwrap();
        let g = db.games().unwrap();
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].target.as_deref(), Some("/usr/local/bin/foo"));
        let args: String =
            db.connection().query_row("SELECT args FROM launch_configs WHERE game_id = ?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(args, r#"["--x","a \"b\""]"#);
        assert!(db.remove_local(id2).unwrap());
        assert_eq!(db.games().unwrap().len(), 1);
    }
}
