//! Domain types shared by every crate. The string forms match the CHECK
//! constraints in `migrations/0001_initial.sql`; keep them in sync.

use std::fmt;
use std::str::FromStr;

/// Defines a string-backed enum with `as_str`, `Display` and `FromStr`.
macro_rules! string_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name { $($variant),+ }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self { $($name::$variant => $text),+ }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl FromStr for $name {
            type Err = UnknownVariant;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                match s {
                    $($text => Ok($name::$variant),)+
                    _ => Err(UnknownVariant { kind: stringify!($name), value: s.to_owned() }),
                }
            }
        }
    };
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown {kind}: {value:?}")]
pub struct UnknownVariant {
    pub kind: &'static str,
    pub value: String,
}

string_enum! {
    /// A store or source of games.
    ProviderId { Steam => "steam", Epic => "epic", Gog => "gog", Local => "local" }
}

string_enum! {
    /// What kind of entry a library item is.
    Category { Game => "game", App => "app", Emulator => "emulator", Tool => "tool", Media => "media" }
}

string_enum! {
    /// Sign-in state of a store account.
    AuthState { SignedOut => "signed_out", SignedIn => "signed_in", Expired => "expired" }
}

string_enum! {
    /// How a Windows/native program is run. See the build prompt §5.
    RunnerKind {
        Native => "native",
        Wine => "wine",
        WineProtonBsd => "wine_proton_bsd",
        ProtonCachyos => "proton_cachyos",
        ProtonLinux => "proton_linux",
        Linuxulator => "linuxulator",
        Custom => "custom",
    }
}

string_enum! {
    /// Where an install record came from.
    InstallSource { SteamManifest => "steam_manifest", Scan => "scan", Manual => "manual", Hearth => "hearth" }
}

string_enum! {
    /// CPU architecture of a Windows executable (from its PE header).
    PeArch { X86 => "x86", X86_64 => "x86_64", Unknown => "unknown" }
}

string_enum! {
    /// Artwork slots a game can have.
    ArtSlot { Icon => "icon", Capsule => "capsule", Hero => "hero", Logo => "logo", Header => "header", Video => "video" }
}

string_enum! {
    /// Wine prefix layout.
    PrefixArch { Win64 => "win64", Wow64 => "wow64", Win32 => "win32" }
}

/// A runner found on this machine (or added by the user).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerRecord {
    pub kind: RunnerKind,
    pub name: String,
    pub version: Option<String>,
    pub path: std::path::PathBuf,
    pub detected: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_every_variant() {
        for k in RunnerKind::ALL {
            assert_eq!(k.as_str().parse::<RunnerKind>().unwrap(), *k);
        }
        for c in Category::ALL {
            assert_eq!(c.as_str().parse::<Category>().unwrap(), *c);
        }
    }

    #[test]
    fn rejects_unknown() {
        let err = "proton".parse::<RunnerKind>().unwrap_err();
        assert_eq!(err.kind, "RunnerKind");
    }
}
