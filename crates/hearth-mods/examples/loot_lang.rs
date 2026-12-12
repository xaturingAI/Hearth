//! The text Hearth picks for each general message of a masterlist in a
//! language: `loot_lang <masterlist> <language>` ("-" when none).
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    hearth_mods::loot::masterlist::set_language(&a[1]);
    let m = hearth_mods::loot::masterlist::Metadata::parse(&std::fs::read_to_string(&a[0]).unwrap(), None).unwrap();
    for g in &m.globals {
        println!("{}", g.md.clone().unwrap_or_else(|| g.text.clone()));
    }
}
