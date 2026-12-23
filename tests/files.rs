//! The file adapters: atomicity, locking, permissions and errors.

use std::error::Error as _;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use rufdb::adapters::{DataFileSync, JsonFileSync, MAX_DEPTH, TextFileSync};
use rufdb::{Error, Operation, SyncAdapter};
use serde_json::{Value, json};
use tempfile::tempdir;

fn names(directory: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        // Windows keeps that one.
        .filter(|name| cfg!(unix) || !name.ends_with(".lock"))
        .collect();
    names.sort();
    names
}

#[test]
fn a_missing_file_reads_as_none_and_missing_directories_are_created() {
    let dir = tempdir().unwrap();
    let file = TextFileSync::new(dir.path().join("a/b/c.txt"));
    assert_eq!(file.read().unwrap(), None);
    file.write(&"text".into()).unwrap();
    assert_eq!(file.read().unwrap().as_deref(), Some("text"));
    assert_eq!(names(&dir.path().join("a/b")), ["c.txt"]);
}

#[test]
fn durable_files_read_and_write_like_any_other() {
    let dir = tempdir().unwrap();
    let file = JsonFileSync::new(dir.path().join("new/db.json")).durable();
    file.write(&1).unwrap();
    file.write(&2).unwrap();
    assert_eq!(file.read().unwrap(), Some(2));
}

#[test]
fn data_files_take_any_format_and_report_its_errors() {
    let dir = tempdir().unwrap();
    let numbers = DataFileSync::new(
        dir.path().join("numbers.txt"),
        |text| {
            let numbers = text.lines().map(|n| n.parse().map_err(Error::custom));
            numbers.collect()
        },
        |numbers: &Vec<u8>| Ok(numbers.iter().map(|n| format!("{n}\n")).collect()),
    );
    numbers.write(&vec![1, 2]).unwrap();
    assert_eq!(fs::read_to_string(numbers.path()).unwrap(), "1\n2\n");
    assert_eq!(numbers.read().unwrap(), Some(vec![1, 2]));

    fs::write(numbers.path(), "300").unwrap();
    let error = numbers.read().unwrap_err();
    assert_eq!(error.to_string(), "number too large to fit in target type");
}

#[test]
fn a_reader_never_sees_a_partial_write() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("db.json");
    let versions = [vec!["a"; 20_000], vec!["b"; 10]].map(|v| json!(v));
    JsonFileSync::new(&path).write(&versions[0]).unwrap();

    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        for version in &versions {
            scope.spawn(|| {
                for _ in 0..50 {
                    JsonFileSync::new(&path).write(version).unwrap();
                }
                done.store(true, Ordering::Relaxed);
            });
        }
        while !done.load(Ordering::Relaxed) {
            let seen: Value = JsonFileSync::new(&path).read().unwrap().unwrap();
            assert!(versions.contains(&seen));
        }
    });
    assert_eq!(names(dir.path()), ["db.json"], "staging files left behind");
}

#[test]
fn a_failed_write_changes_nothing_and_cleans_up() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("target");
    fs::create_dir_all(target.join("in the way")).unwrap();
    let error = TextFileSync::new(&target)
        .write(&"text".into())
        .unwrap_err();
    assert!(
        matches!(
            error,
            Error::Io {
                op: Operation::Write,
                ..
            }
        ),
        "{error:?}"
    );
    assert_eq!(error.path(), Some(target.as_path()));
    assert_eq!(names(dir.path()), ["target"]);
}

#[test]
fn transactions_do_not_lose_each_others_updates() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("counter.json");
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let mut db = rufdb::open(&path, 0).unwrap();
                for _ in 0..50 {
                    let increment = |n: &mut i32| {
                        *n += 1;
                        Ok(())
                    };
                    db.transaction(increment).unwrap();
                }
            });
        }
    });
    assert_eq!(rufdb::open(&path, 0).unwrap().data, 200);
    // The lock file stays, and nothing else.
    assert!(dir.path().join(".counter.json.lock").exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn errors_name_the_file_and_expose_their_cause() {
    let dir = tempdir().unwrap();

    let error = rufdb::open(dir.path(), 0).err().unwrap();
    assert!(
        error
            .io_kind()
            .is_some_and(|kind| kind != ErrorKind::NotFound)
    );
    assert!(error.source().unwrap().is::<std::io::Error>());
    assert!(error.to_string().contains(dir.path().to_str().unwrap()));

    let path = dir.path().join("db.json");
    for bad in ["", "{\"a\" 1}", "1 2", "[1]"] {
        fs::write(&path, bad).unwrap();
        let error = rufdb::open(&path, 0).err().unwrap();
        assert!(matches!(error, Error::Json { .. }), "{bad:?}: {error:?}");
        assert_eq!(error.path(), Some(path.as_path()));
        assert!(error.source().unwrap().is::<serde_json::Error>());
        assert!(error.to_string().contains("db.json"), "{error}");
    }

    fs::write(&path, b"\"\xff\"").unwrap();
    let error = rufdb::open(&path, String::new()).err().unwrap();
    assert_eq!(error.io_kind(), Some(ErrorKind::InvalidData));
}

/// As when the variable that should hold the path is not set.
#[test]
fn a_path_that_names_no_file_is_an_error_from_the_start() {
    let error = rufdb::open("", 0).err().unwrap();
    assert_eq!(error.io_kind(), Some(ErrorKind::InvalidInput));
    let file = TextFileSync::new("..");
    for error in [
        file.write(&"text".into()).unwrap_err(),
        file.lock().err().unwrap(),
    ] {
        let message = error.to_string();
        assert!(message.ends_with("does not name a file"), "{message}");
    }
}

#[test]
fn files_nested_too_deeply_are_refused_in_both_directions() {
    let dir = tempdir().unwrap();
    let file = JsonFileSync::<Value>::new(dir.path().join("deep.json"));
    let nested = |levels| "[".repeat(levels) + &"]".repeat(levels);

    fs::write(file.path(), nested(MAX_DEPTH)).unwrap();
    let deepest = file.read().unwrap().unwrap();
    file.write(&deepest).unwrap();
    let deeper = json!([deepest]);
    assert!(matches!(file.write(&deeper), Err(Error::DepthLimit { .. })));
    assert_eq!(file.read().unwrap(), Some(deepest));

    fs::write(file.path(), nested(100_000)).unwrap();
    let error = file.read().unwrap_err();
    assert!(matches!(error, Error::DepthLimit { .. }), "{error:?}");
    assert_eq!(error.path(), Some(file.path()));
    assert!(error.to_string().ends_with("deep.json"), "{error}");
}

#[test]
fn floats_survive_to_the_last_bit() {
    let dir = tempdir().unwrap();
    let mut seed = 0x2545_F491_4F6C_DD1D_u64;
    let floats: Vec<f64> = std::iter::repeat_with(|| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        f64::from_bits(seed)
    })
    .filter(|f| f.is_finite())
    .take(5_000)
    .collect();
    let file = JsonFileSync::new(dir.path().join("floats.json"));
    file.write(&floats).unwrap();
    assert_eq!(file.read().unwrap(), Some(floats));
}

#[cfg(unix)]
mod unix {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_new_file_gets_ordinary_permissions_and_an_old_one_keeps_its_own() {
        let dir = tempdir().unwrap();
        let ordinary = dir.path().join("ordinary");
        fs::write(&ordinary, "").unwrap();

        let file = TextFileSync::new(dir.path().join("db"));
        file.write(&String::new()).unwrap();
        assert_eq!(mode(file.path()), mode(&ordinary));

        for private in [0o600, 0o640] {
            fs::set_permissions(file.path(), fs::Permissions::from_mode(private)).unwrap();
            file.write(&String::new()).unwrap();
            assert_eq!(mode(file.path()), private);
        }
    }

    /// Run `test` while `directory` has the permissions `mode`. Skipped for
    /// root, whom permissions do not stop.
    fn with_mode(directory: &Path, mode: u32, test: impl FnOnce()) {
        let set = |mode| fs::set_permissions(directory, fs::Permissions::from_mode(mode));
        set(0).unwrap();
        let is_root = fs::read_dir(directory).is_ok();
        set(mode).unwrap();
        if !is_root {
            test();
        }
        set(0o700).unwrap();
    }

    /// The file may be writable. It is the directory that is not, and nobody
    /// would look there if the error only named the file.
    #[test]
    fn errors_name_what_could_not_be_created() {
        let dir = tempdir().unwrap();
        let file = TextFileSync::new(dir.path().join("db"));
        file.write(&"old".into()).unwrap();
        with_mode(dir.path(), 0o500, || {
            let error = file.write(&"new".into()).unwrap_err();
            assert_eq!(error.io_kind(), Some(ErrorKind::PermissionDenied));
            assert_eq!(error.path().unwrap().parent(), Some(dir.path()));
            assert!(error.to_string().contains("failed to lock "), "{error}");

            let new = dir.path().join("new");
            let file = TextFileSync::new(new.join("db"));
            for error in [
                file.write(&"text".into()).unwrap_err(),
                file.lock().err().unwrap(),
            ] {
                assert_eq!(error.path(), Some(new.as_path()), "{error}");
            }
        });
        assert_eq!(file.read().unwrap().as_deref(), Some("old"));
    }

    /// Flushing the directory takes the permission to read it, and finding out
    /// after the rename would be too late.
    #[test]
    fn a_write_that_cannot_be_made_durable_is_not_made() {
        let dir = tempdir().unwrap();
        let file = JsonFileSync::new(dir.path().join("db.json")).durable();
        file.write(&1).unwrap();
        let mut db = rufdb::RufDBSync::new(file, 1);
        with_mode(dir.path(), 0o300, || {
            let change = |n: &mut i32| {
                *n = 2;
                Ok(())
            };
            let error = db.transaction(change).unwrap_err();
            assert_eq!(error.path(), Some(dir.path()), "{error}");
        });
        assert_eq!((db.data, db.adapter.read().unwrap()), (1, Some(1)));
        assert_eq!(names(dir.path()), [".db.json.lock", "db.json"]);
    }

    #[test]
    fn a_symlink_is_replaced_and_not_written_through() {
        let dir = tempdir().unwrap();
        let other = dir.path().join("other");
        fs::write(&other, "untouched").unwrap();
        let link = dir.path().join("db");
        symlink(&other, &link).unwrap();

        TextFileSync::new(&link).write(&"text".into()).unwrap();
        assert!(!link.is_symlink());
        assert_eq!(fs::read_to_string(&other).unwrap(), "untouched");
    }
}

#[cfg(windows)]
#[test]
fn a_write_waits_for_whoever_has_the_file_open() {
    use std::os::windows::fs::OpenOptionsExt;

    let dir = tempdir().unwrap();
    let file = TextFileSync::new(dir.path().join("db"));
    file.write(&"old".into()).unwrap();
    // The way a virus scanner does it: readable meanwhile, but not replaceable.
    const FILE_SHARE_READ: u32 = 1;
    let scanner = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(file.path())
        .unwrap();
    let release = thread::spawn(move || {
        thread::sleep(std::time::Duration::from_millis(200));
        drop(scanner);
    });
    file.write(&"new".into()).unwrap();
    release.join().unwrap();
    assert_eq!(file.read().unwrap().as_deref(), Some("new"));
}
