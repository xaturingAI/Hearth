//! Website URLs (Vortex `nexusUrls.ts`, help article 114).

pub const SITE: &str = "https://www.nexusmods.com";

/// Where a user creates or copies their personal API key (help article 114:
/// "from the API Access page").
pub const API_KEY_PAGE: &str = "https://www.nexusmods.com/users/myaccount?tab=api";

pub fn mod_page(domain: &str, mod_id: u64) -> String {
    format!("{SITE}/{domain}/mods/{mod_id}")
}

/// A file on its mod's Files tab: a free user presses "Mod Manager
/// Download" there, and the site sends an nxm:// link to Hearth.
/// `nmm=1` asks the site to offer it to a mod manager (Vortex comment).
pub fn file_page(domain: &str, mod_id: u64, file_id: u64) -> String {
    format!("{}?tab=files&file_id={file_id}&nmm=1", mod_page(domain, mod_id))
}

pub fn files_tab(domain: &str, mod_id: u64) -> String {
    format!("{}?tab=files", mod_page(domain, mod_id))
}

/// (game domain, mod id) of a `https://www.nexusmods.com/<game>/mods/<id>`
/// link (also inside text, e.g. LOOT's masterlist messages).
pub fn mod_link(text: &str) -> Option<(String, u64)> {
    let i = text.find("nexusmods.com/")?;
    let rest = &text[i + "nexusmods.com/".len()..];
    let mut parts = rest.split('/');
    let domain = parts.next()?.to_owned();
    if parts.next()? != "mods" {
        return None;
    }
    let id: String = parts.next()?.chars().take_while(|c| c.is_ascii_digit()).collect();
    Some((domain, id.parse().ok()?))
}

#[cfg(test)]
mod tests {
    #[test]
    fn mod_links() {
        assert_eq!(super::mod_link("requires SkyUI (https://www.nexusmods.com/skyrimspecialedition/mods/12604/?tab=files)."), Some(("skyrimspecialedition".into(), 12604)));
        assert_eq!(super::mod_link("https://www.nexusmods.com/users/myaccount"), None);
    }
}
