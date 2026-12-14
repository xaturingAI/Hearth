//! Live check of hearth-audio against the running sound server:
//! `cargo run -p hearth-audio --example audio_check -- [status|sounds <theme dir>|music <file> <secs>|mic <secs>]`
use hearth_audio::{Engine, Pack, Sfx, Source, server};
use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let what = args.first().map(String::as_str).unwrap_or("status");
    let s = server::status();
    println!("server: {} | output {:?} vol {:?} muted {} | input {:?} vol {:?}", s.kind.label(), s.output_device().map(|d| d.label()), s.volume, s.muted, s.input_device().map(|d| d.label()), s.in_volume);
    for d in &s.outputs {
        println!("  out {} = {} ({:?})", d.id, d.label(), d.dsp);
    }
    for d in &s.inputs {
        println!("  in  {} = {}", d.id, d.label());
    }
    if what == "status" {
        return;
    }
    if what.starts_with("eq") {
        return eq_only(what, &args);
    }
    let e = Engine::start(false);
    std::thread::sleep(Duration::from_millis(300));
    match what {
        "sounds" => {
            let dir = std::path::PathBuf::from(&args[1]);
            let p = Pack::load(|x| Some(Source::File(dir.join(format!("{}.wav", x.name())))));
            println!("pack: {} sounds, problems {:?}", p.len(), p.problems);
            e.set_ui_volume(0.5);
            e.set_pack(p.into());
            for x in Sfx::ALL {
                e.play(x);
                std::thread::sleep(Duration::from_millis(450));
            }
            e.test_speakers();
            std::thread::sleep(Duration::from_millis(1400));
        }
        "music" => {
            e.set_music_volume(0.3);
            e.set_music(vec![Source::File(args[1].clone().into())]);
            let secs: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(5);
            std::thread::sleep(Duration::from_secs(secs));
            println!("now playing: {:?}, problem {:?}", e.live.now_playing(), e.live.problem());
            e.hold_music(true);
            std::thread::sleep(Duration::from_millis(1200));
        }
        "mic" => {
            e.set_mic(true, false);
            let secs: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(3);
            for _ in 0..secs * 4 {
                std::thread::sleep(Duration::from_millis(250));
                println!("mic open {} level {:.4} heard {} problem {:?}", e.live.mic_open(), e.live.level(), e.live.heard(), e.live.problem());
            }
            e.set_mic(false, false);
        }
        _ => {}
    }
    println!("problem: {:?}", e.live.problem());
}

fn eq_only(what: &str, args: &[String]) {
    if what == "eq" {
        let conf = std::path::PathBuf::from(&args[1]);
        let gains: Vec<i8> = args[2].split(',').filter_map(|x| x.parse().ok()).collect();
        let g = [gains[0], gains[1], gains[2], gains[3], gains[4]];
        println!("apply {g:?}: {:?}, node {:?}", hearth_audio::eq::apply(&g, &conf), hearth_audio::eq::node_id());
    } else {
        hearth_audio::eq::stop();
        std::thread::sleep(Duration::from_millis(500));
        println!("stopped, node {:?}", hearth_audio::eq::node_id());
    }
}
