//! Nexus Mods for Hearth.
//!
//! Sources (read 2026-12-10, cite when changing anything here):
//! - API v1 paths, `APIKEY` header, `download_link` with `key`/`expires`,
//!   rate-limit headers: Nexus-Mods/node-nexus-api `src/Nexus.ts`,
//!   `src/parameters.ts`, `src/types.ts`.
//! - nxm:// format: Nexus-Mods/Vortex
//!   `src/renderer/src/extensions/nexus_integration/NXMUrl.ts`.
//! - Website URLs: Vortex `.../nexus_integration/util/nexus_urls/nexusUrls.ts`;
//!   API key page: help.nexusmods.com article 114 (API acceptable use).
//! - SSO: Nexus-Mods/sso-integration-demo `demo.html`.
//! - GraphQL v2 (`https://api.nexusmods.com/v2/graphql`): queries checked
//!   live: `games`, `mods`, `modFiles`, `collectionsV2`, `collectionRevision`
//!   (no login needed for these).
//!
//! Rules kept (API acceptable use policy): honest `Application-Name` /
//! `Application-Version`; requests only when the user asks; free accounts
//! download through the website's "Mod Manager Download" button (an nxm
//! link with `key`/`expires`), premium accounts can ask for links directly.
//! A public release must be registered with Nexus (support@nexusmods.com);
//! personal API keys are tolerated while the app is in testing.

pub mod api;
pub mod nxm;
pub mod sso;
pub mod urls;

pub use api::{Client, NexusError};
pub use nxm::NxmLink;
