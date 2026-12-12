//! Where Hearth keeps store refresh tokens. Never passwords.
//!
//! Two backends behind one trait:
//! - [`KeyringStore`] (feature `keyring`): the desktop Secret Service over
//!   D-Bus (gnome-keyring, KeePassXC). Calls run on their own thread with a
//!   timeout: the keyring crate deadlocks if called on a thread that runs a
//!   tokio runtime, and D-Bus can hang when no service answers.
//! - [`FileStore`]: one ChaCha20-Poly1305 encrypted file, key in a separate
//!   0600 file. Used when no Secret Service is available.

use hearth_core::redact::Redacted;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("{0} is readable by other users; run: chmod 600 {0}")]
    InsecureKeyFile(PathBuf),
    #[error("{0} is damaged or was encrypted with another key")]
    Decrypt(PathBuf),
    #[error("secret store format: {0}")]
    Format(String),
    #[error("keyring: {0}")]
    Keyring(String),
}

pub type Result<T> = std::result::Result<T, SecretError>;

pub trait SecretStore: Send + Sync {
    /// Short name for `--doctor` ("keyring", "file").
    fn backend(&self) -> &'static str;
    fn get(&self, key: &str) -> Result<Option<Redacted<String>>>;
    fn set(&self, key: &str, value: &str) -> Result<()>;
    fn delete(&self, key: &str) -> Result<()>;
}

// ---------------------------------------------------------------- file store

mod file {
    use super::*;
    use chacha20poly1305::aead::{Aead, Generate, KeyInit};
    use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    const NONCE_LEN: usize = 12;
    const MAGIC: &[u8; 8] = b"HEARTHS1";

    pub struct FileStore {
        key_path: PathBuf,
        data_path: PathBuf,
        lock: std::sync::Mutex<()>,
    }

    fn io(path: &Path) -> impl FnOnce(std::io::Error) -> SecretError + '_ {
        move |source| SecretError::Io { path: path.into(), source }
    }

    /// Writes `data` to `path` atomically, mode 0600.
    fn write_private(path: &Path, data: &[u8]) -> Result<()> {
        let tmp = path.with_extension("tmp");
        let _ = std::fs::remove_file(&tmp);
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(io(&tmp))?;
        f.write_all(data).map_err(io(&tmp))?;
        f.sync_all().map_err(io(&tmp))?;
        std::fs::rename(&tmp, path).map_err(io(path))
    }

    impl FileStore {
        /// Uses `<dir>/secrets.key` and `<dir>/secrets.bin`; creates the
        /// directory (0700) and a new random key on first use.
        pub fn open(dir: &Path) -> Result<Self> {
            std::fs::create_dir_all(dir).map_err(io(dir))?;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(io(dir))?;
            let store = Self {
                key_path: dir.join("secrets.key"),
                data_path: dir.join("secrets.bin"),
                lock: std::sync::Mutex::new(()),
            };
            if !store.key_path.exists() {
                let key = Key::generate();
                write_private(&store.key_path, key.as_slice())?;
            }
            store.cipher()?; // validates permissions and length now, not on first use
            Ok(store)
        }

        fn cipher(&self) -> Result<ChaCha20Poly1305> {
            let meta = std::fs::metadata(&self.key_path).map_err(io(&self.key_path))?;
            if meta.permissions().mode() & 0o077 != 0 {
                return Err(SecretError::InsecureKeyFile(self.key_path.clone()));
            }
            let bytes = std::fs::read(&self.key_path).map_err(io(&self.key_path))?;
            let key = Key::try_from(bytes.as_slice())
                .map_err(|_| SecretError::Format(format!("{} has the wrong length", self.key_path.display())))?;
            Ok(ChaCha20Poly1305::new(&key))
        }

        fn load(&self) -> Result<BTreeMap<String, String>> {
            let blob = match std::fs::read(&self.data_path) {
                Ok(b) => b,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
                Err(e) => return Err(io(&self.data_path)(e)),
            };
            if blob.len() < MAGIC.len() + NONCE_LEN || &blob[..MAGIC.len()] != MAGIC {
                return Err(SecretError::Decrypt(self.data_path.clone()));
            }
            let (nonce, ct) = blob[MAGIC.len()..].split_at(NONCE_LEN);
            let nonce = Nonce::try_from(nonce).map_err(|_| SecretError::Decrypt(self.data_path.clone()))?;
            let plain = self
                .cipher()?
                .decrypt(&nonce, ct)
                .map_err(|_| SecretError::Decrypt(self.data_path.clone()))?;
            let text = String::from_utf8(plain).map_err(|e| SecretError::Format(e.to_string()))?;
            toml::from_str(&text).map_err(|e| SecretError::Format(e.to_string()))
        }

        fn store(&self, map: &BTreeMap<String, String>) -> Result<()> {
            let text = toml::to_string(map).map_err(|e| SecretError::Format(e.to_string()))?;
            let nonce = Nonce::generate(); // fresh per write
            let ct = self
                .cipher()?
                .encrypt(&nonce, text.as_bytes())
                .map_err(|_| SecretError::Format("encryption failed".into()))?;
            let mut blob = Vec::with_capacity(MAGIC.len() + NONCE_LEN + ct.len());
            blob.extend_from_slice(MAGIC);
            blob.extend_from_slice(nonce.as_slice());
            blob.extend_from_slice(&ct);
            write_private(&self.data_path, &blob)
        }
    }

    impl SecretStore for FileStore {
        fn backend(&self) -> &'static str {
            "file"
        }
        fn get(&self, key: &str) -> Result<Option<Redacted<String>>> {
            let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
            Ok(self.load()?.remove(key).map(Redacted))
        }
        fn set(&self, key: &str, value: &str) -> Result<()> {
            let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut map = self.load()?;
            map.insert(key.to_owned(), value.to_owned());
            self.store(&map)
        }
        fn delete(&self, key: &str) -> Result<()> {
            let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
            let mut map = self.load()?;
            if map.remove(key).is_some() {
                self.store(&map)?;
            }
            Ok(())
        }
    }
}

pub use file::FileStore;

// ------------------------------------------------------------- keyring store

#[cfg(feature = "keyring")]
mod keyring_store {
    use super::*;
    use std::time::Duration;

    const SERVICE: &str = "hearth";
    const TIMEOUT: Duration = Duration::from_secs(5);

    pub struct KeyringStore;

    /// Runs `f` on a fresh thread and waits at most TIMEOUT.
    fn off_thread<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        rx.recv_timeout(TIMEOUT)
            .map_err(|_| SecretError::Keyring("no answer from the Secret Service (timed out)".into()))?
    }

    fn entry(key: &str) -> Result<keyring::Entry> {
        keyring::Entry::new(SERVICE, key).map_err(|e| SecretError::Keyring(e.to_string()))
    }

    impl KeyringStore {
        /// Returns a store only if a Secret Service answers right now.
        pub fn probe() -> Result<Self> {
            off_thread(|| match entry("hearth-probe")?.get_password() {
                Ok(_) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(SecretError::Keyring(e.to_string())),
            })?;
            Ok(Self)
        }
    }

    impl SecretStore for KeyringStore {
        fn backend(&self) -> &'static str {
            "keyring"
        }
        fn get(&self, key: &str) -> Result<Option<Redacted<String>>> {
            let key = key.to_owned();
            off_thread(move || match entry(&key)?.get_password() {
                Ok(v) => Ok(Some(Redacted(v))),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(e) => Err(SecretError::Keyring(e.to_string())),
            })
        }
        fn set(&self, key: &str, value: &str) -> Result<()> {
            let (key, value) = (key.to_owned(), value.to_owned());
            off_thread(move || entry(&key)?.set_password(&value).map_err(|e| SecretError::Keyring(e.to_string())))
        }
        fn delete(&self, key: &str) -> Result<()> {
            let key = key.to_owned();
            off_thread(move || match entry(&key)?.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(SecretError::Keyring(e.to_string())),
            })
        }
    }
}

#[cfg(feature = "keyring")]
pub use keyring_store::KeyringStore;

/// Why the keyring was not used (for `--doctor`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyringStatus {
    Used,
    Unavailable(String),
    NotBuilt,
}

/// The keyring if one answers, else the encrypted file in `file_dir`.
pub fn open_default(file_dir: &Path) -> Result<(Box<dyn SecretStore>, KeyringStatus)> {
    #[cfg(feature = "keyring")]
    match KeyringStore::probe() {
        Ok(k) => return Ok((Box::new(k), KeyringStatus::Used)),
        Err(e) => {
            tracing::info!("keyring unavailable, using encrypted file: {e}");
            return Ok((Box::new(FileStore::open(file_dir)?), KeyringStatus::Unavailable(e.to_string())));
        }
    }
    #[allow(unreachable_code)]
    Ok((Box::new(FileStore::open(file_dir)?), KeyringStatus::NotBuilt))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn file_store_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let s = FileStore::open(&dir.path().join("secrets")).unwrap();
        assert!(s.get("steam:refresh").unwrap().is_none());
        s.set("steam:refresh", "tok-1").unwrap();
        s.set("epic:refresh", "tok-2").unwrap();
        assert_eq!(s.get("steam:refresh").unwrap().unwrap().expose(), "tok-1");
        s.delete("steam:refresh").unwrap();
        assert!(s.get("steam:refresh").unwrap().is_none());
        assert_eq!(s.get("epic:refresh").unwrap().unwrap().expose(), "tok-2");
        // reopening with the same key file still decrypts
        let s2 = FileStore::open(&dir.path().join("secrets")).unwrap();
        assert_eq!(s2.get("epic:refresh").unwrap().unwrap().expose(), "tok-2");
    }

    #[test]
    fn files_are_private_and_not_plaintext() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("secrets");
        let s = FileStore::open(&d).unwrap();
        s.set("k", "very-secret-token").unwrap();
        for f in ["secrets.key", "secrets.bin"] {
            let mode = std::fs::metadata(d.join(f)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "{f}");
        }
        let blob = std::fs::read(d.join("secrets.bin")).unwrap();
        assert!(!blob.windows(17).any(|w| w == b"very-secret-token"));
    }

    #[test]
    fn refuses_a_world_readable_key() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("secrets");
        drop(FileStore::open(&d).unwrap());
        std::fs::set_permissions(d.join("secrets.key"), std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(FileStore::open(&d), Err(SecretError::InsecureKeyFile(_))));
    }

    #[test]
    fn wrong_key_is_detected() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("secrets");
        let s = FileStore::open(&d).unwrap();
        s.set("k", "v").unwrap();
        std::fs::remove_file(d.join("secrets.key")).unwrap();
        let s = FileStore::open(&d).unwrap(); // new random key
        assert!(matches!(s.get("k"), Err(SecretError::Decrypt(_))));
    }
}
