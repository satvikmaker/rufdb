//! What the language bindings build on: `rufdb::journal`.

use std::fs;
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::Barrier;
use std::time::{Duration, Instant};
use std::{env, process, thread};

use rufdb::adapters::{JsonFileSync, TextFileSync};
use rufdb::journal::{Journal, Since};
use rufdb::{Error, SyncAdapter};
use serde_json::{Value, json};
use tempfile::TempDir;

fn directory() -> (TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("db.json");
    (directory, path)
}

fn journal(path: &Path) -> Journal {
    Journal::new(path, false).unwrap()
}

fn beside(path: &Path, suffix: &str) -> PathBuf {
    path.with_file_name(format!(".db.json.{suffix}"))
}

/// Everything in the directory, sorted.
fn files(path: &Path) -> Vec<String> {
    let entries = fs::read_dir(path.parent().unwrap()).unwrap();
    let mut names: Vec<_> = entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// What anybody who reads the file gets.
fn stored(path: &Path) -> Value {
    JsonFileSync::new(path).read().unwrap().unwrap()
}

/// What is in the JSON file itself.
fn on_disk(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn set(n: u64) -> String {
    json!([{"op": "replace", "path": "/n", "value": n}]).to_string()
}

fn lock(journal: &mut Journal) {
    while !journal.try_lock().unwrap() {
        thread::yield_now();
    }
}

/// What a binding does for an update: get up to date, change something.
fn update(journal: &mut Journal, patch: &str) -> Since {
    lock(journal);
    let since = journal.since().unwrap();
    if since == Since::Replaced {
        journal.read().unwrap().unwrap();
    }
    journal.append(patch, false).unwrap();
    journal.unlock().unwrap();
    since
}

fn close(mut journal: Journal) {
    journal.close().unwrap()().unwrap();
}

fn within(limit: Duration, is_done: impl Fn() -> bool) -> bool {
    let started = Instant::now();
    while !is_done() {
        if started.elapsed() > limit {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
    true
}

#[test]
fn a_change_goes_to_the_journal_and_then_to_the_file() {
    let (_directory, path) = directory();
    fs::write(&path, r#"{"n": 0, "kept": 1.0}"#).unwrap();
    let mut db = journal(&path);
    assert_eq!(update(&mut db, &set(1)), Since::Replaced);
    assert_eq!(update(&mut db, &set(2)), Since::Unchanged);

    assert_eq!(on_disk(&path)["n"], 0);
    assert_eq!(stored(&path)["n"], 2);
    assert!(
        TextFileSync::new(&path)
            .read()
            .unwrap()
            .unwrap()
            .contains("\"n\": 2")
    );

    // Nobody has to ask for it.
    assert!(within(Duration::from_secs(10), || on_disk(&path)["n"] == 2));
    // And it is no news to those who made the changes.
    assert_eq!(update(&mut db, &set(3)), Since::Unchanged);

    close(db);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "{\n  \"n\": 3,\n  \"kept\": 1.0\n}"
    );
    if cfg!(unix) {
        assert_eq!(files(&path), ["db.json"]);
    }
}

#[test]
fn others_get_the_changes_only() {
    let (_directory, path) = directory();
    fs::write(&path, r#"{"n": 0}"#).unwrap();
    let (mut one, mut two) = (journal(&path), journal(&path));
    one.read().unwrap();
    two.read().unwrap();

    update(&mut one, &set(1));
    update(&mut one, &set(2));
    let changes = Since::Changes(format!("{}\n{}\n", set(1), set(2)));
    assert_eq!(update(&mut two, &set(3)), changes);
    assert_eq!(update(&mut one, &set(4)), Since::Changes(set(3) + "\n"));
    assert_eq!(update(&mut one, &set(5)), Since::Unchanged);
    assert_eq!(stored(&path)["n"], 5);

    // Also after it was folded.
    assert!(within(Duration::from_secs(10), || on_disk(&path)["n"] == 5));
    let changes = Since::Changes(format!("{}\n{}\n", set(4), set(5)));
    assert_eq!(update(&mut two, &set(6)), changes);

    // Whoever is not the last does not take the journal away.
    close(one);
    assert_eq!(on_disk(&path)["n"], 6);
    assert_eq!(update(&mut two, &set(7)), Since::Unchanged);
    close(two);
    assert_eq!(on_disk(&path)["n"], 7);
}

#[test]
fn a_file_that_somebody_replaces_counts() {
    let (_directory, path) = directory();
    fs::write(&path, r#"{"n": 0}"#).unwrap();
    let mut db = journal(&path);
    update(&mut db, &set(1));
    // An editor, which knows nothing of journals.
    fs::write(beside(&path, "new"), r#"{"n": 100}"#).unwrap();
    fs::rename(beside(&path, "new"), &path).unwrap();
    assert_eq!(stored(&path)["n"], 100);
    assert_eq!(update(&mut db, &set(101)), Since::Replaced);
    assert_eq!(stored(&path)["n"], 101);

    // This crate, which does.
    JsonFileSync::new(&path).write(&json!({"n": 0})).unwrap();
    assert!(!beside(&path, "journal").exists());
    assert_eq!(stored(&path)["n"], 0);
    assert_eq!(update(&mut db, &set(7)), Since::Replaced);
    close(db);
    assert_eq!(on_disk(&path)["n"], 7);
}

#[test]
fn a_file_that_is_missing_has_to_be_written() {
    let (_directory, path) = directory();
    let mut db = journal(&path);
    assert_eq!(db.read().unwrap(), None);
    lock(&mut db);
    assert_eq!(db.since().unwrap(), Since::Missing);
    db.replace(r#"{"n": 0}"#).unwrap();
    db.unlock().unwrap();
    assert_eq!(update(&mut db, &set(1)), Since::Unchanged);
    fs::remove_file(&path).unwrap();
    lock(&mut db);
    assert_eq!(db.since().unwrap(), Since::Missing);
    db.unlock().unwrap();
    assert_eq!(JsonFileSync::<Value>::new(&path).read().unwrap(), None);
    close(db);
}

#[test]
fn files_that_are_deleted_while_in_use_come_back() {
    let (_directory, path) = directory();
    fs::write(&path, r#"{"n": 0}"#).unwrap();
    let (mut one, mut two) = (journal(&path), journal(&path));
    update(&mut one, &set(1));
    update(&mut two, &set(2));
    if cfg!(windows) {
        return;
    }
    fs::remove_file(beside(&path, "lock")).unwrap();
    update(&mut one, &set(3));
    update(&mut two, &set(4));
    lock(&mut one);
    assert!(!two.try_lock().unwrap(), "both use the same file again");
    one.unlock().unwrap();

    // What was only in there is lost, but nothing after it is.
    fs::remove_file(beside(&path, "journal")).unwrap();
    assert_eq!(update(&mut two, &set(5)), Since::Replaced);
    assert_eq!(update(&mut one, &set(6)), Since::Replaced);
    assert_eq!(stored(&path)["n"], 6);
}

/// The next program reads what a killed one left.
#[test]
fn a_crash_loses_nothing_that_was_written() {
    let (_directory, path) = directory();
    fs::write(&path, r#"{"n": 0}"#).unwrap();
    let mut db = journal(&path);
    for n in 1..=3 {
        update(&mut db, &set(n));
    }
    // As a killed process would.
    let journal_path = beside(&path, "journal");
    let whole = fs::read(&journal_path).unwrap();
    drop(db);

    // The last write can be cut short anywhere.
    let last_line = whole.len() - (17 + set(3).len() + 1);
    for end in last_line..=whole.len() {
        fs::write(&path, r#"{"n": 0}"#).unwrap();
        fs::write(&journal_path, &whole[..end]).unwrap();
        let expected = if end == whole.len() { 3 } else { 2 };
        assert_eq!(stored(&path)["n"], expected);

        let mut next = journal(&path);
        let (_, changes) = next.read().unwrap().unwrap();
        assert_eq!(changes.lines().count(), expected);
        update(
            &mut next,
            &json!([{"op": "add", "path": "/m", "value": end}]).to_string(),
        );
        assert_eq!(stored(&path), json!({"n": expected, "m": end}));
        close(next);
        assert_eq!(on_disk(&path), json!({"n": expected, "m": end}));
    }
}

/// Killed while it put the new file in place, or right after.
#[test]
fn a_crash_while_folding_applies_no_change_twice() {
    let (_directory, path) = directory();
    let push = |n: i32| json!([{"op": "add", "path": "/-", "value": n}]).to_string();
    fs::write(&path, "[0]").unwrap();
    let mut db = journal(&path);
    update(&mut db, &push(1));
    let (old, unfolded) = (
        fs::read(&path).unwrap(),
        fs::read(beside(&path, "journal")).unwrap(),
    );
    assert!(within(Duration::from_secs(10), || on_disk(&path) == json!([0, 1])));
    let (new, folded) = (
        fs::read(&path).unwrap(),
        fs::read(beside(&path, "journal")).unwrap(),
    );
    drop(db);

    for (file, log, expected) in [
        (&old, &unfolded, json!([0, 1])),
        (&old, &folded, json!([0, 1])),
        (&new, &folded, json!([0, 1])),
    ] {
        fs::write(&path, file).unwrap();
        fs::write(beside(&path, "journal"), log).unwrap();
        assert_eq!(stored(&path), expected);
        let mut next = journal(&path);
        update(&mut next, &push(2));
        close(next);
        assert_eq!(on_disk(&path), json!([0, 1, 2]));
    }
}

#[test]
fn a_damaged_journal_is_left_out() {
    let (_directory, path) = directory();
    fs::write(&path, r#"{"n": 0}"#).unwrap();
    for junk in ["", "rufdb-journal-1", "\0\0\0\0", &"x".repeat(500)] {
        fs::write(beside(&path, "journal"), junk).unwrap();
        assert_eq!(stored(&path)["n"], 0);
    }
    let mut db = journal(&path);
    update(&mut db, &set(1));
    close(db);
    assert_eq!(on_disk(&path)["n"], 1);
}

/// In a loop, while others read, fold, and open and close it. Every change has
/// to be there in the end, once.
#[test]
fn threads_do_not_lose_changes() {
    const WRITERS: usize = 4;
    const CHANGES: usize = 1500;
    let (_directory, path) = directory();
    fs::write(&path, "[]").unwrap();
    let start = Barrier::new(WRITERS + 1);
    thread::scope(|scope| {
        for writer in 0..WRITERS {
            let (path, start) = (&path, &start);
            scope.spawn(move || {
                start.wait();
                let mut db = journal(path);
                for i in 0..CHANGES {
                    let value = writer * CHANGES + i;
                    let patch = json!([{"op": "add", "path": "/-", "value": value}]).to_string();
                    update(&mut db, &patch);
                    // One of them closes it all the time.
                    if writer == 0 && i % 50 == 0 {
                        close(std::mem::replace(&mut db, journal(path)));
                    }
                }
                close(db);
            });
        }
        scope.spawn(|| {
            start.wait();
            let mut before = 0;
            for _ in 0..300 {
                let now = stored(&path).as_array().unwrap().len();
                assert!(now >= before, "{now} after {before}");
                before = now;
            }
        });
    });
    let mut all: Vec<_> = on_disk(&path)
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_u64().unwrap() as usize)
        .collect();
    all.sort_unstable();
    assert!(all.into_iter().eq(0..WRITERS * CHANGES));
    if cfg!(unix) {
        assert_eq!(files(&path), ["db.json"]);
    }
}

/// This test starts itself again, as several processes that are killed at any
/// moment. What each of them had acknowledged has to be there.
#[test]
fn killed_processes_lose_nothing() {
    const NAME: &str = "RUFDB_TEST_KILLED";
    if let Ok(path) = env::var(NAME) {
        let mut db = journal(Path::new(&path));
        let me = process::id().to_string();
        let mut acknowledged = fs::File::create(Path::new(&path).with_file_name(&me)).unwrap();
        let mut n = 0_u64;
        loop {
            n += 1;
            let patch = json!([{"op": "add", "path": format!("/{me}"), "value": n}]);
            update(&mut db, &patch.to_string());
            // In place and always as long, so that there is no moment without it.
            acknowledged.rewind().unwrap();
            acknowledged
                .write_all(format!("{n:020}").as_bytes())
                .unwrap();
        }
    }

    let (_directory, path) = directory();
    fs::write(&path, "{}").unwrap();
    for _ in 0..3 {
        let mut children: Vec<_> = (0..3)
            .map(|_| {
                process::Command::new(env::current_exe().unwrap())
                    .args(["killed_processes_lose_nothing", "--exact"])
                    .env(NAME, &path)
                    .stdout(process::Stdio::null())
                    .spawn()
                    .unwrap()
            })
            .collect();
        // Long enough for the background to fold a few times.
        thread::sleep(Duration::from_millis(2500));
        for child in &mut children {
            child.kill().unwrap();
            child.wait().unwrap();
        }
        let data = stored(&path);
        for child in &children {
            let id = child.id().to_string();
            let acknowledged = fs::read_to_string(path.with_file_name(&id)).unwrap();
            let acknowledged: u64 = acknowledged.parse().unwrap();
            let there = data[&id].as_u64().unwrap();
            assert!(there >= acknowledged, "{there} of {acknowledged}");
            assert!(acknowledged > 100, "it did something: {acknowledged}");
        }
    }
}

#[cfg(unix)]
#[test]
fn whoever_may_not_read_the_file_may_not_read_the_journal() {
    use std::os::unix::fs::PermissionsExt;
    let (_directory, path) = directory();
    fs::write(&path, r#"{"n": 0}"#).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let mut db = journal(&path);
    update(&mut db, &set(1));
    assert_eq!(mode(&beside(&path, "journal")), 0o600);
    close(db);
    assert_eq!(mode(&path), 0o600);
}

#[test]
fn a_durable_journal_works_like_any_other() -> Result<(), Error> {
    let (_directory, path) = directory();
    let mut db = Journal::new(&path, true)?;
    lock(&mut db);
    assert_eq!(db.since()?, Since::Missing);
    db.replace(r#"{"n": 0}"#)?;
    db.append(&set(1), true)?;
    db.unlock()?;
    assert_eq!(stored(&path)["n"], 1);
    close(db);
    assert_eq!(on_disk(&path)["n"], 1);
    Ok(())
}

/// Also those that have had nothing to fold for a while.
#[cfg(unix)]
#[test]
fn the_end_of_the_process_tidies_up() {
    const NAME: &str = "RUFDB_TEST_THE_END";
    if let Ok(path) = env::var(NAME) {
        let mut dbs: Vec<_> = (0..2).map(|_| journal(Path::new(&path))).collect();
        for n in 1..=4 {
            update(&mut dbs[n as usize % 2], &set(n));
        }
        thread::sleep(Duration::from_millis(2300));
        rufdb::journal::fold_all();
        return;
    }
    let (_directory, path) = directory();
    fs::write(&path, r#"{"n": 0}"#).unwrap();
    // On its own, because it is about all journals of a process.
    let status = process::Command::new(env::current_exe().unwrap())
        .args(["the_end_of_the_process_tidies_up", "--exact"])
        .env(NAME, &path)
        .stdout(process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(on_disk(&path)["n"], 4);
    assert_eq!(files(&path), ["db.json"]);
}
