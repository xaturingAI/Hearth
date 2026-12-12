//! Read-only check of Hearth's sorter on a real game folder:
//! `cargo run -p hearth-mods --release --example loot_check -- <masterlist.yaml> <prelude.yaml> <Data dir> [base plugins...]`
//! Lists the plugins in Data (base plugins first, then the rest by name),
//! sorts them with the masterlist and prints the report. Writes nothing.
use hearth_mods::{loot, plugins};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let t = std::time::Instant::now();
    let ml = std::fs::read_to_string(&a[0]).unwrap();
    let pre = std::fs::read_to_string(&a[1]).unwrap();
    let meta = loot::masterlist::Metadata::parse(&ml, Some(&pre)).unwrap();
    println!("masterlist: {} plugin entries, {} groups, parsed in {:?}", meta.plugins.len(), meta.groups.len(), t.elapsed());
    let data = std::path::PathBuf::from(&a[2]);
    let base: Vec<String> = a[3..].to_vec();
    let mut rest: Vec<String> = std::fs::read_dir(&data).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| { let l = n.to_ascii_lowercase(); (l.ends_with(".esp") || l.ends_with(".esm") || l.ends_with(".esl")) && !base.iter().any(|b| b.eq_ignore_ascii_case(n)) }).collect();
    rest.sort();
    let order: Vec<String> = base.iter().filter(|b| data.join(b).exists()).cloned().chain(rest).collect();
    let fixed = base.iter().filter(|b| data.join(b).exists()).count();
    // Read-only check of the archive reader on every BSA/BA2 in Data.
    let files: Vec<String> = std::fs::read_dir(&data).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    for f in files.iter().filter(|f| { let l = f.to_ascii_lowercase(); l.ends_with(".bsa") || l.ends_with(".ba2") }) {
        let t = std::time::Instant::now();
        match hearth_mods::archives::read_paths(&data.join(f)) {
            Ok(p) => println!("archive {f}: {} assets in {:?} (first: {})", p.len(), t.elapsed(), p.first().map(String::as_str).unwrap_or("-")),
            Err(e) => println!("archive {f}: {e}"),
        }
    }
    let t = std::time::Instant::now();
    let pd: Vec<loot::PluginData> = order.iter().enumerate().map(|(i, p)| {
        let path = data.join(p);
        let header = plugins::read_header(&path).ok();
        let records = if i < fixed { None } else { header.as_ref().and_then(|h| plugins::read_records(&path, p, h).ok()) };
        let assets: Vec<u64> = if i < fixed { Vec::new() } else {
            hearth_mods::archives::loaded_by(p, &files, hearth_mods::archives::ArchiveRule::Skyrim).iter()
                .filter_map(|a| hearth_mods::archives::read_paths(&data.join(a)).ok()).flatten().map(|x| loot::asset_key(&x)).collect()
        };
        if !assets.is_empty() { println!("{p} loads {} assets from its archives", assets.len()); }
        loot::PluginData { name: p.clone(), header, records, assets: (!assets.is_empty()).then_some(assets) }
    }).collect();
    let headers = pd.iter().filter_map(|d| Some((d.name.to_ascii_lowercase(), d.header.clone()?))).collect();
    let env = loot::GameEnv::new(&data, &order, headers);
    let r = loot::sort(&order, fixed, &pd, &meta, &env);
    println!("sorted {} plugins in {:?}, moved {}, cycle {:?}", order.len(), t.elapsed(), r.moved, r.cycle);
    for (i, p) in r.order.iter().enumerate() { println!("  {i:3} {p}  [{}]", r.groups.get(p).map(String::as_str).unwrap_or("")); }
    for n in &r.notes { println!("{:?} {}: {}", n.level, n.plugin.as_deref().unwrap_or("-"), n.text); }
    println!("--- report text (Copy report) ---\n{}", loot::report_text(&r));
    for (p, o) in &r.overlaps { println!("conflicts {p}: {}", o.join(", ")); }
    for (p, y) in &r.metadata { println!("--- metadata {p} ---\n{y}"); }
    let rss = std::process::Command::new("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    println!("rss {rss} KB");
}
