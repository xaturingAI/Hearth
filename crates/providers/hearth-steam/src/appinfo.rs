//! App info (PICS) from Steam's CM: how a game is launched and which depots
//! make up its files. Used for direct launch (games without Steam's API)
//! and for Hearth's own installs.
//!
//! Messages (steammessages_clientserver_appinfo.proto):
//! `CMsgClientPICSAccessTokenRequest` (owned apps' access tokens), then
//! `CMsgClientPICSProductInfoRequest`. Each app comes back as a text
//! KeyValues buffer ("appinfo" { common, config, depots, ... }).

use crate::Result;
use keyvalues_parser::{Obj, Value};
use std::collections::BTreeMap;
use steam_vent::{Connection, ConnectionTrait};
use steam_vent_proto_steam::steammessages_clientserver_appinfo::{
    CMsgClientPICSAccessTokenRequest, CMsgClientPICSAccessTokenResponse, CMsgClientPICSProductInfoRequest,
    CMsgClientPICSProductInfoResponse, cmsg_client_picsproduct_info_request,
};

/// One "launch" entry of an app.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LaunchEntry {
    pub executable: String,
    pub arguments: String,
    pub working_dir: Option<String>,
    /// "windows", "linux", "macos" or empty (= any).
    pub oslist: String,
    /// "64", "32" or empty.
    pub osarch: String,
    /// Launch type ("default", "option1", "none", ...); empty = default.
    pub kind: String,
    /// Only for this beta branch, if set.
    pub betakey: Option<String>,
    pub description: Option<String>,
}

/// One depot of an app.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Depot {
    pub id: u32,
    pub oslist: String,
    pub osarch: String,
    pub language: String,
    /// Public branch manifest id and its sizes.
    pub manifest: Option<u64>,
    pub size: Option<u64>,
    pub download: Option<u64>,
    /// Shared from another app (redistributables); installed by that app.
    pub depot_from_app: Option<u32>,
    pub shared_install: bool,
    /// Belongs to this DLC; only downloaded if the account owns it.
    pub dlc_app: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AppInfo {
    pub appid: u32,
    pub name: String,
    pub kind: String,
    pub install_dir: String,
    pub launch: Vec<LaunchEntry>,
    pub depots: Vec<Depot>,
    pub public_build: Option<u32>,
    pub change_number: u32,
}

fn get<'a>(obj: &'a Obj<'_>, key: &str) -> Option<&'a Value<'a>> {
    obj.0.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).and_then(|(_, v)| v.first())
}

fn s<'a>(obj: &'a Obj<'_>, key: &str) -> &'a str {
    get(obj, key).and_then(Value::get_str).unwrap_or("")
}

/// Windows path from app info -> relative unix path.
fn unix_path(p: &str) -> String {
    let mut out = p.replace('\\', "/");
    while out.contains("//") {
        out = out.replace("//", "/");
    }
    out.trim_start_matches("./").to_owned()
}

fn o<'a>(obj: &'a Obj<'_>, key: &str) -> Option<&'a Obj<'a>> {
    get(obj, key).and_then(Value::get_obj)
}

/// Parses one PICS app buffer (text KeyValues; Steam adds a trailing NUL).
pub fn parse(appid: u32, change_number: u32, buffer: &[u8]) -> Option<AppInfo> {
    let text = String::from_utf8_lossy(buffer);
    let text = text.trim_end_matches('\0');
    let vdf = keyvalues_parser::parse(text).ok()?;
    let root = vdf.value.get_obj()?;
    let mut info = AppInfo { appid, change_number, ..Default::default() };
    if let Some(common) = o(root, "common") {
        info.name = s(common, "name").to_owned();
        info.kind = s(common, "type").to_lowercase();
    }
    if let Some(config) = o(root, "config") {
        info.install_dir = s(config, "installdir").to_owned();
        if let Some(launch) = o(config, "launch") {
            for vals in launch.0.values() {
                let Some(e) = vals.first().and_then(Value::get_obj) else { continue };
                let cfg = o(e, "config");
                info.launch.push(LaunchEntry {
                    executable: unix_path(s(e, "executable")),
                    arguments: s(e, "arguments").to_owned(),
                    working_dir: Some(unix_path(s(e, "workingdir"))).filter(|w| !w.is_empty()),
                    oslist: cfg.map(|c| s(c, "oslist").to_owned()).unwrap_or_default(),
                    osarch: cfg.map(|c| s(c, "osarch").to_owned()).unwrap_or_default(),
                    kind: s(e, "type").to_lowercase(),
                    betakey: cfg.map(|c| s(c, "betakey")).filter(|b| !b.is_empty()).map(str::to_owned),
                    description: Some(s(e, "description").to_owned()).filter(|d| !d.is_empty()),
                });
            }
        }
    }
    if let Some(depots) = o(root, "depots") {
        if let Some(public) = o(depots, "branches").and_then(|b| o(b, "public")) {
            info.public_build = s(public, "buildid").parse().ok();
        }
        for (key, vals) in depots.0.iter() {
            let Ok(id) = key.parse::<u32>() else { continue };
            let Some(d) = vals.first().and_then(Value::get_obj) else { continue };
            let cfg = o(d, "config");
            // Manifests: "manifests" { "public" { "gid" ".." "size" ".." "download" ".." } }
            // (older apps: "public" "<gid>").
            let public = o(d, "manifests").and_then(|m| get(m, "public"));
            let (manifest, size, download) = match public {
                Some(Value::Obj(p)) => (s(p, "gid").parse().ok(), s(p, "size").parse().ok(), s(p, "download").parse().ok()),
                Some(Value::Str(gid)) => (gid.parse().ok(), s(d, "maxsize").parse().ok(), None),
                None => (None, None, None),
            };
            info.depots.push(Depot {
                id,
                oslist: cfg.map(|c| s(c, "oslist").to_owned()).unwrap_or_default(),
                osarch: cfg.map(|c| s(c, "osarch").to_owned()).unwrap_or_default(),
                language: cfg.map(|c| s(c, "language").to_owned()).unwrap_or_default(),
                manifest,
                size,
                download,
                depot_from_app: s(d, "depotfromapp").parse().ok(),
                shared_install: s(d, "sharedinstall") == "1",
                dlc_app: s(d, "dlcappid").parse().ok(),
            });
        }
    }
    Some(info)
}

impl AppInfo {
    /// The Windows (or OS-neutral) launch entries for the public branch,
    /// default type first, 64-bit before 32-bit.
    /// The address of the store a launch hands the game to (`steam2ea:…`
    /// for EA games), when Steam has no program to start.
    pub fn store_handoff(&self) -> Option<&str> {
        self.launch.iter().map(|l| l.executable.as_str()).find(|e| e.contains(":/") && !e.starts_with("steam:"))
    }

    pub fn windows_launches(&self) -> Vec<&LaunchEntry> {
        let windows: Vec<&LaunchEntry> = self
            .launch
            .iter()
            .filter(|l| l.betakey.is_none() && !l.executable.is_empty())
            .filter(|l| l.oslist.is_empty() || l.oslist.split(',').any(|o| o.trim() == "windows"))
            .filter(|l| l.kind != "server" && l.kind != "editor")
            // A store hand-off (`steam2ea:`, `steam://`…) is not a program.
            .filter(|l| !l.executable.contains(":/"))
            .collect();
        // Type "none" entries count only when nothing else is there (Doki
        // Doki Literature Club Plus! has only that one).
        let mut v: Vec<&LaunchEntry> = windows.iter().copied().filter(|l| l.kind != "none").collect();
        if v.is_empty() {
            v = windows;
        }
        v.sort_by_key(|l| (!(l.kind.is_empty() || l.kind == "default"), l.osarch != "64"));
        v
    }

    /// Depots to download for Windows x64 in `language` (plus language-
    /// neutral ones), excluding depots another app installs and DLC the
    /// account does not own (`owned`: owned appids).
    pub fn windows_depots(&self, language: &str, owned: &dyn Fn(u32) -> bool) -> Vec<&Depot> {
        let mut chosen: BTreeMap<u32, &Depot> = BTreeMap::new();
        for d in &self.depots {
            let os_ok = d.oslist.is_empty() || d.oslist.split(',').any(|o| o.trim() == "windows");
            let arch_ok = d.osarch.is_empty() || d.osarch == "64";
            let lang_ok = d.language.is_empty() || d.language == language;
            let dlc_ok = d.dlc_app.is_none_or(owned);
            if os_ok && arch_ok && lang_ok && dlc_ok && d.manifest.is_some() && d.depot_from_app.is_none() && !d.shared_install {
                chosen.insert(d.id, d);
            }
        }
        chosen.into_values().collect()
    }
}

/// App info for `appids`, with access tokens for owned apps.
pub async fn fetch(conn: &Connection, appids: &[u32]) -> Result<Vec<AppInfo>> {
    let mut out = Vec::new();
    for chunk in appids.chunks(50) {
        let tokens: CMsgClientPICSAccessTokenResponse =
            conn.job(CMsgClientPICSAccessTokenRequest { appids: chunk.to_vec(), ..Default::default() }).await?;
        let token_of = |id: u32| {
            tokens.app_access_tokens.iter().find(|t| t.appid() == id).map(|t| t.access_token()).unwrap_or(0)
        };
        let req = CMsgClientPICSProductInfoRequest {
            apps: chunk
                .iter()
                .map(|&id| cmsg_client_picsproduct_info_request::AppInfo {
                    appid: Some(id),
                    access_token: Some(token_of(id)),
                    ..Default::default()
                })
                .collect(),
            meta_data_only: Some(false),
            single_response: Some(false),
            ..Default::default()
        };
        // Steam may answer in several parts (response_pending); read all.
        let mut parts = std::pin::pin!(conn.job_multi::<_, CMsgClientPICSProductInfoResponse>(req));
        while let Some(resp) = futures_util::StreamExt::next(&mut parts).await {
            let resp = resp?;
            for a in &resp.apps {
                if a.buffer().is_empty() {
                    tracing::debug!(appid = a.appid(), http = resp.http_host(), "app info not inline");
                    continue;
                }
                if let Some(info) = parse(a.appid(), a.change_number(), a.buffer()) {
                    out.push(info);
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Shape of a real PICS app buffer (trimmed; values made up).
    const APP: &str = r#""appinfo"
{
	"appid"		"10"
	"common" { "name" "Test Game" "type" "Game" }
	"config"
	{
		"installdir"		"Test Game"
		"launch"
		{
			"0" { "executable" "Game\\Win64\\Game.exe" "arguments" "-dx11" "type" "default" "config" { "oslist" "windows" "osarch" "64" } }
			"1" { "executable" "game32.exe" "config" { "oslist" "windows" "osarch" "32" } }
			"2" { "executable" "game.sh" "config" { "oslist" "linux" } }
			"3" { "executable" "beta.exe" "config" { "oslist" "windows" "betakey" "beta" } }
		}
	}
	"depots"
	{
		"11" { "config" { "oslist" "windows" } "manifests" { "public" { "gid" "123" "size" "1000" "download" "400" } } }
		"12" { "config" { "oslist" "linux" } "manifests" { "public" { "gid" "456" } } }
		"13" { "config" { "language" "german" } "manifests" { "public" { "gid" "789" } } }
		"14" { "dlcappid" "99" "manifests" { "public" { "gid" "321" } } }
		"228986" { "depotfromapp" "228980" "sharedinstall" "1" }
		"branches" { "public" { "buildid" "555" } }
	}
}
"#;

    #[test]
    fn lone_none_entries_and_store_handoffs() {
        let e = |exe: &str, os: &str, kind: &str, beta: Option<&str>| LaunchEntry {
            executable: exe.into(),
            arguments: String::new(),
            working_dir: None,
            oslist: os.into(),
            osarch: String::new(),
            kind: kind.into(),
            betakey: beta.map(Into::into),
            description: None,
        };
        let mut a = AppInfo { appid: 1388880, name: "DDLC+".into(), kind: "game".into(), install_dir: "d".into(), launch: vec![], depots: vec![], public_build: None, change_number: 0 };
        // DDLC Plus: the only non-beta Windows entry is type "none".
        a.launch = vec![e("DDLC Plus.exe", "windows", "none", None), e("DDLC Plus.app", "macos", "none", None), e("DDLC.exe", "windows", "default", Some("engine_update"))];
        assert_eq!(a.windows_launches().iter().map(|l| l.executable.as_str()).collect::<Vec<_>>(), ["DDLC Plus.exe"]);
        // With a real entry, "none" ones are left out.
        a.launch.push(e("Game.exe", "windows", "default", None));
        assert_eq!(a.windows_launches().iter().map(|l| l.executable.as_str()).collect::<Vec<_>>(), ["Game.exe"]);
        assert_eq!(a.store_handoff(), None);
        // Mirror's Edge Catalyst: a hand-off to the EA app, not a program.
        a.launch = vec![e("steam2ea:/launchgame/1233570?platform=steam", "", "", None)];
        assert!(a.windows_launches().is_empty());
        assert_eq!(a.store_handoff(), Some("steam2ea:/launchgame/1233570?platform=steam"));
    }

    #[test]
    fn parses_launch_and_depots() {
        let mut buf = APP.as_bytes().to_vec();
        buf.push(0);
        let a = parse(10, 7, &buf).unwrap();
        assert_eq!((a.name.as_str(), a.kind.as_str(), a.install_dir.as_str()), ("Test Game", "game", "Test Game"));
        assert_eq!(a.public_build, Some(555));
        let w = a.windows_launches();
        assert_eq!(w.len(), 2, "linux and beta-only entries are skipped");
        assert_eq!(w[0].executable, "Game/Win64/Game.exe");
        assert_eq!(w[0].arguments, "-dx11");
        let none = |_| false;
        let d = a.windows_depots("english", &none);
        assert_eq!(d.iter().map(|d| d.id).collect::<Vec<_>>(), vec![11]);
        assert_eq!(d[0].manifest, Some(123));
        assert_eq!(d[0].download, Some(400));
        assert_eq!(a.windows_depots("german", &none).len(), 2);
        assert_eq!(a.windows_depots("english", &|id| id == 99).len(), 2, "owned DLC depot included");
    }
}
