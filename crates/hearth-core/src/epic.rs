//! Epic catalog cache (`epic_games`, migration 0004). hearth-epic fills it;
//! the library sync turns listed rows into `games` rows.

use crate::db::{Database, DbError};
use crate::library::FoundInstall;
use crate::models::Category;
use rusqlite::{OptionalExtension, params};
use std::path::PathBuf;

/// An Epic game installed (or linked) by Hearth.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpicInstall {
    pub app_name: String,
    pub title: String,
    pub path: PathBuf,
    pub build: String,
    /// Relative to `path`, as the manifest gives it.
    pub launch_exe: String,
    pub launch_args: String,
    pub size_bytes: Option<u64>,
}

/// One owned Epic item as cached from the catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpicRow {
    pub app_name: String,
    pub namespace: String,
    pub catalog_item_id: String,
    pub title: String,
    /// "game", "app", "dlc" or "mod".
    pub kind: String,
    pub windows_build: Option<String>,
    pub requires_ot: bool,
    pub can_run_offline: bool,
    /// JSON `{tall, wide, logo, thumb}`.
    pub art: Option<String>,
    pub developer: Option<String>,
    pub catalog_fetched_at: i64,
    /// JSON list of catalog category paths.
    pub categories: Option<String>,
    /// Unreal Engine content.
    pub unreal: bool,
}

impl Database {
    /// Every cached Epic item.
    pub fn epic_rows(&self) -> Result<Vec<EpicRow>, DbError> {
        let mut st = self.connection().prepare(
            "SELECT app_name, namespace, catalog_item_id, title, kind, windows_build, requires_ot,
                    can_run_offline, art, developer, catalog_fetched_at, categories, unreal
             FROM epic_games ORDER BY app_name",
        )?;
        let rows = st.query_map([], |r| {
            Ok(EpicRow {
                app_name: r.get(0)?,
                namespace: r.get(1)?,
                catalog_item_id: r.get(2)?,
                title: r.get(3)?,
                kind: r.get(4)?,
                windows_build: r.get(5)?,
                requires_ot: r.get(6)?,
                can_run_offline: r.get(7)?,
                art: r.get(8)?,
                developer: r.get(9)?,
                catalog_fetched_at: r.get(10)?,
                categories: r.get(11)?,
                unreal: r.get(12)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Adds or replaces cached items (install facts are kept).
    pub fn upsert_epic(&mut self, rows: &[EpicRow]) -> Result<(), DbError> {
        let tx = self.conn_mut().transaction()?;
        for e in rows {
            tx.execute(
                "INSERT INTO epic_games (app_name, namespace, catalog_item_id, title, kind, windows_build,
                                         requires_ot, can_run_offline, art, developer, catalog_fetched_at,
                                         categories, unreal)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT (app_name) DO UPDATE SET
                     namespace = excluded.namespace, catalog_item_id = excluded.catalog_item_id,
                     title = excluded.title, kind = excluded.kind, windows_build = excluded.windows_build,
                     requires_ot = excluded.requires_ot, can_run_offline = excluded.can_run_offline,
                     art = excluded.art, developer = excluded.developer,
                     catalog_fetched_at = excluded.catalog_fetched_at,
                     categories = excluded.categories, unreal = excluded.unreal",
                params![
                    e.app_name,
                    e.namespace,
                    e.catalog_item_id,
                    e.title,
                    e.kind,
                    e.windows_build,
                    e.requires_ot,
                    e.can_run_offline,
                    e.art,
                    e.developer,
                    e.catalog_fetched_at,
                    e.categories,
                    e.unreal
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Records (or with `None` forgets) where an Epic game is installed.
    pub fn set_epic_install(&mut self, app_name: &str, install: Option<&EpicInstall>) -> Result<(), DbError> {
        match install {
            Some(i) => self.connection().execute(
                "UPDATE epic_games SET install_path = ?2, installed_build = ?3, launch_exe = ?4, launch_args = ?5 WHERE app_name = ?1",
                params![app_name, i.path.to_string_lossy(), i.build, i.launch_exe, i.launch_args],
            )?,
            None => self.connection().execute(
                "UPDATE epic_games SET install_path = NULL, installed_build = NULL, launch_exe = NULL, launch_args = NULL WHERE app_name = ?1",
                params![app_name],
            )?,
        };
        Ok(())
    }

    /// The install of one Epic game, if Hearth knows one.
    pub fn epic_install(&self, app_name: &str) -> Result<Option<EpicInstall>, DbError> {
        Ok(self
            .connection()
            .query_row(
                "SELECT app_name, title, install_path, coalesce(installed_build, ''), coalesce(launch_exe, ''), coalesce(launch_args, '')
                 FROM epic_games WHERE app_name = ?1 AND install_path IS NOT NULL",
                params![app_name],
                row_to_install,
            )
            .optional()?)
    }

    /// Every Epic install Hearth knows.
    pub fn epic_installs(&self) -> Result<Vec<EpicInstall>, DbError> {
        let mut st = self.connection().prepare(
            "SELECT app_name, title, install_path, coalesce(installed_build, ''), coalesce(launch_exe, ''), coalesce(launch_args, '')
             FROM epic_games WHERE install_path IS NOT NULL ORDER BY app_name",
        )?;
        let rows = st.query_map([], row_to_install)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Epic installs as library installs (offline when the folder is gone,
    /// e.g. its drive is not mounted), for `sync_installs`.
    pub fn epic_found_installs(&self) -> Result<Vec<FoundInstall>, DbError> {
        Ok(self
            .epic_installs()?
            .into_iter()
            .map(|i| FoundInstall {
                offline: !i.path.is_dir(),
                provider_game_id: i.app_name,
                title: i.title,
                category: Category::Game,
                path: i.path,
                size_bytes: i.size_bytes,
                version: Some(i.build),
            })
            .collect())
    }

    /// The latest Windows build per app, without asking the catalog again.
    pub fn set_epic_builds(&mut self, builds: &[(String, Option<String>)]) -> Result<(), DbError> {
        let tx = self.conn_mut().transaction()?;
        for (app, build) in builds {
            tx.execute("UPDATE epic_games SET windows_build = ?2 WHERE app_name = ?1", params![app, build])?;
        }
        tx.commit()?;
        Ok(())
    }
}

fn row_to_install(r: &rusqlite::Row<'_>) -> rusqlite::Result<EpicInstall> {
    Ok(EpicInstall {
        app_name: r.get(0)?,
        title: r.get(1)?,
        path: PathBuf::from(r.get::<_, String>(2)?),
        build: r.get(3)?,
        launch_exe: r.get(4)?,
        launch_args: r.get(5)?,
        size_bytes: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(app: &str, title: &str) -> EpicRow {
        EpicRow {
            app_name: app.into(),
            namespace: "ns".into(),
            catalog_item_id: format!("c-{app}"),
            title: title.into(),
            kind: "game".into(),
            windows_build: None,
            requires_ot: false,
            can_run_offline: true,
            art: None,
            developer: None,
            catalog_fetched_at: 5,
            categories: None,
            unreal: false,
        }
    }

    #[test]
    fn cache_round_trips_and_updates() {
        let mut db = Database::open_in_memory().unwrap();
        db.upsert_epic(&[row("B", "Bee"), row("A", "Ay")]).unwrap();
        let mut b = row("B", "Bee 2");
        b.kind = "dlc".into();
        b.requires_ot = true;
        db.upsert_epic(&[b]).unwrap();
        db.set_epic_builds(&[("A".into(), Some("1.0".into()))]).unwrap();
        let rows = db.epic_rows().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].app_name.as_str(), rows[0].windows_build.as_deref()), ("A", Some("1.0")));
        assert_eq!((rows[1].title.as_str(), rows[1].kind.as_str(), rows[1].requires_ot), ("Bee 2", "dlc", true));
    }

    #[test]
    fn installs_are_recorded_and_found() {
        let mut db = Database::open_in_memory().unwrap();
        db.upsert_epic(&[row("A", "Ay"), row("B", "Bee")]).unwrap();
        let dir = std::env::temp_dir();
        let i = EpicInstall { app_name: "A".into(), title: "Ay".into(), path: dir.clone(), build: "1.0".into(), launch_exe: "Bin/A.exe".into(), launch_args: "-x".into(), size_bytes: None };
        db.set_epic_install("A", Some(&i)).unwrap();
        assert_eq!(db.epic_install("A").unwrap(), Some(i));
        assert_eq!(db.epic_install("B").unwrap(), None);
        let found = db.epic_found_installs().unwrap();
        assert_eq!((found.len(), found[0].offline), (1, false));
        let gone = EpicInstall { app_name: "B".into(), title: "Bee".into(), path: "/nonexistent/hearth".into(), build: "2".into(), launch_exe: String::new(), launch_args: String::new(), size_bytes: None };
        db.set_epic_install("B", Some(&gone)).unwrap();
        assert!(db.epic_found_installs().unwrap().iter().any(|f| f.provider_game_id == "B" && f.offline));
        db.set_epic_install("A", None).unwrap();
        assert_eq!(db.epic_installs().unwrap().len(), 1);
    }

    #[test]
    fn unknown_kinds_are_refused() {
        let mut db = Database::open_in_memory().unwrap();
        let mut r = row("X", "X");
        r.kind = "bundle".into();
        assert!(db.upsert_epic(&[r]).is_err());
    }
}
