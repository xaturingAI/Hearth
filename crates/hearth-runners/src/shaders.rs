//! Shader pre-compiling: Hearth's own version of Steam's "shader pre-caching".
//!
//! proton-cachyos on FreeBSD (files/proton/patch-proton) gives every game:
//! - a persistent GPU-driver cache in its shader dir (`nvidiav1/`, Mesa and
//!   DXVK/VKD3D caches; `PROTON_LOCAL_SHADER_CACHE`), and
//! - when graphics/fossilize is installed, a recording of every Vulkan
//!   pipeline the game creates: `fozpipelinesv6/freebsd_pipeline_cache.*.foz`.
//!
//! A GPU driver update throws the driver cache away, so the next launch
//! compiles everything again during loading (minutes on a 4-core laptop).
//! Before such a launch Hearth replays the recordings with `fossilize-replay`
//! using the same cache settings as the game, so the cache is warm again.
//! The driver that was last replayed for is remembered in [`STATE_FILE`].
//!
//! Steam's own downloaded `.foz` files are not used: they are recorded on
//! specific GPU classes (Silent Hill f's NVIDIA bucket needs bindless UBOs;
//! a GTX 1060 can use 37 of its 11,894 pipelines). See PLAN.md 30-32.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Installed by graphics/fossilize.
pub const FOSSILIZE_REPLAY: &str = "/usr/local/bin/fossilize-replay";
/// Recordings live here, inside a game's shader dir (same name as Steam's).
pub const FOZ_DIR: &str = "fozpipelinesv6";
/// File name prefix the Proton patch records under.
pub const RECORD_PREFIX: &str = "freebsd_pipeline_cache.";
/// Remembers the driver fingerprint of the last replay.
pub const STATE_FILE: &str = "hearth-precompiled";
/// NVIDIA cache file name, as in protonfixes' setup_local_shader_cache.
pub const NVIDIA_APP_NAME: &str = "steamapp_shader_cache";

/// The shader dir of a Steam game: `<steamapps>/shadercache/<appid>`
/// (shared by Steam launches and Hearth launches).
pub fn steam_shader_dir(steamapps: &Path, appid: u32) -> PathBuf {
    steamapps.join("shadercache").join(appid.to_string())
}

/// The shader dir of a non-Steam game: Proton's fallback,
/// `<compat dir>/shadercache`.
pub fn compat_shader_dir(compat_dir: &Path) -> PathBuf {
    compat_dir.join("shadercache")
}

/// The game's pipeline recordings, sorted.
pub fn recordings(shader_dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(shader_dir.join(FOZ_DIR)) else {
        return Vec::new();
    };
    let mut v: Vec<PathBuf> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(RECORD_PREFIX) && n.ends_with(".foz"))
        })
        .collect();
    v.sort();
    v
}

/// Identifies the installed GPU drivers: the NVIDIA kernel module's version
/// string (if loaded) and every Vulkan driver library's modification time.
/// Changes whenever a driver package is updated. `None` if no driver found.
pub fn driver_fingerprint() -> Option<String> {
    let mut parts = Vec::new();
    if let Some(v) = hearth_platform::os::sysctl_string("hw.nvidia.version") {
        parts.push(v.trim().to_string());
    }
    for dir in ["/usr/local/share/vulkan/icd.d", "/usr/share/vulkan/icd.d"] {
        let Ok(rd) = std::fs::read_dir(dir) else { continue };
        let mut icds: Vec<PathBuf> = rd.filter_map(Result::ok).map(|e| e.path()).collect();
        icds.sort();
        for icd in icds {
            if let Some(lib) = icd_library(&icd) {
                let mtime = std::fs::metadata(&lib)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                parts.push(format!("{}@{mtime}", lib.display()));
            }
        }
    }
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// The library an ICD manifest points to, resolved like the loader does for
/// a bare name (system library dirs).
fn icd_library(manifest: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(manifest).ok()?;
    // "library_path": "<value>" — no JSON crate needed for one string field.
    let after = &text[text.find("\"library_path\"")? + "\"library_path\"".len()..];
    let start = after.find('"')? + 1;
    let len = after[start..].find('"')?;
    let lib = PathBuf::from(&after[start..start + len]);
    if lib.is_absolute() {
        return Some(lib);
    }
    if lib.components().count() > 1 {
        return manifest.parent().map(|d| d.join(&lib));
    }
    ["/usr/local/lib", "/usr/lib"].iter().map(|d| Path::new(d).join(&lib)).find(|p| p.exists())
}

/// Should Hearth replay before launching? True when the game has recordings
/// and the drivers changed since the last replay (or it never ran).
pub fn needs_precompile(shader_dir: &Path, fingerprint: &str) -> bool {
    if recordings(shader_dir).is_empty() {
        return false;
    }
    std::fs::read_to_string(shader_dir.join(STATE_FILE)).map_or(true, |s| s != fingerprint)
}

/// Records that the cache is warm for these drivers.
pub fn mark_precompiled(shader_dir: &Path, fingerprint: &str) -> std::io::Result<()> {
    std::fs::write(shader_dir.join(STATE_FILE), fingerprint)
}

/// The replay command: fills the same caches the game reads (same variables
/// and values as protonfixes' setup_local_shader_cache, and the same GPU
/// choice as the Proton patch). `None` without recordings.
///
/// `threads`: compile threads; leave the machine usable (e.g. cores - 2).
pub fn precompile_command(shader_dir: &Path, replay_bin: &Path, threads: usize) -> Option<Command> {
    let recs = recordings(shader_dir);
    if recs.is_empty() {
        return None;
    }
    let mut cmd = Command::new(replay_bin);
    cmd.arg("--master-process")
        .arg("--progress")
        .arg("--num-threads")
        .arg(threads.max(1).to_string())
        .args(&recs);
    cmd.env("__GL_SHADER_DISK_CACHE_PATH", shader_dir.join("nvidiav1"))
        .env("__GL_SHADER_DISK_CACHE_APP_NAME", NVIDIA_APP_NAME)
        .env("__GL_SHADER_DISK_CACHE_SIZE", "10737418240")
        .env("MESA_SHADER_CACHE_DIR", shader_dir)
        .env("MESA_SHADER_CACHE_MAX_SIZE", "10G")
        .env("MESA_DISK_CACHE_SINGLE_FILE", "1")
        // The replayer must not record itself.
        .env_remove("FOSSILIZE");
    let nv_icd = Path::new("/usr/local/share/vulkan/icd.d/nvidia_icd.json");
    // hw.nvidia.version exists exactly when nvidia.ko is loaded (its module
    // is named "vgapci/nvidia", so modfind("nvidia") would not find it).
    if nv_icd.exists() && hearth_platform::os::sysctl_string("hw.nvidia.version").is_some() {
        cmd.env("VK_DRIVER_FILES", nv_icd);
    }
    Some(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_only_our_recordings() {
        let d = tempfile::tempdir().unwrap();
        let foz = d.path().join(FOZ_DIR);
        std::fs::create_dir_all(foz.join("steamapprun_pipeline_cache.x")).unwrap();
        for n in ["freebsd_pipeline_cache.ab.2.foz", "freebsd_pipeline_cache.ab.1.foz", "steam_pipeline_cache.foz", "freebsd_pipeline_cache.txt"] {
            std::fs::write(foz.join(n), "").unwrap();
        }
        let r: Vec<String> = recordings(d.path()).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(r, ["freebsd_pipeline_cache.ab.1.foz", "freebsd_pipeline_cache.ab.2.foz"]);
    }

    #[test]
    fn precompiles_once_per_driver() {
        let d = tempfile::tempdir().unwrap();
        // No recordings: nothing to do, no command.
        assert!(!needs_precompile(d.path(), "drv1"));
        assert!(precompile_command(d.path(), Path::new(FOSSILIZE_REPLAY), 4).is_none());
        std::fs::create_dir_all(d.path().join(FOZ_DIR)).unwrap();
        std::fs::write(d.path().join(FOZ_DIR).join("freebsd_pipeline_cache.ab.1.foz"), "").unwrap();
        assert!(needs_precompile(d.path(), "drv1"));
        mark_precompiled(d.path(), "drv1").unwrap();
        assert!(!needs_precompile(d.path(), "drv1"));
        // Driver update.
        assert!(needs_precompile(d.path(), "drv2"));
    }

    #[test]
    fn command_matches_the_games_cache() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(FOZ_DIR)).unwrap();
        std::fs::write(d.path().join(FOZ_DIR).join("freebsd_pipeline_cache.ab.1.foz"), "").unwrap();
        let cmd = precompile_command(d.path(), Path::new("/x/fossilize-replay"), 0).unwrap();
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(&args[..4], ["--master-process", "--progress", "--num-threads", "1"]);
        assert!(args[4].ends_with("freebsd_pipeline_cache.ab.1.foz"));
        let env = |k: &str| cmd.get_envs().find(|(ek, _)| *ek == k).and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()));
        assert_eq!(env("__GL_SHADER_DISK_CACHE_PATH"), Some(d.path().join("nvidiav1").to_string_lossy().into_owned()));
        assert_eq!(env("__GL_SHADER_DISK_CACHE_APP_NAME").as_deref(), Some(NVIDIA_APP_NAME));
        // FOSSILIZE is removed (a removal shows up as a None value).
        assert!(cmd.get_envs().any(|(k, v)| k == "FOSSILIZE" && v.is_none()));
    }

    #[test]
    fn reads_icd_library_paths() {
        let d = tempfile::tempdir().unwrap();
        let m = d.path().join("x_icd.json");
        std::fs::write(&m, r#"{ "ICD": { "library_path": "/abs/libx.so", "api_version": "1.4" } }"#).unwrap();
        assert_eq!(icd_library(&m), Some(PathBuf::from("/abs/libx.so")));
        std::fs::write(&m, r#"{"ICD":{"library_path":"./rel/liby.so"}}"#).unwrap();
        assert_eq!(icd_library(&m), Some(d.path().join("./rel/liby.so")));
    }
}
