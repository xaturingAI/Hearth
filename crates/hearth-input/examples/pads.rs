//! Controller test: prints what Hearth sees from every pad.
//! `cargo run -p hearth-input --example pads` (Ctrl+C to stop).
fn main() {
    let (tx, rx) = std::sync::mpsc::channel();
    // HEARTH_PADS_SECS=n: stop after n seconds (checks that pads are released).
    let secs = std::env::var("HEARTH_PADS_SECS").ok().and_then(|s| s.parse::<u64>().ok());
    let Some(handle) = hearth_input::spawn(move |e| tx.send(e).is_ok()) else {
        eprintln!("built without a controller backend");
        return;
    };
    if let Some(secs) = secs {
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(secs));
            drop(handle);
            std::thread::sleep(std::time::Duration::from_millis(500));
            println!("stopped");
            std::process::exit(0);
        });
    } else {
        std::mem::forget(handle);
    }
    println!("Waiting for controllers; press buttons, move the left stick.");
    for e in rx {
        println!("{e:?}");
    }
}
