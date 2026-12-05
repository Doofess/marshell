//! A timing harness for the Doctor's usage scan, run by hand against a real home folder (#311). It is `#[ignore]`d and
//! reads the home from `MARSHELL_USAGE_TIMING_HOME`, so no path is written here. The harness keeps nothing: each scan's
//! result is merged into a store held in memory. The scanners only read, but Codex's read-only SQLite open may still
//! create `-wal`/`-shm` side files beside the databases in the `CODEX_HOME` it reads (#319). It prints numbers only.
//!
//! `cargo test -p marshell-core -j 4 usage_timing -- --ignored --nocapture`

use std::path::PathBuf;
use std::time::Instant;

use crate::doctor::ext::ExtRoots;
use crate::doctor::usage::{AgentStore, Scan, merge};

type Scanner = fn(&ExtRoots, &AgentStore) -> Scan;

const SCANNERS: [(&str, Scanner); 5] = [
    ("claude", super::claude::usage::scan),
    ("codex", super::codex::usage::scan),
    ("antigravity", super::antigravity::usage::scan),
    ("qwen", super::qwen::usage::scan),
    ("copilot", super::copilot::usage::scan),
];

fn timed(scan: Scanner, roots: &ExtRoots, store: &AgentStore) -> (Scan, u128) {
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
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    for (name, scan) in SCANNERS {
        // 1. From nothing kept: every file read whole (the first Doctor run).
        let (first, full_ms) = timed(scan, &roots, &AgentStore::default());
        let files = first.cursors.len();
        let events = first.events.len();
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
             events); incremental again {warm_ms} ms; full again {full_warm_ms} ms"
        );
    }
}
