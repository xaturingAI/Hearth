//! Prints the version Hearth reads from each plugin's description:
//! `loot_ver <Data dir> <plugins...>` ("-" when there is none).
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let data = std::path::PathBuf::from(&a[0]);
    for p in &a[1..] {
        let v = hearth_mods::plugins::read_header(&data.join(p)).ok().and_then(|h| h.description).and_then(|d| hearth_mods::loot::description_version(&d));
        println!("{}", v.unwrap_or_else(|| "-".into()));
    }
}
