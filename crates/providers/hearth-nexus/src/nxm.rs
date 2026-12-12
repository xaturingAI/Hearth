//! `nxm://` links (format from Vortex `NXMUrl.ts`):
//! - `nxm://<game>/mods/<mod>/files/<file>?key=..&expires=..&user_id=..`
//! - `nxm://<game>/collections/<slug>/revisions/<n|latest>`

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NxmLink {
    Mod { game: String, mod_id: u64, file_id: u64, key: Option<String>, expires: Option<u64>, user_id: Option<u64> },
    /// `revision` None = latest.
    Collection { game: String, slug: String, revision: Option<u64> },
}

impl NxmLink {
    pub fn parse(s: &str) -> Result<NxmLink, String> {
        let u = url::Url::parse(s.trim()).map_err(|e| format!("not an nxm link: {e}"))?;
        if u.scheme() != "nxm" {
            return Err(format!("not an nxm link: {s}"));
        }
        let game = u.host_str().ok_or("nxm link without a game")?.to_ascii_lowercase();
        let seg: Vec<&str> = u.path_segments().map(|p| p.filter(|x| !x.is_empty()).collect()).unwrap_or_default();
        let q = |k: &str| u.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned()).filter(|v| !v.is_empty());
        match seg.as_slice() {
            ["mods", m, "files", f] => Ok(NxmLink::Mod {
                game,
                mod_id: m.parse().map_err(|_| "bad mod id")?,
                file_id: f.parse().map_err(|_| "bad file id")?,
                key: q("key"),
                expires: q("expires").and_then(|e| e.parse().ok()),
                user_id: q("user_id").and_then(|e| e.parse().ok()),
            }),
            ["collections", slug, "revisions", r] => Ok(NxmLink::Collection {
                game,
                slug: (*slug).to_owned(),
                revision: if r.eq_ignore_ascii_case("latest") { None } else { Some(r.parse().map_err(|_| "bad revision")?) },
            }),
            _ => Err(format!("unsupported nxm link: {s}")),
        }
    }

    pub fn game(&self) -> &str {
        match self {
            NxmLink::Mod { game, .. } | NxmLink::Collection { game, .. } => game,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mod_and_collection_links() {
        let l = NxmLink::parse("nxm://skyrimspecialedition/mods/12604/files/35407?key=abc&expires=1700000000&user_id=42").unwrap();
        assert_eq!(
            l,
            NxmLink::Mod { game: "skyrimspecialedition".into(), mod_id: 12604, file_id: 35407, key: Some("abc".into()), expires: Some(1700000000), user_id: Some(42) }
        );
        let c = NxmLink::parse("nxm://SkyrimSpecialEdition/collections/bfkwpt/revisions/latest").unwrap();
        assert_eq!(c, NxmLink::Collection { game: "skyrimspecialedition".into(), slug: "bfkwpt".into(), revision: None });
        assert!(matches!(NxmLink::parse("nxm://g/collections/x/revisions/3").unwrap(), NxmLink::Collection { revision: Some(3), .. }));
        assert!(NxmLink::parse("https://x/mods/1/files/2").is_err());
        assert!(NxmLink::parse("nxm://g/mods/x/files/2").is_err());
        assert!(NxmLink::parse("nxm://oauth/callback?code=1").is_err());
    }
}
