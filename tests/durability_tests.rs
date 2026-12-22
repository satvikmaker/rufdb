//! Tests for the guarantees the file adapters are supposed to make about a
//! write: that it lands whole, that a reported success is real, that it does
//! not quietly change the file's permissions, and that it leaves no litter.

use rufdb::SyncAdapter;
use rufdb::adapters::{JSONFileSync, TextFileSync};
use serde_json::{Value, json};
use tempfile::TempDir;

/// `to_string_pretty` has no depth limit but `from_str` caps nesting at 128, so
/// a document the adapter accepts must remain one it can read back.
#[test]
fn deeply_nested_documents_survive_a_round_trip() {
    fn nest(depth: usize) -> Value {
        let mut value = Value::Null;
        for _ in 0..depth {
            let mut map = serde_json::Map::new();
            map.insert("a".to_string(), value);
            value = Value::Object(map);
        }
        value
    }

    let dir = TempDir::new().unwrap();
    for depth in [10, 64, 120] {
        let path = dir.path().join(format!("deep{depth}.json"));
        let adapter = JSONFileSync::<Value>::new(&path);
        let document = nest(depth);

        adapter.write(&document).expect("write should accept it");
        let read_back = adapter
            .read()
            .unwrap_or_else(|e| panic!("depth {depth} written but unreadable: {e}"));

        assert_eq!(
            read_back.as_ref(),
            Some(&document),
            "depth {depth} did not survive the round trip"
        );
    }
}

/// Lifting the recursion limit must not also disable trailing-input checking.
#[test]
fn trailing_garbage_is_still_rejected() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("garbage.json");
    std::fs::write(&path, r#"{"a": 1} and then some"#).unwrap();

    let error = JSONFileSync::<Value>::new(&path)
        .read()
        .expect_err("trailing input must be an error");
    assert!(
        error.to_string().contains("trailing"),
        "unexpected error: {error}"
    );
}

/// A rename swaps the inode, so the mode has to be carried over explicitly or a
/// database restricted to `0600` silently becomes world-readable when saved.
#[cfg(unix)]
#[test]
fn writing_preserves_the_files_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("private.json");
    let adapter = JSONFileSync::<Value>::new(&path);

    adapter.write(&json!({"secret": 1})).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();

    adapter.write(&json!({"secret": 2})).unwrap();

    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "write reset the file mode to {mode:o}");
}

/// A write that cannot be committed must not leave its staging file behind.
/// Staging names are unique per write, so leaked files accumulate.
#[test]
fn a_failed_write_leaves_no_staging_file() {
    let dir = TempDir::new().unwrap();
    // A directory where the file should be: staging succeeds, the rename cannot.
    let path = dir.path().join("occupied");
    std::fs::create_dir(&path).unwrap();

    let adapter = TextFileSync::new(&path);
    adapter
        .write(&"payload".to_string())
        .expect_err("writing over a directory must fail");

    let leftovers: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .map(|e| e.file_name())
        .collect();
    assert!(
        leftovers.is_empty(),
        "staging files left behind: {leftovers:?}"
    );
}

/// The coalescer lets one writer flush another's data. An absorbed writer must
/// report that flush's real outcome — `Ok(())` has to mean the data reached disk.
#[cfg(feature = "async")]
#[tokio::test]
async fn a_coalesced_write_reports_the_real_failure() {
    use rufdb::Adapter;
    use rufdb::adapters::TextFile;

    let dir = TempDir::new().unwrap();
    // Every write against this path must fail.
    let path = dir.path().join("occupied");
    std::fs::create_dir(&path).unwrap();

    let adapter = TextFile::new(&path);
    let (first, second, third) = tokio::join!(
        adapter.write(&"first".to_string()),
        adapter.write(&"second".to_string()),
        adapter.write(&"third".to_string()),
    );

    for (name, result) in [("first", first), ("second", second), ("third", third)] {
        assert!(
            result.is_err(),
            "write({name}) reported success, but nothing was ever written"
        );
    }
    assert!(path.is_dir(), "the target should be untouched");
}

/// The happy path still coalesces: concurrent writes collapse to last-writer-wins.
#[cfg(feature = "async")]
#[tokio::test]
async fn a_coalesced_write_still_reports_success() {
    use rufdb::Adapter;
    use rufdb::adapters::TextFile;

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("fine.txt");
    let adapter = TextFile::new(&path);

    let results = futures_join(&adapter).await;
    for result in results {
        result.expect("a write that can succeed must report success");
    }
    assert!(adapter.read().await.unwrap().is_some());
}

#[cfg(feature = "async")]
async fn futures_join(adapter: &rufdb::adapters::TextFile) -> Vec<Result<(), rufdb::RufDbError>> {
    use rufdb::Adapter;
    let (a, b, c) = tokio::join!(
        adapter.write(&"a".to_string()),
        adapter.write(&"b".to_string()),
        adapter.write(&"c".to_string()),
    );
    vec![a, b, c]
}

/// "No such file or directory" alone cannot be acted on. The error names the
/// file and exposes the underlying `ErrorKind`, so callers can branch without
/// parsing the message.
#[test]
fn io_errors_carry_the_path_and_kind() {
    let dir = TempDir::new().unwrap();
    // A regular file standing where a parent directory would have to be, so
    // `create_dir_all` cannot rescue it — missing parents are created by design.
    let blocker = dir.path().join("not-a-dir");
    std::fs::write(&blocker, "").unwrap();
    let unreachable = blocker.join("db.json");

    let error = JSONFileSync::<Value>::new(&unreachable)
        .write(&json!({"a": 1}))
        .expect_err("writing under a regular file must fail");

    assert_eq!(error.path(), Some(unreachable.as_path()));
    assert!(error.io_kind().is_some(), "io kind should be preserved");
    assert!(
        error
            .to_string()
            .contains(&unreachable.display().to_string()),
        "message should name the file: {error}"
    );
}

/// A coalesced writer used to receive the flush error flattened into a string,
/// so the same failure surfaced as a different variant depending on which
/// writer happened to flush — and Python mapped the two to different exception
/// types. The absorbed writer must see the same error as the flusher.
#[cfg(feature = "async")]
#[tokio::test]
async fn a_coalesced_failure_keeps_its_error_kind() {
    use rufdb::Adapter;
    use rufdb::adapters::TextFile;

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("occupied");
    std::fs::create_dir(&path).unwrap();

    let adapter = TextFile::new(&path);
    let (first, second, third) = tokio::join!(
        adapter.write(&"a".to_string()),
        adapter.write(&"b".to_string()),
        adapter.write(&"c".to_string()),
    );

    for (name, result) in [("a", first), ("b", second), ("c", third)] {
        let error = result.expect_err("every write against a directory must fail");
        assert!(
            error.io_kind().is_some(),
            "write({name}) lost its io kind: {error}"
        );
        assert_eq!(
            error.path(),
            Some(path.as_path()),
            "write({name}) lost the path"
        );
    }
}

/// `?`-based error reporting (`anyhow`, `eyre`, `{:#}`) walks `Error::source()`.
/// thiserror only generates it from `#[source]`/`#[from]` or a field named
/// `source`, so a variant that carries its cause without one silently drops
/// the chain.
#[test]
fn errors_expose_their_underlying_cause() {
    use std::error::Error;

    let dir = TempDir::new().unwrap();

    // Io: caused by a std::io::Error.
    let blocker = dir.path().join("blocker");
    std::fs::write(&blocker, "").unwrap();
    let io_err = JSONFileSync::<Value>::new(blocker.join("db.json"))
        .write(&json!({"a": 1}))
        .expect_err("writing under a regular file must fail");
    // `.is_some()` is not enough: the payloads are `Arc`-wrapped, and a derived
    // `source()` returns the `&Arc<E>`, which does not downcast to `E`.
    let io_cause = Error::source(&io_err).expect("Io lost its source chain");
    assert!(
        io_cause.downcast_ref::<std::io::Error>().is_some(),
        "Io source does not downcast to io::Error — recovery code cannot branch on ErrorKind"
    );

    // Json: caused by a serde_json::Error.
    let corrupt = dir.path().join("corrupt.json");
    std::fs::write(&corrupt, "{nope").unwrap();
    let json_err = JSONFileSync::<Value>::new(&corrupt)
        .read()
        .expect_err("a corrupt file must fail");
    let json_cause = Error::source(&json_err).expect("Json lost its source chain");
    let parse = json_cause
        .downcast_ref::<serde_json::Error>()
        .expect("Json source does not downcast — line()/column() unreachable");
    assert!(parse.line() > 0, "parse position should be available");
}

/// The async write path preserves permissions too — and must do it without
/// blocking the executor on synchronous `std::fs` calls.
#[cfg(all(unix, feature = "async"))]
#[tokio::test]
async fn async_writing_preserves_the_files_permissions() {
    use rufdb::Adapter;
    use rufdb::adapters::TextFile;
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("private.txt");
    let adapter = TextFile::new(&path);

    adapter.write(&"one".to_string()).await.unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();

    adapter.write(&"two".to_string()).await.unwrap();

    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "async write reset the file mode to {mode:o}");
}

/// Concurrent writers must never be told a write succeeded when nothing landed.
///
/// A writer whose data another writer already took must report that flush's
/// real result. Returning a blanket `Ok(())` instead reported success for a
/// write that never happened — ~94% of writers under contention in 0.1.0.
///
/// The ticket exists to answer "did the flush that took my data cover me?", and
/// it must be taken under the same lock that parks the data: otherwise a task
/// can yield in between and park a lower ticket after a higher one.
#[cfg(feature = "async")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_writers_never_get_a_false_success() {
    use rufdb::Adapter;
    use rufdb::adapters::TextFile;
    use std::sync::Arc;

    let dir = TempDir::new().unwrap();
    // Target is a directory, so every single write must fail.
    let target = dir.path().join("occupied");
    std::fs::create_dir(&target).unwrap();

    let mut false_successes = 0;
    for _ in 0..40 {
        let adapter = Arc::new(TextFile::new(&target));
        let mut tasks = tokio::task::JoinSet::new();
        for i in 0..32u32 {
            let adapter = Arc::clone(&adapter);
            tasks.spawn(async move { adapter.write(&format!("w{i}")).await.is_ok() });
        }
        while let Some(reported_ok) = tasks.join_next().await {
            if reported_ok.unwrap() {
                false_successes += 1;
            }
        }
    }

    assert_eq!(
        false_successes, 0,
        "{false_successes} writers were told they succeeded, but the target is still a directory"
    );
    assert!(target.is_dir());
}

/// Depth is bounded on *both* directions. Lifting `serde_json`'s reader cap
/// without adding one of our own turned a clean `Err` into a stack overflow —
/// and across the C FFI a stack overflow aborts the host runtime, uncatchably.
#[test]
fn over_deep_documents_are_refused_not_fatal() {
    let dir = TempDir::new().unwrap();

    // Reading text far past the limit must be an error, not a crash.
    let path = dir.path().join("deep.json");
    let depth = 20_000;
    std::fs::write(
        &path,
        format!("{}null{}", r#"{"k":"#.repeat(depth), "}".repeat(depth)),
    )
    .unwrap();
    let error = JSONFileSync::<Value>::new(&path)
        .read()
        .expect_err("a 20000-deep document must be refused");
    assert!(
        error.to_string().contains("exceeds"),
        "unexpected error: {error}"
    );

    // And writing past the limit is refused too, so the two stay symmetric:
    // the adapter never produces a file it would later reject.
    //
    // The write-side check runs on the serialized text, so it bounds what
    // reaches disk — it cannot bound `serde_json`'s own recursion while
    // serializing. A caller who has already built a value thousands of levels
    // deep in memory can still overflow the stack inside `to_string_pretty`
    // (and inside that value's `Drop`). The guarantee that matters is the one
    // above: *reading* input, which is where untrusted data enters.
    fn nest(depth: usize) -> Value {
        let mut value = Value::Null;
        for _ in 0..depth {
            let mut map = serde_json::Map::new();
            map.insert("k".to_string(), value);
            value = Value::Object(map);
        }
        value
    }
    let out = dir.path().join("out.json");
    JSONFileSync::<Value>::new(&out)
        .write(&nest(400))
        .expect_err("writing past the limit must be refused");
    assert!(!out.exists(), "a refused write must not leave a file");
}

/// A dropped write future must not orphan its staging file. `tokio::fs` runs
/// the syscall on a blocking thread that cancellation does not stop, so the
/// guard could unlink a path that had not been created yet — leaving a full
/// copy of the database behind on a large fraction of cancelled writes.
#[cfg(feature = "async")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelled_writes_leave_no_staging_files() {
    use rufdb::Adapter;
    use rufdb::adapters::TextFile;
    use std::time::Duration;

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("db.json");
    let payload = "x".repeat(512 * 1024);

    let mut cancelled = 0;
    for micros in [40u64, 80, 150, 300] {
        for _ in 0..25 {
            let adapter = TextFile::new(&path);
            if tokio::time::timeout(Duration::from_micros(micros), adapter.write(&payload))
                .await
                .is_err()
            {
                cancelled += 1;
            }
        }
    }
    // Cancelling a write does not stop it, so a staging file that is still
    // present may simply be a commit in flight. Poll to quiescence rather than
    // sleeping a fixed amount: with `fsync` on, a commit costs ~12 ms, and
    // these run alongside every other test in this binary.
    let staging = || -> Vec<_> {
        std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .map(|e| e.file_name())
            .collect()
    };
    let mut leftovers = staging();
    for _ in 0..200 {
        if leftovers.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        leftovers = staging();
    }
    assert!(
        leftovers.is_empty(),
        "{cancelled} cancelled writes still had {} staging files after 10s: {leftovers:?}",
        leftovers.len()
    );
}

/// Floats must survive a round trip bit-for-bit.
///
/// `serde_json`'s default parser is fast but approximate — it was landing an ULP
/// away on roughly 30% of finite f64s, so reading a database back silently
/// altered stored values. The `float_roundtrip` feature is what makes this hold;
/// dropping it from `Cargo.toml` fails this test.
#[test]
fn floats_round_trip_bit_for_bit() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("floats.json");
    let adapter = JSONFileSync::<Vec<f64>>::new(&path);

    // Fixed awkward cases, then a deterministic sweep of arbitrary bit patterns.
    let mut values = vec![
        9007199254740991.0,
        0.1,
        f64::MIN_POSITIVE,
        f64::MAX,
        -f64::MAX,
        std::f64::consts::PI,
    ];
    let mut state: u64 = 0x2545F491_4F6CDD1D;
    while values.len() < 2_000 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let x = f64::from_bits(state);
        if x.is_finite() {
            values.push(x);
        }
    }

    adapter.write(&values).unwrap();
    let back = adapter.read().unwrap().expect("just wrote it");

    assert_eq!(back.len(), values.len());
    for (i, (want, got)) in values.iter().zip(&back).enumerate() {
        assert_eq!(
            want.to_bits(),
            got.to_bits(),
            "value {i} changed: {want:e} came back as {got:e}"
        );
    }
}

/// A cancelled write must never come back and overwrite a later one.
///
/// `spawn_blocking` makes the commit itself uncancellable, but the coalescer's
/// own future is ordinary. When the write lock's guard lived in that future,
/// dropping it released the lock while the abandoned rename was still in
/// flight — so the next writer committed concurrently and the *older* payload
/// often landed last, on top of a write that had already returned `Ok(())`.
/// Measured at 86 reverts per 95 cancellations before the guard was moved into
/// the blocking task.
#[cfg(feature = "async")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancelled_write_never_overwrites_a_later_one() {
    use rufdb::Adapter;
    use rufdb::adapters::JSONFile;
    use serde_json::{Value, json};
    use std::time::Duration;

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("db.json");
    // Big enough that the commit is still running when the timeout fires.
    let pad: Vec<u64> = (0..400_000).collect();

    let mut cancelled = 0;
    for round in 0..25u64 {
        let adapter = JSONFile::<Value>::new(&path);
        let first = json!({"generation": 1, "round": round, "pad": pad});
        let second = json!({"generation": 2, "round": round, "pad": []});

        if tokio::time::timeout(Duration::from_micros(50), adapter.write(&first))
            .await
            .is_err()
        {
            cancelled += 1;
        }

        // The rollback. Its `Ok(())` promises nothing older wins the file.
        adapter.write(&second).await.expect("rollback write failed");
        tokio::time::sleep(Duration::from_millis(150)).await;

        let on_disk = JSONFileSync::<Value>::new(&path)
            .read()
            .unwrap()
            .expect("database must exist");
        assert_eq!(
            on_disk.get("generation"),
            Some(&json!(2)),
            "round {round}: an acknowledged write was reverted by a cancelled one",
        );
    }
    assert!(
        cancelled > 0,
        "no write was actually cancelled; test proved nothing"
    );
}
