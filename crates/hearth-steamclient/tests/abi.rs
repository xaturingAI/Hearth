//! abi: Hearth's steamclient.so called by a real C++ program (clang++),
//! with a real session file read through the production path
//! (`$HEARTH_STEAMCLIENT_SESSION`, mode 0600, `session::load`) and a live
//! link (`$HEARTH_STEAMCLIENT_LINK`) answered here in the wire format Hearth
//! speaks. Skips (with a message) only when no C++ compiler exists.

use hearth_steamclient::userstats::{self, Ach, Kind, Stat, Table};
use std::ffi::CString;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};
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

fn table() -> Table {
    let c = |s: &str| CString::new(s).unwrap();
    Table {
        crc: 77,
        stats: vec![
            Stat { id: 1, kind: Kind::Int, name: c("DEATHS"), value: 5, stored: 5 },
            Stat { id: 2, kind: Kind::Float, name: c("PLAYTIME"), value: 1.5f32.to_bits(), stored: 1.5f32.to_bits() },
            Stat { id: 3, kind: Kind::Block, name: c(""), value: 0b001, stored: 0b001 },
        ],
        achs: vec![
            Ach { stat: 3, bit: 0, name: c("ACH_START"), unlock_time: 1_700_000_000, hidden: false, display: c("Start"), desc: c("Begin") },
            Ach { stat: 3, bit: 2, name: c("ACH_END"), unlock_time: 0, hidden: true, display: c("End"), desc: c("Finish") },
        ],
    }
}

/// A link server answering like Hearth: hello, stats, store (recorded).
fn link_server(path: &Path) -> Arc<Mutex<Vec<String>>> {
    let l = std::os::unix::net::UnixListener::bind(path).unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s2 = seen.clone();
    std::thread::spawn(move || {
        for c in l.incoming() {
            let Ok(mut c) = c else { return };
            let mut line = String::new();
            if BufReader::new(c.try_clone().unwrap()).read_line(&mut line).is_err() {
                continue;
            }
            s2.lock().unwrap().push(line.clone());
            let answer = match line.as_str() {
                "hello\n" => "hello\t1\nend\n".to_owned(),
                "stats\n" => table().encode(1),
                l if l.starts_with("store\t") => userstats::encode_stored(1, 78, &[]),
                _ => "error\tunknown request\nend\n".to_owned(),
            };
            let _ = c.write_all(answer.as_bytes());
        }
    });
    seen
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
        "appid=4242\nsteam_id=76561198000004242\nowned=4242\nlanguage=english\nlanguages=english\ncountry=US\ninstall_dir=/games/Abi Test\nbuild_id=7\nonline=1\npersona_name=Abi Tester\n",
    )
    .unwrap();
    std::fs::set_permissions(&session, std::fs::Permissions::from_mode(0o600)).unwrap();
    let log = dir.path().join("abi.log");
    let lib = library();
    let sock = dir.path().join("link.sock");
    let seen = link_server(&sock);
    let run = |session: &Path, link: bool| {
        let mut cmd = Command::new(&exe);
        cmd.args([lib.to_str().unwrap(), "4242", "76561198000004242"]).env("HEARTH_STEAMCLIENT_SESSION", session).env("HEARTH_STEAMCLIENT_LOG", &log);
        if link {
            cmd.arg("link").env("HEARTH_STEAMCLIENT_LINK", &sock);
        }
        cmd.output().unwrap()
    };
    // No link: nothing from Valve, not logged on.
    let out = run(&session, false);
    assert!(out.status.success(), "abi (no link) failed:\n{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let out = run(&session, true);
    assert!(out.status.success(), "abi failed:\n{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    // The store sent exactly the game's changes with Valve's crc.
    let sent = seen.lock().unwrap().clone();
    assert!(sent.contains(&userstats::store_line(77, &[(2, 2.75f32.to_bits()), (3, 0b101)])), "store lines: {sent:?}");
    let text = std::fs::read_to_string(&log).unwrap();
    // Slots after a destructor are the right methods.
    for want in ["Call STEAMHTMLSURFACE_INTERFACE_VERSION_005::Init", "Call SteamNetworkingUtils004::SteamNetworkingIdentity_ParseString", "Call SteamNetworkingUtils004::GetLocalTimestamp", "Call SteamInput006::GetMotionData", "Call STEAMMUSIC_INTERFACE_VERSION001::GetVolume"] {
        let got = text.lines().filter_map(hearth_steamclient::parse_line).any(|(f, a)| format!("{f} {}", a.unwrap_or_default()) == want);
        assert!(got, "missing {want:?} in\n{text}");
    }
    // A session file others can read is not trusted: nothing owned.
    std::fs::set_permissions(&session, std::fs::Permissions::from_mode(0o644)).unwrap();
    let out = run(&session, false);
    assert!(!out.status.success(), "a 0644 session file was trusted");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("BIsSubscribed") && err.contains("GetSteamID"), "{err}");
}
