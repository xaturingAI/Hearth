//! Live check of the content pipeline.
//! check:   content_probe <account> <appid> <library>          (read-only: compares chunks on disk)
//! install: content_probe <account> <appid> <library> install  (downloads into <library>)

use hearth_steam::content::{format, install};
use hearth_steam::{SteamAuth, appinfo};
use std::os::unix::fs::FileExt;
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (account, appid, library) = (&a[0], a[1].parse::<u32>()?, std::path::PathBuf::from(&a[2]));
    let paths = hearth_core::Paths::for_user().ok_or("no home")?;
    let (store, _) = hearth_secrets::open_default(&paths.data_dir.join("secrets"))?;
    let conn = SteamAuth::new(Arc::from(store)).session(account).await?;
    let info = appinfo::fetch(&conn, &[appid]).await?.pop().ok_or("no app info")?;
    let cdn = install::Cdn::discover(&conn).await?;
    let t = std::time::Instant::now();
    let plan = install::prepare(&conn, &cdn, &info, &library, "english", &|_| false).await?;
    println!("{}: {} depots, {} files, {:.1} MB on disk, {:.1} MB download, manifests in {:?}",
        plan.name, plan.depots.len(), plan.depots.iter().map(|(m, _)| m.files.len()).sum::<usize>(),
        plan.size() as f64 / 1e6, plan.download() as f64 / 1e6, t.elapsed());
    for (m, _) in &plan.depots {
        for f in m.files.iter().take(3) { println!("  {} {} bytes {} chunks", f.name, f.size, f.chunks.len()); }
    }
    if a.get(3).map(String::as_str) == Some("install") {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let printer = tokio::spawn(async move {
            let mut last = 0;
            while let Some(p) = rx.recv().await {
                if let install::Progress::Working { done, total, downloaded } = p {
                    let pct = done * 100 / total.max(1);
                    if pct >= last + 10 { println!("  {pct}% ({:.1} MB fetched)", downloaded as f64 / 1e6); last = pct; }
                }
            }
        });
        let t = std::time::Instant::now();
        let got = install::run(&plan, &cdn, tx, install::Cancel::default(), &hearth_core::pace::Pace::unlimited(8)).await?;
        let _ = printer.await;
        println!("installed: {:.1} MB fetched in {:?}", got as f64 / 1e6, t.elapsed());
        return Ok(());
    }
    let (mut ok, mut bad, mut missing) = (0u64, 0u64, 0u64);
    for (m, _) in &plan.depots {
        for f in &m.files {
            let Ok(file) = std::fs::File::open(plan.install_dir.join(&f.name)) else { missing += f.chunks.len() as u64; continue };
            for c in &f.chunks {
                let mut buf = vec![0u8; c.size as usize];
                if file.read_exact_at(&mut buf, c.offset).is_ok() && format::sha1(&buf) == c.sha { ok += 1 } else { bad += 1 }
            }
        }
    }
    println!("chunks on disk: {ok} match (by SHA-1), {bad} differ, {missing} in missing files");
    Ok(())
}
