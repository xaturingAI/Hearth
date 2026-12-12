//! Hearth's condition results for a differential test against libloot:
//! `loot_cond <game Data dir> <active plugins...>`, one condition per line
//! on stdin; prints `true`, `false` or `ERROR <why>` per line.
use hearth_mods::{loot, plugins};
use std::collections::HashMap;
use std::io::BufRead;
use std::path::PathBuf;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let data = PathBuf::from(&a[0]);
    let active: Vec<String> = a[1..].to_vec();
    let mut headers = HashMap::new();
    for e in std::fs::read_dir(&data).unwrap().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if let Ok(h) = plugins::read_header(&e.path()) {
            headers.insert(n.to_ascii_lowercase(), h);
        }
    }
    let env = loot::GameEnv::new(&data, &active, headers);
    for line in std::io::stdin().lock().lines() {
        let c = line.unwrap();
        match loot::condition::parse(&c) {
            Err(e) => println!("ERROR {e}"),
            Ok(expr) => match loot::condition::eval(&expr, &env) {
                Some(b) => println!("{b}"),
                None => println!("ERROR cannot evaluate"),
            },
        }
    }
}
