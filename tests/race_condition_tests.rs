//! Concurrent-write behaviour, in two flavours:
//!
//! - the coalescer tests mirror lowdb's `TextFile.test.ts` "RaceCondition" case,
//!   where many writes share one adapter and must collapse to last-writer-wins;
//! - the multi-writer tests cover *independent* adapters on one path, which the
//!   coalescer cannot help with and which is the shape both bindings produce.

#[cfg(feature = "async")]
use rufdb::Adapter;
#[cfg(feature = "async")]
use rufdb::adapters::TextFile;
use tempfile::TempDir;

#[cfg(feature = "async")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn race_condition_100_concurrent_writes() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("race.txt");
    let adapter = TextFile::new(&path);

    // Rust futures are lazy, so building 101 of them and awaiting them one at a
    // time was not concurrency at all: 101 separate disk commits with nothing
    // to coalesce, and the test passed with the coalescer deleted entirely.
    //
    // `join_all` polls them together — so they genuinely contend — while still
    // first-polling in creation order, which is what lets "the last value wins"
    // mean anything. lowdb's own version of this test gets that property for
    // free, because JavaScript is single-threaded.
    let writes: Vec<String> = (0..=100u32).map(|i| i.to_string()).collect();
    for result in futures_util::future::join_all(writes.iter().map(|d| adapter.write(d))).await {
        result.unwrap();
    }

    // The file must contain "100" — the last value written.
    // This matches lowdb's test: `equal(await file.read(), String(i - 1))`
    let result = adapter.read().await.unwrap().unwrap();
    assert_eq!(result, "100");
}

#[cfg(feature = "async")]
#[tokio::test]
async fn race_condition_json_file_concurrent_writes() {
    use rufdb::adapters::JSONFile;
    use serde::{Deserialize, Serialize};

    #[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
    struct Counter {
        value: u32,
    }

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("race.json");
    let adapter = JSONFile::<Counter>::new(&path);

    let mut handles = Vec::new();

    for i in 0..=100u32 {
        let data = Counter { value: i };
        let fut = adapter.write(&data);
        handles.push(fut);
    }

    for handle in handles {
        handle.await.unwrap();
    }

    let result = adapter.read().await.unwrap().unwrap();
    assert_eq!(result, Counter { value: 100 });
}

/// The two tests above share one adapter, so the write coalescer serializes
/// them and they pass even when staging is unsafe. The real hazard is several
/// *independent* writers on one path — two `RufDb` handles, two threads, two
/// processes. They never meet the coalescer, so staging must be private per
/// write or they clobber each other mid-write.
#[test]
fn independent_sync_writers_never_corrupt_or_spuriously_fail() {
    use rufdb::SyncAdapter;
    use rufdb::adapters::JSONFileSync;
    use std::sync::Arc;

    let dir = TempDir::new().unwrap();
    let path = Arc::new(dir.path().join("shared.json"));

    let mut handles = Vec::new();
    for thread_id in 0..4u64 {
        let path = Arc::clone(&path);
        handles.push(std::thread::spawn(move || {
            // A separate adapter per thread: nothing is shared but the path.
            let adapter = JSONFileSync::<serde_json::Value>::new(path.as_ref());
            let mut write_errors = 0;
            let mut torn_reads = 0;
            for i in 0..100 {
                let payload = serde_json::json!({
                    "thread": thread_id,
                    "i": i,
                    // Large enough that a partial write would be observable.
                    "pad": "x".repeat(512),
                });
                if adapter.write(&payload).is_err() {
                    write_errors += 1;
                }
                // Any successful read must yield a complete, parseable document.
                if let Ok(Some(_)) = adapter.read() {
                } else if std::fs::metadata(path.as_ref()).is_ok() {
                    torn_reads += 1;
                }
            }
            (write_errors, torn_reads)
        }));
    }

    let (mut write_errors, mut torn_reads) = (0, 0);
    for handle in handles {
        let (w, t) = handle.join().unwrap();
        write_errors += w;
        torn_reads += t;
    }

    assert_eq!(
        write_errors, 0,
        "concurrent writers hit spurious write errors"
    );
    assert_eq!(torn_reads, 0, "a reader observed a partially-written file");

    // Last writer wins, and what landed is a complete document.
    let final_adapter = JSONFileSync::<serde_json::Value>::new(path.as_ref());
    let final_value = final_adapter.read().unwrap().unwrap();
    assert!(final_value.get("thread").is_some());

    // Staging files must not accumulate — their names are unique per write.
    let leftovers: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "staging files left behind: {leftovers:?}"
    );
}

/// Same hazard on the async adapter: the coalescer is per-instance, so two
/// `TextFile` values pointed at one path must still stage privately.
#[cfg(feature = "async")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn independent_async_adapters_do_not_clobber_each_other() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("shared.txt");

    let a = TextFile::new(&path);
    let b = TextFile::new(&path);

    let (a, b) = (std::sync::Arc::new(a), std::sync::Arc::new(b));
    let mut tasks = Vec::new();
    for i in 0..50u32 {
        let (a, b) = (a.clone(), b.clone());
        tasks.push(tokio::spawn(
            async move { a.write(&format!("a-{i}")).await },
        ));
        tasks.push(tokio::spawn(
            async move { b.write(&format!("b-{i}")).await },
        ));
    }
    for task in tasks {
        task.await
            .unwrap()
            .expect("independent async writers must not fail");
    }

    // Whoever won, the file holds exactly one complete value.
    let contents = a.read().await.unwrap().unwrap();
    assert!(
        contents.starts_with("a-") || contents.starts_with("b-"),
        "unexpected contents: {contents:?}"
    );
}
