//! What Hearth tells its steamclient about this launch.
//!
//! Hearth writes the file (path in `$HEARTH_STEAMCLIENT_SESSION`, mode 0600,
//! in `$XDG_RUNTIME_DIR`) **after** Valve's app ownership ticket for the
//! game came back OK. Plain `key=value` lines; no tokens or passwords:
//!
//! ```text
//! appid=2386250
//! steam_id=76561198000000000
//! owned=2386250
//! language=english
//! languages=english,french
//! country=US
//! install_dir=/home/u/.steam/steam/steamapps/common/Game
//! build_id=12345
//! online=1
//! persona_name=Name
//! app_ticket=<hex>
//! dlc_installed=506970,506971
//! ```
//!
//! `owned` may also list the game's DLC that Valve confirmed this launch;
//! `dlc_installed` (optional) lists DLC whose content is on disk.
//!
//! `owned` is the launched app, after Hearth's ownership check: Valve's
//! ownership ticket came back OK (`online=1`), or Valve could not be
//! reached and the last library sync listed it (`online=0`, Steam's own
//! offline-mode rule). Without a valid file nothing is owned: Hearth's
//! client never assumes ownership. `build_id`, `online`, `persona_name`
//! (the account's Steam name, from Valve) and `app_ticket` (Valve's signed
//! ownership ticket for the launched app, hex, when Valve was reached) may
//! be absent (0 / offline / unknown / none); every other key is required.

use std::collections::BTreeSet;
use std::ffi::CString;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub appid: u32,
    pub steam_id: u64,
    pub owned: BTreeSet<u32>,
    pub language: CString,
    pub languages: CString,
    pub country: CString,
    pub install_dir: Option<CString>,
    pub build_id: i32,
    pub online: bool,
    pub persona_name: Option<CString>,
    pub app_ticket: Option<Vec<u8>>,
    pub dlc_installed: BTreeSet<u32>,
}

/// Largest ownership ticket accepted (Valve's are a few hundred bytes).
pub const MAX_TICKET: usize = 4096;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.is_empty() || !s.len().is_multiple_of(2) || s.len() / 2 > MAX_TICKET {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

impl Session {
    /// Does Valve say this account owns `appid`?
    pub fn owns(&self, appid: u32) -> bool {
        appid != 0 && self.owned.contains(&appid)
    }

    /// Writes the file Hearth hands to a game.
    pub fn to_text(&self) -> String {
        let s = |c: &CString| c.to_string_lossy().into_owned();
        let owned: Vec<String> = self.owned.iter().map(u32::to_string).collect();
        let mut t = format!(
            "appid={}\nsteam_id={}\nowned={}\nlanguage={}\nlanguages={}\ncountry={}\nbuild_id={}\nonline={}\n",
            self.appid,
            self.steam_id,
            owned.join(","),
            s(&self.language),
            s(&self.languages),
            s(&self.country),
            self.build_id,
            u8::from(self.online)
        );
        if let Some(d) = &self.install_dir {
            t.push_str(&format!("install_dir={}\n", s(d)));
        }
        if let Some(n) = &self.persona_name {
            t.push_str(&format!("persona_name={}\n", s(n)));
        }
        if !self.dlc_installed.is_empty() {
            let v: Vec<String> = self.dlc_installed.iter().map(u32::to_string).collect();
            t.push_str(&format!("dlc_installed={}\n", v.join(",")));
        }
        if let Some(tk) = &self.app_ticket {
            t.push_str(&format!("app_ticket={}\n", hex(tk)));
        }
        t
    }

    /// Reads the file. Any unknown key, duplicate key, bad number, missing
    /// required key, or a string with a NUL makes the whole file invalid.
    pub fn parse(text: &str) -> Option<Session> {
        let mut seen = BTreeSet::new();
        let (mut appid, mut steam_id, mut owned, mut language, mut languages, mut country, mut install_dir, mut build_id, mut online, mut persona_name, mut app_ticket, mut dlc_installed) = (None, None, None, None, None, None, None, None, None, None, None, None);
        for line in text.lines() {
            if line.is_empty() {
                continue;
            }
            let (k, v) = line.split_once('=')?;
            if !seen.insert(k) {
                return None;
            }
            let cs = |v: &str| CString::new(v).ok();
            match k {
                "appid" => appid = Some(v.parse::<u32>().ok().filter(|a| *a != 0)?),
                "steam_id" => steam_id = Some(v.parse::<u64>().ok().filter(|s| *s != 0)?),
                "owned" => {
                    let mut set = BTreeSet::new();
                    for a in v.split(',').filter(|a| !a.is_empty()) {
                        set.insert(a.parse::<u32>().ok().filter(|a| *a != 0)?);
                    }
                    owned = Some(set);
                }
                "language" => language = Some(cs(v)?),
                "languages" => languages = Some(cs(v)?),
                "country" => country = Some(cs(v)?),
                "install_dir" => install_dir = Some(cs(v)?),
                "persona_name" => persona_name = Some(cs(v)?),
                "app_ticket" => app_ticket = Some(unhex(v)?),
                "dlc_installed" => {
                    let mut set = BTreeSet::new();
                    for a in v.split(',') {
                        set.insert(a.parse::<u32>().ok().filter(|a| *a != 0)?);
                    }
                    dlc_installed = Some(set);
                }
                "build_id" => build_id = Some(v.parse::<i32>().ok()?),
                "online" => {
                    online = Some(match v {
                        "1" => true,
                        "0" => false,
                        _ => return None,
                    })
                }
                _ => return None,
            }
        }
        Some(Session {
            appid: appid?,
            steam_id: steam_id?,
            owned: owned?,
            language: language?,
            languages: languages?,
            country: country?,
            install_dir,
            build_id: build_id.unwrap_or(0),
            online: online.unwrap_or(false),
            persona_name,
            app_ticket,
            dlc_installed: dlc_installed.unwrap_or_default(),
        })
    }
}

/// Tests set the session here instead of through the environment.
#[cfg(test)]
pub static TEST_SESSION: std::sync::Mutex<Option<Session>> = std::sync::Mutex::new(None);

/// Largest session file read (a real one is a few hundred bytes).
pub const MAX_BYTES: u64 = 64 * 1024;

/// Reads a session file only if it is a regular file (not a link, FIFO or
/// device), owned by this user, not readable or writable by anyone else,
/// and at most [`MAX_BYTES`]; then parses it strictly.
pub fn load(path: &std::path::Path) -> Option<Session> {
    use std::io::Read;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).ok()?;
    let md = f.metadata().ok()?;
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    if !acceptable(md.file_type().is_file(), md.uid(), md.mode(), md.len(), me) {
        return None;
    }
    let mut text = String::new();
    f.take(MAX_BYTES + 1).read_to_string(&mut text).ok()?;
    if text.len() as u64 > MAX_BYTES {
        return None;
    }
    Session::parse(&text)
}

/// May a file with these properties be read as a session? A regular
/// file, owned by `me`, no group/other bits, at most [`MAX_BYTES`].
pub fn acceptable(is_file: bool, uid: u32, mode: u32, len: u64, me: u32) -> bool {
    is_file && uid == me && mode & 0o077 == 0 && len <= MAX_BYTES
}

static LOADED: std::sync::OnceLock<Option<Session>> = std::sync::OnceLock::new();

/// This launch's session (read once per process), or `None`.
pub fn current() -> Option<Session> {
    #[cfg(test)]
    {
        return TEST_SESSION.lock().ok().and_then(|g| g.clone());
    }
    #[allow(unreachable_code)]
    LOADED
        .get_or_init(|| {
            let path = std::env::var_os("HEARTH_STEAMCLIENT_SESSION")?;
            load(std::path::Path::new(&path))
        })
        .clone()
}

/// A Valve-confirmed session for tests.
#[cfg(test)]
pub fn test_sample() -> Session {
    Session {
        appid: 2386250,
        steam_id: 76561198000000001,
        owned: [2386250].into(),
        language: CString::new("english").unwrap(),
        languages: CString::new("english,french").unwrap(),
        country: CString::new("US").unwrap(),
        install_dir: Some(CString::new("/games/It gets so lonely here").unwrap()),
        build_id: 42,
        online: true,
        persona_name: Some(CString::new("Hearth Tester").unwrap()),
        app_ticket: Some(test_ticket(2386250, 76561198000000001)),
        dlc_installed: [506970].into(),
    }
}

/// A ticket shaped like Valve's: u32 length, version, SteamID, app id, …,
/// then a 128-byte signature (zeros here).
#[cfg(test)]
pub fn test_ticket(appid: u32, steam_id: u64) -> Vec<u8> {
    let mut t = Vec::new();
    t.extend(0u32.to_le_bytes());
    t.extend(4u32.to_le_bytes());
    t.extend(steam_id.to_le_bytes());
    t.extend(appid.to_le_bytes());
    t.extend([0u8; 30]);
    let len = t.len() as u32;
    t[..4].copy_from_slice(&len.to_le_bytes());
    t.extend([0xAB; 128]);
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Session {
        test_sample()
    }

    /// ss-load: only a private regular file of this user is read.
    #[test]
    fn load_refuses_unsafe_files() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let good = d.path().join("good");
        std::fs::write(&good, sample().to_text()).unwrap();
        std::fs::set_permissions(&good, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(load(&good), Some(sample()));
        // Readable or writable by others.
        for mode in [0o640, 0o604, 0o620, 0o602, 0o644] {
            let p = d.path().join(format!("m{mode:o}"));
            std::fs::write(&p, sample().to_text()).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
            assert_eq!(load(&p), None, "mode {mode:o}");
        }
        // A link to a good file.
        let link = d.path().join("link");
        std::os::unix::fs::symlink(&good, &link).unwrap();
        assert_eq!(load(&link), None);
        // A FIFO (must not block).
        let fifo = d.path().join("fifo");
        let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        // SAFETY: valid path string.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert_eq!(load(&fifo), None);
        // A folder, a missing file, an oversized file.
        assert_eq!(load(d.path()), None);
        assert_eq!(load(&d.path().join("missing")), None);
        let big = d.path().join("big");
        std::fs::write(&big, format!("{}{}", sample().to_text(), "\n".repeat(MAX_BYTES as usize))).unwrap();
        std::fs::set_permissions(&big, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(load(&big), None);
    }

    /// ss-load: the rule itself, for owners and file kinds a test cannot
    /// make without root.
    #[test]
    fn acceptable_needs_own_private_small_regular_file() {
        assert!(acceptable(true, 1001, 0o100600, MAX_BYTES, 1001));
        assert!(acceptable(true, 1001, 0o100400, 0, 1001));
        assert!(!acceptable(true, 0, 0o100600, 10, 1001), "another owner");
        assert!(!acceptable(true, 1002, 0o100600, 10, 1001), "another owner");
        assert!(!acceptable(false, 1001, 0o010600, 10, 1001), "FIFO");
        assert!(!acceptable(true, 1001, 0o100600, MAX_BYTES + 1, 1001), "too big");
        for bits in [0o040, 0o020, 0o010, 0o004, 0o002, 0o001] {
            assert!(!acceptable(true, 1001, 0o100600 | bits, 10, 1001), "mode bit {bits:o}");
        }
    }

    /// ss-round-trip + ss-strict.
    #[test]
    fn session_round_trips_and_rejects_bad_files() {
        let s = sample();
        assert_eq!(Session::parse(&s.to_text()), Some(s.clone()));
        let none = Session {
            install_dir: None,
            persona_name: None,
            app_ticket: None,
            dlc_installed: BTreeSet::new(),
            owned: BTreeSet::new(),
            ..s.clone()
        };
        assert_eq!(Session::parse(&none.to_text()), Some(none.clone()));
        assert!(!none.owns(2386250));
        assert!(s.owns(2386250) && !s.owns(1) && !s.owns(0));
        let good = s.to_text();
        let bad = [
            good.replace("appid=2386250", "appid=0"),
            good.replace("appid=2386250", "appid=x"),
            good.replace("steam_id=76561198000000001", "steam_id=0"),
            good.replace("owned=2386250", "owned=2386250,abc"),
            good.replace("owned=2386250", "owned=0"),
            good.replace("online=1", "online=yes"),
            good.replace("language=english\n", ""),
            good.replace("country=US\n", ""),
            format!("{good}appid=1\n"),
            format!("{good}token=secret\n"),
            format!("{good}garbage\n"),
            good.replace("country=US", "country=U\0S"),
            format!("{good}persona_name=Again\n"),
            format!("{good}app_ticket=00\n"),
            good.replace("dlc_installed=506970", "dlc_installed=x"),
            good.replace("dlc_installed=506970", "dlc_installed=0"),
            good.replace("dlc_installed=506970", "dlc_installed="),
            good.replace("app_ticket=", "app_ticket=0"),
            good.replace("app_ticket=", "app_ticket=zz"),
            format!("{}app_ticket={}\n", good.lines().filter(|l| !l.starts_with("app_ticket")).map(|l| format!("{l}\n")).collect::<String>(), "00".repeat(MAX_TICKET + 1)),
            good.replace("persona_name=Hearth Tester", "persona_name=Hear\0th"),
        ];
        for b in &bad {
            assert_eq!(Session::parse(b), None, "{b:?}");
        }
    }
}
