//! abi: Hearth's steamclient.so called by a real C++ program (clang++),
//! with a real session file read through the production path
//! (`$HEARTH_STEAMCLIENT_SESSION`, mode 0600, `session::load`). Skips (with
//! a message) only when no C++ compiler exists.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A fresh build of the library (its own target folder, so this test never
/// runs against a stale `libhearth_steamclient.so` and never waits on the
/// workspace's build lock).
fn library() -> PathBuf {
    let target = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("abi-target");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .args(["build", "--quiet", "--lib", "-p", "hearth-steamclient", "--target-dir"])
        .arg(&target)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(out.status.success(), "building the library: {}", String::from_utf8_lossy(&out.stderr));
    let p = target.join("debug").join("libhearth_steamclient.so");
    assert!(p.is_file(), "{} missing", p.display());
    p
}

#[test]
fn cpp_caller_agrees_with_hearth() {
    let cxx = ["clang++", "c++"].into_iter().find(|c| Command::new(c).arg("--version").output().is_ok_and(|o| o.status.success()));
    let Some(cxx) = cxx else {
        eprintln!("SKIP: no C++ compiler");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/abi");
    let exe = dir.path().join("abi");
    let out = Command::new(cxx).args(["-std=c++17", "-O1", "-Wall", "-Wno-pragma-once-outside-header", "-o"]).arg(&exe).arg(here.join("abi.cpp")).arg(format!("-I{}", here.display())).output().unwrap();
    assert!(out.status.success(), "compile: {}", String::from_utf8_lossy(&out.stderr));
    let session = dir.path().join("abi.session");
    std::fs::write(
        &session,
        "appid=4242\nsteam_id=76561198000004242\nowned=4242\nlanguage=english\nlanguages=english\ncountry=US\ninstall_dir=/games/Abi Test\nbuild_id=7\nonline=1\n",
    )
    .unwrap();
    std::fs::set_permissions(&session, std::fs::Permissions::from_mode(0o600)).unwrap();
    let log = dir.path().join("abi.log");
    let lib = library();
    let run = |session: &Path| {
        Command::new(&exe)
            .args([lib.to_str().unwrap(), "4242", "76561198000004242"])
            .env("HEARTH_STEAMCLIENT_SESSION", session)
            .env("HEARTH_STEAMCLIENT_LOG", &log)
            .output()
            .unwrap()
    };
    let out = run(&session);
    assert!(out.status.success(), "abi failed:\n{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let text = std::fs::read_to_string(&log).unwrap();
    // Slots after a destructor are the right methods.
    for want in ["Call STEAMHTMLSURFACE_INTERFACE_VERSION_005::Init", "Call SteamNetworkingUtils004::SteamNetworkingIdentity_ParseString", "Call SteamNetworkingUtils004::GetLocalTimestamp", "Call SteamInput006::GetMotionData", "Call STEAMMUSIC_INTERFACE_VERSION001::GetVolume"] {
        let got = text.lines().filter_map(hearth_steamclient::parse_line).any(|(f, a)| format!("{f} {}", a.unwrap_or_default()) == want);
        assert!(got, "missing {want:?} in\n{text}");
    }
    // A session file others can read is not trusted: nothing owned.
    std::fs::set_permissions(&session, std::fs::Permissions::from_mode(0o644)).unwrap();
    let out = run(&session);
    assert!(!out.status.success(), "a 0644 session file was trusted");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("BIsSubscribed") && err.contains("GetSteamID"), "{err}");
}
