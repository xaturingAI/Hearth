//! Hearth's sort for the same inputs as the libloot comparison harness:
//! `loot_compare <appid> <game_path> <masterlist|-> <userlist|-> <current order...>`
//! Prints the sorted order (or "ERROR ..." on a rule cycle).
use hearth_mods::{loadorder, loot};
use std::path::PathBuf;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let appid: u32 = a[0].parse().unwrap();
    let def = loadorder::game(appid).expect("known game");
    let game = PathBuf::from(&a[1]);
    let data = game.join(def.data);
    let mut meta = match a[2].as_str() {
        "-" => loot::masterlist::Metadata::default(),
        p => {
            let pre = std::env::var_os("LOOT_PRELUDE").map(|x| std::fs::read_to_string(x).unwrap());
            loot::masterlist::Metadata::parse(&std::fs::read_to_string(p).unwrap(), pre.as_deref()).unwrap()
        }
    };
    if a[3] != "-" {
        meta.add_user(&loot::masterlist::Metadata::parse(&std::fs::read_to_string(&a[3]).unwrap(), None).unwrap());
    }
    let given: Vec<String> = a[4..].to_vec();
    let layout = hearth_mods::GameLayout::for_game(&game, Some(appid), None);
    // As the app does: the base game and the Creation Club plugins the
    // game loads by itself first, in the game's own order, fixed.
    let head: Vec<String> = layout.present_base().into_iter().chain(layout.implicit_plugins()).filter(|b| given.iter().any(|o| o.eq_ignore_ascii_case(b))).collect();
    let fixed = head.len();
    let order: Vec<String> = head.iter().cloned().chain(given.iter().filter(|o| !head.iter().any(|h| h.eq_ignore_ascii_case(o))).cloned()).collect();
    let (pd, data_notes) = hearth_mods::plugin_data(&layout, &order, fixed);
    let headers = pd.iter().filter_map(|d| Some((d.name.to_ascii_lowercase(), d.header.clone()?))).collect();
    let env = loot::GameEnv::new(&data, &order, headers).masters_by_extension(def.method.masters_by_extension()).starfield(appid == loadorder::STARFIELD);
    let r = loot::sort(&order, fixed, &pd, &meta, &env);
    for n in data_notes {
        eprintln!("note: {}", n.text);
    }
    match r.cycle {
        Some(c) => println!("ERROR {c}"),
        None => println!("{}", r.order.join("\n")),
    }
}
