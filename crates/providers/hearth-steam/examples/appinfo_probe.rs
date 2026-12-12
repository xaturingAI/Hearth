//! Live check: PICS app info for a few appids of the saved account.
//! `cargo run -p hearth-steam --example appinfo_probe -- <account> <appid>...`

use hearth_steam::{SteamAuth, appinfo};
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let account = args.next().ok_or("usage: appinfo_probe <account> <appid>...")?;
    let ids: Vec<u32> = args.filter_map(|a| a.parse().ok()).collect();
    let paths = hearth_core::Paths::for_user().ok_or("no home")?;
    let (store, _) = hearth_secrets::open_default(&paths.data_dir.join("secrets"))?;
    let conn = SteamAuth::new(Arc::from(store)).session(&account).await?;
    for a in appinfo::fetch(&conn, &ids).await? {
        println!("{} {:?} type={} dir={:?} build={:?} change={}", a.appid, a.name, a.kind, a.install_dir, a.public_build, a.change_number);
        for l in a.windows_launches() {
            println!("  launch {:?} args={:?} wd={:?} arch={}", l.executable, l.arguments, l.working_dir, l.osarch);
        }
        for d in a.windows_depots("english", &|_| false) {
            let _ = d.dlc_app;
            println!("  depot {} manifest={:?} size={:?} download={:?}", d.id, d.manifest, d.size, d.download);
        }
    }
    Ok(())
}
