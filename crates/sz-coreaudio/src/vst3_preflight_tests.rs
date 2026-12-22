use super::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Sender;

const NO_WAIT: Duration = Duration::ZERO;
const LONG: Duration = Duration::from_secs(20);

fn bundle() -> &'static Path {
    Path::new("/no/such/Slow.vst3")
}

/// Asks about `bundle` with a scan that answers at once; returns the answer.
fn ask(p: &mut Vst3Preflight, bundle: &Path, runs: &Arc<AtomicUsize>, answer: Verdict) -> Verdict {
    let runs = Arc::clone(runs);
    p.check_within(LONG, bundle, move || {
        runs.fetch_add(1, Ordering::SeqCst);
        answer
    })
}

/// Starts a scan that answers only when the returned sender does.
fn ask_slow(p: &mut Vst3Preflight) -> (Verdict, Sender<Verdict>) {
    let (tx, rx) = channel::<Verdict>();
    let first = p.check_within(NO_WAIT, bundle(), move || {
        rx.recv().unwrap_or_else(|_| Err("gone".to_owned()))
    });
    (first, tx)
}

fn collect_soon(p: &mut Vst3Preflight) -> bool {
    (0..2000).any(|_| {
        thread::sleep(Duration::from_millis(5));
        p.collect_late()
    })
}

#[test]
fn failed_scan_runs_once_however_often_the_graph_is_rebuilt() {
    let mut p = Vst3Preflight::default();
    let runs = Arc::new(AtomicUsize::new(0));
    for _ in 0..5 {
        p.begin_build();
        let got = ask(&mut p, bundle(), &runs, Err("crashed".to_owned()));
        assert_eq!(got, Err("crashed".to_owned()));
        p.end_build();
    }
    assert_eq!(runs.load(Ordering::SeqCst), 1);
}

#[test]
fn slow_scan_holds_up_one_build_and_is_used_when_it_answers() {
    let mut p = Vst3Preflight::default();
    let (first, answer) = ask_slow(&mut p);
    assert!(first.is_err());
    assert!(!p.collect_late());

    let runs = Arc::new(AtomicUsize::new(0));
    let again = ask(&mut p, bundle(), &runs, Ok(Vec::new()));
    assert!(again.is_err(), "still waiting for the first scan");

    assert!(answer.send(Ok(Vec::new())).is_ok());
    assert!(collect_soon(&mut p), "a late answer asks for a rebuild");
    assert!(!p.collect_late(), "but only once");
    assert_eq!(
        ask(&mut p, bundle(), &runs, Err("again".to_owned())),
        Ok(Vec::new())
    );
    assert_eq!(runs.load(Ordering::SeqCst), 0);
}

#[test]
fn scan_that_dies_without_an_answer_counts_as_failed() {
    let mut p = Vst3Preflight::default();
    let (_, rx) = channel::<Verdict>();
    p.entries.insert(
        bundle().to_path_buf(),
        Entry {
            version: bundle_version(bundle()),
            scan: Scan::Running(rx),
            wanted: true,
        },
    );
    assert!(p.collect_late());
    let runs = Arc::new(AtomicUsize::new(0));
    assert_eq!(
        ask(&mut p, bundle(), &runs, Ok(Vec::new())),
        Err(no_answer())
    );
}

#[test]
fn removing_the_plugin_forgets_a_failure_but_keeps_a_good_verdict() {
    let good = Path::new("/no/such/Good.vst3");
    let mut p = Vst3Preflight::default();
    let runs = Arc::new(AtomicUsize::new(0));
    let _ = ask(&mut p, good, &runs, Ok(Vec::new()));
    let _ = ask(&mut p, bundle(), &runs, Err("crashed".to_owned()));
    p.begin_build();
    p.end_build();
    assert_eq!(
        ask(&mut p, bundle(), &runs, Ok(Vec::new())),
        Ok(Vec::new()),
        "adding it again scans it again"
    );
    let _ = ask(&mut p, good, &runs, Err("again".to_owned()));
    assert_eq!(runs.load(Ordering::SeqCst), 3);
}

#[test]
fn updated_bundle_is_scanned_again() -> std::io::Result<()> {
    let dir = std::env::temp_dir().join(format!("sz-preflight-{}.vst3", std::process::id()));
    std::fs::create_dir_all(dir.join("Contents"))?;
    let plist = std::fs::File::create(dir.join("Contents/Info.plist"))?;
    let mut p = Vst3Preflight::default();
    let runs = Arc::new(AtomicUsize::new(0));
    let _ = ask(&mut p, &dir, &runs, Err("crashed".to_owned()));
    plist.set_modified(SystemTime::UNIX_EPOCH)?;
    let updated = ask(&mut p, &dir, &runs, Ok(Vec::new()));
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(updated, Ok(Vec::new()));
    assert_eq!(runs.load(Ordering::SeqCst), 2);
    Ok(())
}
