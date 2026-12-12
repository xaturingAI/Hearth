use super::*;
use crate::plugins::fake_plugin_with;

struct Game {
    _t: tempfile::TempDir,
    data: PathBuf,
}

/// A game folder with `Data/` plugins: (name, flags, masters, records).
fn game(plugins: &[(&str, u32, &[&str], &[u32])]) -> Game {
    let t = tempfile::tempdir().unwrap();
    let data = t.path().join("Data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(t.path().join("SkyrimSE.exe"), b"MZ").unwrap();
    for (name, flags, masters, recs) in plugins {
        fake_plugin_with(&data.join(name), *flags, masters, None, recs, false);
    }
    Game { _t: t, data }
}

fn run(g: &Game, order: &[&str], fixed: usize, meta: &Metadata) -> Report {
    let order: Vec<String> = order.iter().map(|s| s.to_string()).collect();
    let data: Vec<PluginData> = order
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let path = g.data.join(p);
            let header = plugins::read_header(&path).ok();
            // Like the app: the fixed base game's records are not read.
            let records = if i < fixed { None } else { header.as_ref().and_then(|h| plugins::read_records(&path, p, h).ok()) };
            let files: Vec<String> = std::fs::read_dir(&g.data).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            let assets = crate::archives::loaded_by(p, &files, crate::archives::ArchiveRule::Skyrim)
                .iter()
                .filter_map(|a| crate::archives::read_paths(&g.data.join(a)).ok())
                .flatten()
                .map(|x| asset_key(&x))
                .collect::<Vec<_>>();
            PluginData { name: p.clone(), header, records, assets: (!assets.is_empty()).then_some(assets) }
        })
        .collect();
    let headers = data.iter().filter_map(|d| Some((d.name.to_ascii_lowercase(), d.header.clone()?))).collect();
    let env = GameEnv::new(&g.data, &order, headers);
    sort(&order, fixed, &data, meta, &env)
}

const S: &[&str] = &["Skyrim.esm"];

#[test]
fn masters_rules_groups_and_overlap() {
    let g = game(&[
        ("Skyrim.esm", 1, &[], &[]),
        ("Lib.esm", 1, S, &[]),
        ("Light.esp", 0x200, S, &[]),
        ("A.esp", 0, S, &[0x0000_0010, 0x0000_0011, 0x0000_0012]),
        ("B.esp", 0, S, &[0x0000_0010]),
        ("Late.esp", 0, S, &[]),
        ("Patch.esp", 0, &["Skyrim.esm", "Lib.esm"], &[]),
    ]);
    let meta = Metadata::parse(
        "groups:\n  - name: 'Late'\n    after: ['default']\nplugins:\n  - name: 'Late.esp'\n    group: 'Late'\n  - name: 'Light.esp'\n    after: ['Patch.esp']\n",
        None,
    )
    .unwrap();
    // Current order is wrong in every way.
    let r = run(&g, &["Skyrim.esm", "Late.esp", "B.esp", "Light.esp", "Patch.esp", "A.esp", "Lib.esm"], 1, &meta);
    assert!(r.cycle.is_none());
    // Lib.esm (master) first; Late.esp (Late group) last; Light.esp after
    // Patch.esp (rule); A.esp overrides more than B.esp, so A first. A
    // plugin only moves earlier when it must (LOOT-style tie-break).
    assert_eq!(r.order, ["Skyrim.esm", "Lib.esm", "A.esp", "B.esp", "Patch.esp", "Light.esp", "Late.esp"]);
    assert_eq!(r.groups["Late.esp"], "Late");
    // Sorting the result again changes nothing.
    let again: Vec<&str> = r.order.iter().map(String::as_str).collect();
    assert_eq!(run(&g, &again, 1, &meta).moved, 0);
}

#[test]
fn user_rules_beat_overlap_and_cycles_change_nothing() {
    let g = game(&[("Skyrim.esm", 1, &[], &[]), ("A.esp", 0, S, &[0x10, 0x11]), ("B.esp", 0, S, &[0x10])]);
    // Overlap alone would put A first; the user wants A after B.
    let mut meta = Metadata::default();
    meta.add_user(&Metadata::parse("plugins:\n  - name: 'A.esp'\n    after: ['B.esp']\n", None).unwrap());
    let r = run(&g, &["Skyrim.esm", "A.esp", "B.esp"], 1, &meta);
    assert_eq!(r.order, ["Skyrim.esm", "B.esp", "A.esp"]);
    // A rule cycle: reported, order kept.
    let cyc = Metadata::parse("plugins:\n  - name: 'A.esp'\n    after: ['B.esp']\n  - name: 'B.esp'\n    after: ['A.esp']\n", None).unwrap();
    let r = run(&g, &["Skyrim.esm", "A.esp", "B.esp"], 1, &cyc);
    assert!(r.cycle.as_deref().is_some_and(|c| c.contains("A.esp") && c.contains("B.esp")), "{:?}", r.cycle);
    assert_eq!(r.order, ["Skyrim.esm", "A.esp", "B.esp"]);
}

#[test]
fn messages_requirements_incompatibilities_and_dirty_plugins() {
    let g = game(&[("Skyrim.esm", 1, &[], &[]), ("A.esp", 0, &["Skyrim.esm", "Gone.esm"], &[]), ("B.esp", 0, S, &[])]);
    let crc = {
        let mut h = crc32fast::Hasher::new();
        h.update(&std::fs::read(g.data.join("B.esp")).unwrap());
        h.finalize()
    };
    let ml = format!(
        r#"globals:
  - type: say
    content: 'Hello'
    condition: 'file("../SkyrimSE.exe")'
plugins:
  - name: 'A.esp'
    req: [ {{ name: 'SkyUI_SE.esp', display: '[SkyUI](https://x)' }} ]
    inc: [ 'B.esp' ]
    msg:
      - type: warn
        content: 'Only with B'
        condition: 'active("B.esp")'
      - type: say
        content: 'Never shown'
        condition: 'file("Nope.esp")'
  - name: '[Bb]\.esp'
    dirty:
      - crc: 0x{crc:08X}
        util: 'xEdit'
        itm: 2
"#
    );
    let meta = Metadata::parse(&ml, None).unwrap();
    let r = run(&g, &["Skyrim.esm", "A.esp", "B.esp"], 1, &meta);
    let texts: Vec<&str> = r.notes.iter().map(|n| n.text.as_str()).collect();
    assert!(texts.contains(&"Hello"), "{texts:?}");
    assert!(texts.iter().any(|t| t.contains("needs Gone.esm")));
    assert!(texts.iter().any(|t| t.contains("requires SkyUI (https://x)")));
    assert!(texts.iter().any(|t| t.contains("incompatible with B.esp")));
    assert!(texts.contains(&"Only with B"));
    assert!(!texts.contains(&"Never shown"));
    assert!(texts.iter().any(|t| t.starts_with("B.esp has dirty edits (2 identical-to-master): clean it with xEdit")));
    // Errors come first.
    assert_eq!(r.notes[0].level, Level::Error);
    assert_eq!(r.count(Level::Error), 3);
}

#[test]
fn exe_versions_and_user_rule_files() {
    let t = tempfile::tempdir().unwrap();
    let exe = t.path().join("Game.exe");
    let mut b = vec![b'M', b'Z'];
    b.extend(vec![0u8; 3000]);
    b.extend([0xBD, 0x04, 0xEF, 0xFE, 0, 0, 1, 0]);
    // File 1.6.1170.0, product 1.6.1179.0.
    b.extend((1u32 << 16 | 6).to_le_bytes());
    b.extend((1170u32 << 16).to_le_bytes());
    b.extend((1u32 << 16 | 6).to_le_bytes());
    b.extend((1179u32 << 16).to_le_bytes());
    std::fs::write(&exe, b).unwrap();
    assert_eq!(pe_version(&exe), Some(("1.6.1170.0".into(), "1.6.1179.0".into())));
    assert_eq!(description_version("Legacy of the Dragonborn. Version: 5.0.24"), Some("5.0.24".into()));
    assert_eq!(description_version("Better sky v1.2"), Some("1.2".into()));
    let mut u = UserRules::default();
    u.plugins.insert("Bob's.esp".into(), UserRule { group: Some("Late".into()), after: vec!["A.esp".into()], ..UserRule::default() });
    let back = UserRules::from_metadata(&Metadata::parse(&u.to_yaml(), None).unwrap());
    assert_eq!(back, u);
    // Every kind of rule survives the file, and edits behave.
    u.edit("Bob's.esp", RuleEdit::AddReq("SkyUI_SE.esp".into()));
    u.edit("Bob's.esp", RuleEdit::AddInc("Other.esp".into()));
    u.edit("Bob's.esp", RuleEdit::AddMessage(Level::Warn, "Don't use with 'X'".into()));
    u.edit("Bob's.esp", RuleEdit::AddTag("Relev".into()));
    u.edit("Bob's.esp", RuleEdit::AddTag("-Relev".into()));
    u.edit("Bob's.esp", RuleEdit::AddDirty(parse_cleaning(0x1234ABCD, "SSEEdit 4.1.5 itm 3, udr 2 nav 0")));
    u.edit("Bob's.esp", RuleEdit::AddClean(parse_cleaning(0x0000FFFF, "SSEEdit 4.1.5")));
    let (link, name) = parse_location("https://www.nexusmods.com/skyrimspecialedition/mods/1 Bob's page").unwrap();
    u.edit("Bob's.esp", RuleEdit::AddUrl(link, name));
    u.describe_group("My Late", "Things that go last");
    u.set_group("My Late", vec!["default".into()]);
    let back = UserRules::from_metadata(&Metadata::parse(&u.to_yaml(), None).unwrap());
    assert_eq!(back, u, "{}", u.to_yaml());
    assert_eq!(u.plugins["Bob's.esp"].tags, ["-Relev"]);
    let d = &u.plugins["Bob's.esp"].dirty[0];
    assert_eq!((d.util.as_str(), d.itm, d.udr, d.nav), ("SSEEdit 4.1.5", 3, 2, 0));
    assert_eq!(u.plugins["Bob's.esp"].urls[0].1, "Bob's page");
    assert_eq!(u.groups.iter().find(|g| g.name == "My Late").unwrap().description, "Things that go last");
    // The same CRC marked clean replaces the dirty entry.
    u.edit("Bob's.esp", RuleEdit::AddClean(parse_cleaning(0x1234ABCD, "xEdit")));
    assert!(u.plugins["Bob's.esp"].dirty.is_empty() && u.plugins["Bob's.esp"].clean.len() == 2);
    assert!(parse_location("not a link").is_none());
    u.edit("Bob's.esp", RuleEdit::RemoveAfter("a.esp".into()));
    assert!(u.plugins["Bob's.esp"].after.is_empty());
    u.remove_group("Late");
    u.edit("Bob's.esp", RuleEdit::Clear);
    assert!(u.plugins.is_empty() && u.groups.len() == 1);
}

#[test]
fn crc_cache_is_used_while_the_file_is_unchanged() {
    use std::os::unix::fs::MetadataExt;
    let g = game(&[("A.esp", 0, S, &[])]);
    let p = g.data.join("A.esp");
    let md = std::fs::metadata(&p).unwrap();
    let mut cache = HashMap::new();
    cache.insert(p.to_string_lossy().to_ascii_lowercase(), (md.len(), md.mtime(), 0xDEAD_BEEF));
    let env = GameEnv::new(&g.data, &[], HashMap::new()).with_crc_cache(cache.clone());
    assert_eq!(env.crc32("A.esp"), Some(0xDEAD_BEEF));
    // A different size means the file changed: computed again.
    cache.values_mut().for_each(|v| v.0 += 1);
    let env = GameEnv::new(&g.data, &[], HashMap::new()).with_crc_cache(cache);
    assert_ne!(env.crc32("A.esp"), Some(0xDEAD_BEEF));
}

#[test]
fn asset_overlap_orders_plugins_without_shared_records() {
    let g = game(&[("Skyrim.esm", 1, &[], &[]), ("Small.esp", 0, S, &[]), ("Big.esp", 0, S, &[]), ("Other.esp", 0, S, &[])]);
    // Big's archives hold more assets; both have textures/sky.dds.
    crate::archives::fake_bsa(&g.data.join("Big.bsa"), 105, &[("meshes", &["a.nif", "b.nif"])]);
    crate::archives::fake_bsa(&g.data.join("Big - Textures.bsa"), 105, &[("textures", &["sky.dds"])]);
    crate::archives::fake_bsa(&g.data.join("Small.bsa"), 105, &[("textures", &["sky.dds"])]);
    // Other loads archives too, but shares nothing: stays where it is.
    crate::archives::fake_bsa(&g.data.join("Other.bsa"), 105, &[("meshes", &["x.nif", "y.nif", "z.nif", "w.nif"])]);
    let r = run(&g, &["Skyrim.esm", "Other.esp", "Small.esp", "Big.esp"], 1, &Metadata::default());
    assert_eq!(r.order, ["Skyrim.esm", "Other.esp", "Big.esp", "Small.esp"]);
    // Shared records with different override counts win over assets.
    let g = game(&[("Skyrim.esm", 1, &[], &[]), ("Small.esp", 0, S, &[0x10, 0x11]), ("Big.esp", 0, S, &[0x10])]);
    crate::archives::fake_bsa(&g.data.join("Big.bsa"), 105, &[("meshes", &["a.nif", "b.nif", "c.nif"])]);
    let r = run(&g, &["Skyrim.esm", "Big.esp", "Small.esp"], 1, &Metadata::default());
    assert_eq!(r.order, ["Skyrim.esm", "Small.esp", "Big.esp"]);
}

#[test]
fn bash_tags_and_older_games_masters() {
    let g = game(&[("Skyrim.esm", 1, &[], &[]), ("A.esp", 0, S, &[]), ("Fake.esm", 0, S, &[])]);
    let meta = Metadata::parse(
        "plugins:\n  - name: 'A.esp'\n    tag:\n      - Relev\n      - Delev\n      - -Delev\n      - name: Graphics\n        condition: 'file(\"Nope.esp\")'\n      - name: -Names\n        condition: 'file(\"A.esp\")'\n",
        None,
    )
    .unwrap();
    let r = run(&g, &["Skyrim.esm", "A.esp", "Fake.esm"], 1, &meta);
    assert_eq!(r.tags["A.esp"], ["Relev", "-Delev", "-Names"]);
    // Skyrim SE: .esm is a master by extension, so Fake.esm goes first.
    assert_eq!(r.order, ["Skyrim.esm", "Fake.esm", "A.esp"]);
}

#[test]
fn load_order_text_uses_game_indices() {
    let g = game(&[("Skyrim.esm", 1, &[], &[]), ("A.esp", 0, S, &[]), ("L.esp", 0x200, S, &[]), ("B.esp", 0, S, &[])]);
    let r = run(&g, &["Skyrim.esm", "A.esp", "L.esp", "B.esp"], 1, &Metadata::default());
    assert_eq!(load_order_text(&r), "00     Skyrim.esm\n01     A.esp\nFE:000 L.esp\n02     B.esp\n");
}

#[test]
fn master_needing_a_non_master_fails_the_sort() {
    let g = game(&[("Skyrim.esm", 1, &[], &[]), ("Plain.esp", 0, S, &[]), ("Bad.esm", 1, &["Skyrim.esm", "Plain.esp"], &[])]);
    let r = run(&g, &["Skyrim.esm", "Plain.esp", "Bad.esm"], 1, &Metadata::default());
    assert!(r.cycle.as_deref().is_some_and(|c| c.contains("Bad.esm is a master and depends on the non-master plugin Plain.esp")), "{:?}", r.cycle);
    assert_eq!(r.moved, 0);
    assert!(r.notes.iter().any(|n| n.plugin.as_deref() == Some("Bad.esm") && n.level == Level::Error));
}

#[test]
fn current_bash_tags_empty_plugins_and_conflicts() {
    let t = tempfile::tempdir().unwrap();
    let data = t.path().join("Data");
    std::fs::create_dir_all(&data).unwrap();
    fake_plugin_with(&data.join("Skyrim.esm"), 1, &[], None, &[], false);
    fake_plugin_with(&data.join("A.esp"), 0, S, Some("Fixes. {{BASH:Relev, Names}}"), &[0x10, 0x11], false);
    fake_plugin_with(&data.join("B.esp"), 0, S, None, &[0x10], false);
    fake_plugin_with(&data.join("C.esp"), 0, S, None, &[0x20], false);
    fake_plugin_with(&data.join("Empty.esp"), 0, S, None, &[], false);
    let g = Game { _t: t, data };
    let meta = Metadata::parse("plugins:\n  - name: 'A.esp'\n    tag: [Relev, Delev, -Names]\n", None).unwrap();
    let r = run(&g, &["Skyrim.esm", "A.esp", "B.esp", "C.esp", "Empty.esp"], 1, &meta);
    assert_eq!(r.info["A.esp"].current_tags, ["Relev", "Names"]);
    // Relev is already in the description, so only Delev is suggested.
    assert_eq!(r.tags["A.esp"], ["Delev", "-Names"]);
    assert!(r.info["Empty.esp"].empty && !r.info["A.esp"].empty);
    // A and B share a record; both change Skyrim.esm's records (ids
    // 0x10/0x11 index master 0), C only adds its own... also master 0 here.
    assert_eq!(r.overlaps["A.esp"], ["Skyrim.esm", "B.esp"]);
    assert_eq!(r.overlaps["B.esp"], ["Skyrim.esm", "A.esp"]);
    assert_eq!(r.overlaps["C.esp"], ["Skyrim.esm"]);
    assert_eq!(r.overlaps["Skyrim.esm"], ["A.esp", "B.esp", "C.esp"]);
    assert!(!r.overlaps.contains_key("Empty.esp"));
    assert_eq!(description_tags("x {{BASH:Delev,Relev,delev}} y"), ["Delev", "Relev"]);
}

#[test]
fn copied_metadata_is_valid_loot_yaml() {
    let g = game(&[("Skyrim.esm", 1, &[], &[]), ("A.esp", 0, S, &[]), ("B.esp", 0, S, &[])]);
    let ml = "plugins:\n  - name: 'A.esp'\n    group: 'default'\n    after: ['B.esp']\n    req:\n      - name: 'X.esp'\n        display: 'X'\n        condition: 'file(\"Y.esp\")'\n    msg:\n      - type: warn\n        content: 'It''s old, see [the guide](https://example.org/g)'\n        condition: 'active(\"B.esp\")'\n    tag: [Relev, -Names]\n    dirty:\n      - crc: 0x12345678\n        util: '[SSEEdit](https://example.org/sseedit)'\n        itm: 3\n    url: ['https://www.nexusmods.com/skyrimspecialedition/mods/1']\n";
    let meta = Metadata::parse(ml, None).unwrap();
    let r = run(&g, &["Skyrim.esm", "A.esp", "B.esp"], 1, &meta);
    let y = &r.metadata["A.esp"];
    // Links are copied as the masterlist writes them (markdown).
    assert!(y.contains("'[SSEEdit](https://example.org/sseedit)'") && y.contains("[the guide](https://example.org/g)"), "{y}");
    assert!(!r.metadata.contains_key("B.esp"));
    let back = Metadata::parse(&format!("plugins:\n{}", y.lines().map(|l| format!("  {l}\n")).collect::<String>()), None).unwrap();
    let a = back.for_plugin("A.esp");
    let orig = meta.for_plugin("A.esp");
    assert_eq!(a.after, orig.after);
    assert_eq!(a.req, orig.req);
    assert_eq!(a.msg, orig.msg);
    assert_eq!(a.tags, orig.tags);
    assert_eq!(a.dirty, orig.dirty);
    assert_eq!(a.urls, orig.urls);
    assert_eq!(a.group, orig.group);
}

#[test]
fn group_stages_follow_load_after() {
    let mut info = BTreeMap::new();
    for (g, after) in [("default", vec![]), ("Main", vec![]), ("Fixes", vec!["Main", "default"]), ("Late", vec!["Fixes"]), ("Loop", vec!["Loop2"]), ("Loop2", vec!["Loop"])] {
        info.insert(g.to_owned(), (String::new(), after.into_iter().map(String::from).collect::<Vec<_>>()));
    }
    let s = group_stages(&info);
    assert_eq!(s[0], ["Main", "default"]);
    assert_eq!(s[1], ["Fixes"]);
    assert_eq!(s[2], ["Late"]);
    // A cycle does not loop forever.
    assert!(s.iter().flatten().any(|g| g == "Loop"));
}
