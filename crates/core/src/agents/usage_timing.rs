//! A timing harness for the Doctor's usage scan, run by hand against a real home folder (#311). It is `#[ignore]`d and
//! reads the home from `MARSHELL_USAGE_TIMING_HOME`, so no path is written here. The harness keeps nothing: each scan's
//! result is merged into a store held in memory. The scanners only read files, but a read-only SQLite open may still
//! create `-wal`/`-shm` side files beside the database it opens (#319), so Codex's databases are copied into a
//! temporary folder first and read there; its rollouts are read where they are. It prints numbers only.
//!
//! `cargo test -p marshell-core -j 4 usage_timing -- --ignored --nocapture`

use std::path::PathBuf;
use std::time::Instant;

use crate::doctor::ext::ExtRoots;
use crate::doctor::usage::{AgentStore, Scan, merge};

type Scanner<'a> = Box<dyn Fn(&ExtRoots, &AgentStore) -> Scan + 'a>;

fn timed(scan: &Scanner, roots: &ExtRoots, store: &AgentStore) -> (Scan, u128) {
    let t = Instant::now();
    let out = scan(roots, store);
    (out, t.elapsed().as_millis())
}

#[test]
#[ignore = "times the scan against a real home; run by hand with MARSHELL_USAGE_TIMING_HOME set"]
fn usage_timing() {
    let Some(home) = std::env::var_os("MARSHELL_USAGE_TIMING_HOME").map(PathBuf::from) else {
        println!("MARSHELL_USAGE_TIMING_HOME is not set: nothing timed");
        return;
    };
    let roots = ExtRoots::under(&home);
    // Codex's databases, copied so that SQLite's side files land here and never in the real Codex home.
    let codex_dbs = tempfile::tempdir().expect("a temporary folder");
    for f in super::codex::usage::db_files(&roots.codex_home) {
        let name = f.file_name().expect("a database file's name");
        std::fs::copy(&f, codex_dbs.path().join(name)).expect("a copy of a Codex database");
    }
    let scanners: [(&str, Scanner); 5] = [
        ("claude", Box::new(super::claude::usage::scan)),
        (
            "codex",
            Box::new(|r: &ExtRoots, s: &AgentStore| super::codex::usage::scan_in(codex_dbs.path(), &r.codex_home, s)),
        ),
        ("antigravity", Box::new(super::antigravity::usage::scan)),
        ("qwen", Box::new(super::qwen::usage::scan)),
        ("copilot", Box::new(super::copilot::usage::scan)),
    ];
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    for (name, scan) in &scanners {
        // 1. From nothing kept: every file read whole (the first Doctor run).
        let (first, full_ms) = timed(scan, &roots, &AgentStore::default());
        let files = first.cursors.len();
        let events = first.events.len();
        let unreadable = first.unreadable.clone();
        let mut store = AgentStore::default();
        merge(&mut store, first, now);
        // 2. From what step 1 kept: only what is new (every later Doctor run).
        let (again, next_ms) = timed(scan, &roots, &store);
        let new_events = again.events.len();
        merge(&mut store, again, now);
        // 3. The same again, with the cache now warm.
        let (_, warm_ms) = timed(scan, &roots, &store);
        // 4. From nothing kept again, with the files now in the cache.
        let (_, full_warm_ms) = timed(scan, &roots, &AgentStore::default());
        println!(
            "{name}: files {files}, events {events}; full {full_ms} ms; incremental {next_ms} ms ({new_events} new \
             events); incremental again {warm_ms} ms; full again {full_warm_ms} ms; unreadable {unreadable:?}"
        );
        // The databases are copied one file at a time while Codex may be writing them, so a torn copy can't be read
        // and its fast time measures nothing.
        if *name == "codex" && unreadable.is_some() {
            println!(
                "codex: the copy of its databases couldn't be read, so these numbers aren't a measurement; run again"
            );
        }
    }
}
