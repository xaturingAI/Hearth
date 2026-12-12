//! A Nexus Mods collection's install instructions (`collection.json` in
//! the collection archive): which file of each mod, the FOMOD choices the
//! curator made, install phases, and the plugin load order.
//!
//! Format: Vortex collections extension, `src/types/ICollection.ts`
//! (`ICollection`, `ICollectionMod`, `ICollectionSourceInfo`) and
//! `src/util/gameSupport/gamebryo.tsx` (`plugins: {name, enabled}[]`),
//! github.com/Nexus-Mods/extension-collections (read 2026-12-10). The
//! archive itself must contain `collection.json`
//! (`collectionInstall.ts`, `requiredFiles`).

use serde::Deserialize;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Manifest {
    pub info: Info,
    pub mods: Vec<CollectionMod>,
    /// Bethesda games: the curator's plugin order.
    pub plugins: Vec<Plugin>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Info {
    pub name: String,
    pub author: String,
    pub install_instructions: String,
    pub domain_name: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CollectionMod {
    pub name: String,
    pub version: String,
    pub optional: bool,
    #[serde(rename = "domainName")]
    pub domain_name: String,
    pub source: Source,
    /// Installer choices (`{type: "fomod", options: [...]}`).
    pub choices: Option<serde_json::Value>,
    pub instructions: Option<String>,
    pub phase: Option<u32>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Source {
    /// "nexus", "browse", "manual", "direct" or "bundle".
    #[serde(rename = "type")]
    pub kind: String,
    pub mod_id: Option<u64>,
    pub file_id: Option<u64>,
    pub url: Option<String>,
    pub instructions: Option<String>,
    pub logical_filename: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Plugin {
    pub name: String,
    pub enabled: Option<bool>,
}

impl Manifest {
    pub fn parse(bytes: &[u8]) -> Result<Manifest, String> {
        let text = crate::fomod::decode(bytes);
        serde_json::from_str(&text).map_err(|e| format!("collection.json: {e}"))
    }

    /// Saved choices for a Nexus file of this collection.
    pub fn choices_for(&self, mod_id: u64, file_id: u64) -> Option<&serde_json::Value> {
        self.mods.iter().find(|m| m.source.mod_id == Some(mod_id) && m.source.file_id == Some(file_id)).and_then(|m| m.choices.as_ref())
    }

    /// Install phase of a file (Vortex installs phase by phase; 0 first).
    pub fn phase_for(&self, mod_id: u64, file_id: u64) -> u32 {
        self.mods.iter().find(|m| m.source.mod_id == Some(mod_id) && m.source.file_id == Some(file_id)).and_then(|m| m.phase).unwrap_or(0)
    }

    /// Mods Hearth cannot fetch from Nexus by itself (other sites,
    /// bundled files), with the curator's instructions.
    pub fn manual(&self) -> Vec<&CollectionMod> {
        self.mods.iter().filter(|m| !m.optional && m.source.kind != "nexus").collect()
    }

    /// Enabled plugin names in the curator's order.
    pub fn plugin_order(&self) -> Vec<String> {
        self.plugins.iter().filter(|p| p.enabled != Some(false)).map(|p| p.name.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_vortex_collection_json() {
        let j = r#"{"info":{"author":"A","authorUrl":"","name":"Sky Pack","description":"","installInstructions":"Run once","domainName":"skyrimspecialedition"},
          "mods":[{"name":"SkyUI","version":"5.2","optional":false,"domainName":"skyrimspecialedition","source":{"type":"nexus","modId":12604,"fileId":35407,"md5":"x","updatePolicy":"exact","logicalFilename":"SkyUI"},
                   "choices":{"type":"fomod","options":[{"name":"Main","groups":[{"name":"Size","choices":[{"name":"2K","idx":0}]}]}]},"phase":1},
                  {"name":"Other","version":"1","optional":false,"domainName":"skyrimspecialedition","source":{"type":"browse","url":"https://example.org/x","instructions":"get it"}}],
          "modRules":[],"plugins":[{"name":"SkyUI_SE.esp","enabled":true},{"name":"Off.esp","enabled":false}]}"#;
        let m = Manifest::parse(j.as_bytes()).unwrap();
        assert_eq!(m.info.name, "Sky Pack");
        assert_eq!(m.choices_for(12604, 35407).unwrap()["options"][0]["name"], "Main");
        assert_eq!(m.phase_for(12604, 35407), 1);
        assert_eq!(m.manual().len(), 1);
        assert_eq!(m.plugin_order(), vec!["SkyUI_SE.esp"]);
    }
}
