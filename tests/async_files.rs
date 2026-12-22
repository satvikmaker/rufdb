//! The async file adapters: the order, folding and abandoning of writes.

use std::fs;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::future::join_all;
use rufdb::adapters::{DataFile, JsonFile, TextFile};
use rufdb::{Adapter, Error, Low, Operation};
use tempfile::tempdir;
use tokio::runtime::Runtime;
use tokio::time::timeout;

#[tokio::test(flavor = "multi_thread")]
async fn the_last_write_called_is_the_one_that_stays() {
    let dir = tempdir().unwrap();
    let file = TextFile::new(dir.path().join("db"));
    let mut writes: Vec<_> = (0..=100).map(|i| file.write_owned(i.to_string())).collect();
    // Only the order of the calls may matter, so run them backwards.
    writes.reverse();
    for result in join_all(writes.into_iter().map(tokio::spawn)).await {
        result.unwrap().unwrap();
    }
    assert_eq!(file.read().await.unwrap().as_deref(), Some("100"));
}

#[tokio::test]
async fn waiting_writes_are_folded_into_one() {
    let dir = tempdir().unwrap();
    let file = TextFile::new(dir.path().join("db"));
    let texts: Vec<_> = (0..300).map(|i| i.to_string()).collect();

    let start = Instant::now();
    for text in &texts {
        file.write(text).await.unwrap();
    }
    let one_by_one = start.elapsed();

    let start = Instant::now();
    for result in join_all(texts.iter().map(|text| file.write(text))).await {
        result.unwrap();
    }
    let together = start.elapsed();

    assert_eq!(file.read().await.unwrap().as_deref(), Some("299"));
    assert!(together * 4 < one_by_one, "{together:?}, {one_by_one:?}");
}

#[tokio::test]
async fn every_waiting_writer_learns_that_the_write_failed() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("target");
    fs::create_dir_all(target.join("in the way")).unwrap();
    let file = TextFile::new(&target);
    let text = "text".to_owned();
    for result in join_all((0..20).map(|_| file.write(&text))).await {
        assert!(matches!(
            result,
            Err(Error::Io {
                op: Operation::Write,
                ..
            })
        ));
    }

    fs::remove_dir_all(&target).unwrap();
    file.write(&text).await.expect("a failure must not stick");
}

/// A write that has begun cannot be stopped, so the next one has to wait for
/// it. Otherwise the older text can land on top of the newer.
#[tokio::test(flavor = "multi_thread")]
async fn an_abandoned_write_never_lands_on_a_later_one() {
    let dir = tempdir().unwrap();
    let file = TextFile::new(dir.path().join("db"));
    let old = "old".repeat(1_000_000);
    let mut abandoned = 0;
    for _ in 0..40 {
        let write = file.write_owned(old.clone());
        abandoned += u32::from(timeout(Duration::from_micros(300), write).await.is_err());
        file.write(&"new".into()).await.unwrap();
        assert_eq!(file.read().await.unwrap().as_deref(), Some("new"));
    }
    assert!(
        abandoned > 0,
        "nothing was abandoned, so nothing was tested"
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

/// The first write to run takes the newest text with it. If it fails to start,
/// the write whose text that was has to say that it did not happen.
#[test]
fn a_write_whose_runtime_has_shut_down_is_an_error() {
    let dir = tempdir().unwrap();
    let file = TextFile::new(dir.path().join("db"));
    let (first, second) = (file.write_owned("1".into()), file.write_owned("2".into()));

    let gone = Runtime::new().unwrap();
    let handle = gone.handle().clone();
    gone.shutdown_background();
    let error = handle.block_on(first).unwrap_err().to_string();
    assert!(error.contains("runtime shut down"), "{error}");

    let runtime = Runtime::new().unwrap();
    let error = runtime.block_on(second).unwrap_err().to_string();
    assert!(error.starts_with("not written"), "{error}");
    assert_eq!(runtime.block_on(file.read()).unwrap(), None);

    runtime.block_on(file.write_owned("3".into())).unwrap();
    assert_eq!(runtime.block_on(file.read()).unwrap().unwrap(), "3");
}

#[tokio::test]
#[should_panic(expected = "a bug in parse")]
async fn a_panic_in_a_closure_is_not_turned_into_an_error() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("db");
    fs::write(&path, "text").unwrap();
    let parse = |_: &str| -> Result<String, Error> { panic!("a bug in parse") };
    let file = DataFile::new(&path, parse, |s| Ok(s.clone()));
    let _ = file.read().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn transactions_do_not_lose_each_others_updates() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("counter.json");
    let shared = Arc::new(JsonFile::<i32>::new(&path));
    let tasks = (0..8).map(|i| {
        let adapter = if i % 2 == 0 {
            Arc::clone(&shared)
        } else {
            Arc::new(JsonFile::new(&path))
        };
        tokio::spawn(async move {
            for _ in 0..20 {
                let _lock = adapter.lock().await.unwrap();
                let n = adapter.read().await.unwrap().unwrap_or(0);
                adapter.write(&(n + 1)).await.unwrap();
            }
        })
    });
    for result in join_all(tasks).await {
        result.unwrap();
    }
    assert_eq!(rufdb::open(&path, 0).unwrap().data, 160);
}

/// Dropping a transaction in the middle of its write must not let another one
/// in before that write has ended.
#[tokio::test(flavor = "multi_thread")]
async fn an_abandoned_transaction_keeps_its_lock_until_its_write_ends() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("db.json");
    let old = "old".repeat(3_000_000);
    let mut landed = 0;
    for delay in (0..40).map(|i| Duration::from_micros(i * 250)) {
        fs::write(&path, "\"\"").unwrap();
        let file = TextFile::new(&path);
        let mut db = Low::new(file, String::new());
        let transaction = db.transaction(|text| {
            text.clone_from(&old);
            Ok(())
        });
        if timeout(delay, transaction).await.is_ok() {
            continue;
        }
        let mut other =
            rufdb::LowSync::new(rufdb::adapters::TextFileSync::new(&path), String::new());
        let seen = tokio::task::spawn_blocking(move || {
            other.transaction(|text| Ok(std::mem::replace(text, "new".into())))
        });
        // The other transaction saw the whole of the abandoned write or none of
        // it, and nothing lands on top of what it wrote.
        let seen = seen.await.unwrap().unwrap();
        landed += u32::from(seen == old);
        tokio::time::sleep(Duration::from_millis(5)).await;
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
    }
    assert!(landed > 0, "no write outlived its transaction");
}

#[tokio::test]
async fn data_files_parse_stringify_and_report_errors() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("n.txt");
    let file = DataFile::new(
        &path,
        |text| text.trim().parse().map_err(Error::custom),
        |n: &u8| match n {
            13 => Err(Error::custom("unlucky")),
            _ => Ok(format!("{n}\n")),
        },
    )
    .durable();
    assert_eq!(file.read().await.unwrap(), None);
    file.write(&7).await.unwrap();
    assert_eq!(file.read().await.unwrap(), Some(7));
    assert_eq!(file.write(&13).await.unwrap_err().to_string(), "unlucky");
    assert_eq!(fs::read_to_string(&path).unwrap(), "7\n");
}
