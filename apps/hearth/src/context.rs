//! Things every command and window needs: paths, config, database, secrets.

use hearth_core::{Config, Database, Paths};
use hearth_secrets::SecretStore;
use std::sync::Arc;

pub struct Context {
    pub paths: Paths,
    pub config: Config,
    pub db: Database,
    pub secrets: Arc<dyn SecretStore>,
}

impl Context {
    pub fn open() -> anyhow::Result<Self> {
        let paths = Paths::for_user().ok_or_else(|| anyhow::anyhow!("cannot find the home directory"))?;
        paths.create_all()?;
        let config = Config::load(&paths.config_file())?;
        let db = Database::open(&paths.database_file())?;
        let (store, _status) = hearth_secrets::open_default(&paths.data_dir.join("secrets"))?;
        Ok(Self { paths, config, db, secrets: Arc::from(store) })
    }

    /// The secret store on its own (code that only has the paths, e.g.
    /// launch planning for an Epic game).
    pub fn secrets_for(paths: &Paths) -> anyhow::Result<Arc<dyn SecretStore>> {
        let (store, _status) = hearth_secrets::open_default(&paths.data_dir.join("secrets"))?;
        Ok(Arc::from(store))
    }

    pub fn save_config(&self) -> anyhow::Result<()> {
        Ok(self.config.save(&self.paths.config_file())?)
    }
}
