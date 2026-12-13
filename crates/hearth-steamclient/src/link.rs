//! The game's side of the live link to Hearth.
//!
//! Hearth (the process that launched the game and holds the account's one
//! Steam connection) listens on a Unix socket named by
//! `$HEARTH_STEAMCLIENT_LINK`. A request is one line; the answer is a block
//! of lines ending with `end`. One connection per request.
//!
//! Requests run on one worker thread, in order, so a game's call never
//! waits on Valve: the method returns at once and the answer arrives as a
//! callback.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Largest answer read (a big game's stats are tens of KiB).
pub const MAX_ANSWER: usize = 4 << 20;

#[cfg(test)]
pub static TEST_LINK: Mutex<Option<PathBuf>> = Mutex::new(None);

fn path() -> Option<PathBuf> {
    #[cfg(test)]
    {
        return TEST_LINK.lock().unwrap_or_else(|e| e.into_inner()).clone();
    }
    #[allow(unreachable_code)]
    std::env::var_os("HEARTH_STEAMCLIENT_LINK").map(PathBuf::from)
}

/// Sends one request line and reads the answer block (with its `end`).
/// `None`: no link, Hearth not there, timeout, an answer over
/// [`MAX_ANSWER`] or cut off before `end`.
pub fn request(line: &str, timeout: Duration) -> Option<String> {
    let mut s = UnixStream::connect(path()?).ok()?;
    s.set_read_timeout(Some(timeout)).ok()?;
    s.set_write_timeout(Some(timeout)).ok()?;
    s.write_all(line.as_bytes()).ok()?;
    if !line.ends_with('\n') {
        s.write_all(b"\n").ok()?;
    }
    let mut r = BufReader::new(s);
    let mut out = String::new();
    loop {
        let mut l = String::new();
        let n = r.by_ref().take((MAX_ANSWER - out.len()) as u64 + 1).read_line(&mut l).ok()?;
        if n == 0 || out.len() + l.len() > MAX_ANSWER {
            return None;
        }
        out.push_str(&l);
        if l == "end\n" {
            return Some(out);
        }
    }
}

/// (when asked, answer); `None` = never asked.
static ONLINE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
static REFRESHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn ask_hello() -> bool {
    request("hello\n", Duration::from_millis(300)).is_some_and(|a| a == "hello\t1\nend\n")
}

/// Is Hearth connected to Valve right now? The first call asks (300 ms at
/// most); later calls answer from the last reply and, once it is 5 s old,
/// ask again on a separate thread, so a game asking every frame never
/// waits on the link. No lock is held while asking.
pub fn online() -> bool {
    use std::sync::atomic::Ordering;
    let last = *ONLINE.lock().unwrap_or_else(|e| e.into_inner());
    match last {
        None => {
            let v = ask_hello();
            *ONLINE.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), v));
            v
        }
        Some((at, v)) => {
            if at.elapsed() >= Duration::from_secs(5) && !REFRESHING.swap(true, Ordering::AcqRel) {
                let spawned = std::thread::Builder::new().name("hearth-link-hello".into()).spawn(|| {
                    let v = ask_hello();
                    *ONLINE.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), v));
                    REFRESHING.store(false, Ordering::Release);
                });
                if spawned.is_err() {
                    REFRESHING.store(false, Ordering::Release);
                }
            }
            v
        }
    }
}

#[cfg(test)]
pub(crate) fn forget_online() {
    *ONLINE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

#[cfg(test)]
pub(crate) fn age_online() {
    let mut g = ONLINE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, v)) = *g {
        *g = Some((Instant::now() - Duration::from_secs(6), v));
    }
}

type Job = Box<dyn FnOnce() + Send + 'static>;

/// Runs `job` on the link's worker thread, after earlier jobs.
pub fn spawn(job: impl FnOnce() + Send + 'static) {
    static WORKER: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
    let tx = WORKER.get_or_init(|| {
        let (tx, rx) = channel::<Job>();
        std::thread::Builder::new()
            .name("hearth-link".into())
            .spawn(move || {
                for job in rx {
                    crate::guard((), job);
                }
            })
            .expect("start hearth-link thread");
        Mutex::new(tx)
    });
    let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(Box::new(job));
}

/// Tests: a link server on a temp socket answering with `answer(request)`.
#[cfg(test)]
pub(crate) fn test_server(dir: &std::path::Path, answer: impl Fn(&str) -> Option<String> + Send + 'static) -> std::sync::Arc<Mutex<Vec<String>>> {
    use std::os::unix::net::UnixListener;
    let p = dir.join("link.sock");
    let l = UnixListener::bind(&p).unwrap();
    *TEST_LINK.lock().unwrap() = Some(p);
    let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
    let s2 = seen.clone();
    std::thread::spawn(move || {
        for c in l.incoming() {
            let Ok(c) = c else { return };
            let mut r = BufReader::new(c.try_clone().unwrap());
            let mut line = String::new();
            if r.read_line(&mut line).is_err() {
                continue;
            }
            s2.lock().unwrap().push(line.clone());
            if let Some(a) = answer(&line) {
                let mut c = c;
                let _ = c.write_all(a.as_bytes());
            }
        }
    });
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ln-request: an answer is the whole block through `end`; no link,
    /// no server, a cut-off or oversized answer → None.
    #[test]
    fn request_reads_whole_blocks_only() {
        let _one = crate::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        *TEST_LINK.lock().unwrap() = None;
        assert_eq!(request("hello\n", Duration::from_millis(200)), None);
        let d = tempfile::tempdir().unwrap();
        *TEST_LINK.lock().unwrap() = Some(d.path().join("missing.sock"));
        assert_eq!(request("hello\n", Duration::from_millis(200)), None);
        let seen = test_server(d.path(), |req| match req {
            "a\n" => Some("x\ny\nend\nextra\n".into()),
            "cut\n" => Some("x\nen".into()),
            "big\n" => Some(format!("{}\nend\n", "z".repeat(MAX_ANSWER))),
            "noline\n" => Some("x".into()),
            "endnoline\n" => Some("x\nend".into()),
            "endx\n" => Some("x\nendx\n".into()),
            _ => None,
        });
        assert_eq!(request("a", Duration::from_secs(2)).as_deref(), Some("x\ny\nend\n"));
        assert_eq!(request("cut\n", Duration::from_secs(2)), None);
        assert_eq!(request("big\n", Duration::from_secs(5)), None);
        assert_eq!(request("noline\n", Duration::from_secs(2)), None);
        assert_eq!(request("endnoline\n", Duration::from_secs(2)), None, "end without its newline");
        assert_eq!(request("endx\n", Duration::from_secs(2)), None);
        assert_eq!(request("silent\n", Duration::from_secs(2)), None);
        assert_eq!(seen.lock().unwrap()[0], "a\n", "a missing newline is added");
        *TEST_LINK.lock().unwrap() = None;
    }

    /// ln-online: online only on Hearth's exact "connected" answer.
    #[test]
    fn online_only_on_exact_answer() {
        let _one = crate::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let d = tempfile::tempdir().unwrap();
        *TEST_LINK.lock().unwrap() = None;
        forget_online();
        assert!(!online());
        for (ans, want) in [("hello\t1\nend\n", true), ("hello\t0\nend\n", false), ("hello\t1\n", false), ("hello\t11\nend\n", false)] {
            let d2 = tempfile::tempdir_in(d.path()).unwrap();
            let a = ans.to_owned();
            test_server(d2.path(), move |_| Some(a.clone()));
            forget_online();
            assert_eq!(online(), want, "{ans:?}");
        }
        // A stale answer is refreshed in the background, not on the caller.
        let d3 = tempfile::tempdir_in(d.path()).unwrap();
        test_server(d3.path(), |_| Some("hello\t1\nend\n".into()));
        forget_online();
        assert!(online());
        let d4 = tempfile::tempdir_in(d.path()).unwrap();
        test_server(d4.path(), |_| Some("hello\t0\nend\n".into()));
        assert!(online(), "fresh answer kept for 5 s");
        age_online();
        let t = Instant::now();
        assert!(online(), "a stale answer is returned at once");
        assert!(t.elapsed() < Duration::from_millis(100));
        let until = Instant::now() + Duration::from_secs(5);
        while online() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!online(), "background refresh took Hearth's new answer");
        // And again later: refreshing is not a one-time thing.
        let d5 = tempfile::tempdir_in(d.path()).unwrap();
        test_server(d5.path(), |_| Some("hello\t1\nend\n".into()));
        age_online();
        let until = Instant::now() + Duration::from_secs(5);
        while !online() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(online(), "second background refresh");
        *TEST_LINK.lock().unwrap() = None;
        forget_online();
    }

    /// ln-worker: jobs run in order on one thread.
    #[test]
    fn worker_runs_jobs_in_order() {
        let out = std::sync::Arc::new(Mutex::new(Vec::new()));
        let (tx, rx) = channel();
        for i in 0..50 {
            let o = out.clone();
            spawn(move || o.lock().unwrap().push((i, std::thread::current().name().map(str::to_owned))));
        }
        spawn(move || tx.send(()).unwrap());
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let v = out.lock().unwrap();
        assert_eq!(v.iter().map(|(i, _)| *i).collect::<Vec<_>>(), (0..50).collect::<Vec<_>>());
        assert!(v.iter().all(|(_, n)| n.as_deref() == Some("hearth-link")));
    }
}
