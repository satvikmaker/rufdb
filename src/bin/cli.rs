//! rufdb CLI — command-line interface for interacting with JSON databases.
//!
//! `usage()` below is the single source of truth for the command reference.

use std::env;
use std::path::Path;
use std::process;

/// Parse a JSON argument from the command line.
///
/// Plain `from_str`: it rejects trailing garbage, and its recursion limit is
/// the same order as [`rufdb::adapters::MAX_DEPTH`], so an argument the CLI
/// accepts is exactly one the database will store. This used to lift the limit,
/// which meant a deeply nested argument could overflow the stack instead.
fn parse_json_arg(s: &str) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    Ok(serde_json::from_str(s)?)
}

/// Print a line to stdout, treating a closed pipe as a clean exit.
///
/// `println!` panics on `EPIPE`, so an ordinary `rufdb db.json get | head -1`
/// died with exit 101. On the mutating commands it was worse: the status line
/// is printed *after* `write()` succeeds, so `rufdb db.json set x 3 | logger`
/// reported a crash for a change that had already landed.
fn emit(line: &str) {
    use std::io::Write;
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let written = out
        .write_all(line.as_bytes())
        .and_then(|()| out.write_all(b"\n"))
        .and_then(|()| out.flush());
    match written {
        Ok(()) => {}
        // The reader went away. That is what the reader wanted.
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => process::exit(0),
        Err(e) => {
            eprintln!("Error: failed to write to stdout: {e}");
            process::exit(1);
        }
    }
}

fn main() {
    // `env::args()` panics on a non-Unicode argument, and argument 1 is a file
    // path — arbitrary bytes on Linux. Collect the raw form and decide what
    // each position actually needs.
    let args: Vec<std::ffi::OsString> = env::args_os().collect();

    /// Every argument except the file path has to be UTF-8 to be meaningful.
    fn text(arg: &std::ffi::OsStr) -> &str {
        match arg.to_str() {
            Some(s) => s,
            None => {
                eprintln!(
                    "Error: argument is not valid UTF-8: {}",
                    arg.to_string_lossy()
                );
                process::exit(1);
            }
        }
    }

    // Accept `--help` in either position: `rufdb --help` and the equally
    // natural `rufdb db.json --help` both used to have to be the former.
    for arg in args.iter().skip(1).take(2) {
        match arg.to_str() {
            Some("--help" | "-h") => {
                emit(&usage());
                return;
            }
            Some("--version" | "-V") => {
                emit(&format!("rufdb {}", env!("CARGO_PKG_VERSION")));
                return;
            }
            _ => {}
        }
    }

    if args.len() < 3 {
        print_usage();
        process::exit(1);
    }

    let file = std::path::Path::new(&args[1]);
    let command = text(&args[2]);
    let args: Vec<&str> = args.iter().skip(3).map(|a| text(a)).collect();

    // `args` now holds only what follows the command.
    let result = match command {
        "init" => cmd_init(file, args.first().copied()),
        "get" => cmd_get(file, args.first().copied()),
        "set" => {
            if args.len() < 2 {
                eprintln!("Error: 'set' requires <key.path> and <json>");
                process::exit(1);
            }
            cmd_set(file, args[0], args[1])
        }
        "delete" => {
            if args.is_empty() {
                eprintln!("Error: 'delete' requires <key.path>");
                process::exit(1);
            }
            cmd_delete(file, args[0])
        }
        _ => {
            eprintln!("Unknown command: {command}");
            print_usage();
            process::exit(1);
        }
    };

    if let Err(e) = result {
        eprintln!("Error: {e}");
        process::exit(1);
    }
}

/// Printed to stderr on a usage error, and to stdout for an explicit `--help`.
fn usage() -> String {
    format!(
        "rufdb {} - A fast, file-system based JSON database (Rust implementation of lowdb)

Usage:
  rufdb <file> init [json]            Initialize a new database
  rufdb <file> get [key.path]         Read the whole DB or a nested key
  rufdb <file> set <key.path> <json>  Set a value at a key path
  rufdb <file> delete <key.path>      Delete a key

Options:
  -h, --help                          Show this help
  -V, --version                       Show the version

Examples:
  rufdb db.json init '{{\"posts\":[],\"users\":[]}}'
  rufdb db.json get
  rufdb db.json get posts
  rufdb db.json set posts.0.title '\"Updated Title\"'
  rufdb db.json delete posts.0",
        env!("CARGO_PKG_VERSION")
    )
}

fn print_usage() {
    eprintln!("{}", usage());
}

/// Open `file` and load its contents.
///
/// A database that does not exist yet reads as an empty object, which is what
/// lets `set` work on a fresh path.
fn open_db(file: &Path) -> Result<rufdb::JsonDb, Box<dyn std::error::Error>> {
    let adapter = rufdb::adapters::JSONFileSync::new(file);
    let mut db = rufdb::LowSync::new(adapter, serde_json::Value::Object(serde_json::Map::new()));
    db.read()?;
    Ok(db)
}

fn cmd_init(file: &Path, default_json: Option<&str>) -> Result<(), Box<dyn std::error::Error>> {
    let default = default_json.unwrap_or("{}");
    let data = parse_json_arg(default)?;

    let adapter = rufdb::adapters::JSONFileSync::<serde_json::Value>::new(file);
    let db = rufdb::LowSync::new(adapter, data);
    db.write()?;

    emit(&format!("Initialized {}", file.display()));
    Ok(())
}

fn cmd_get(file: &Path, key_path: Option<&str>) -> Result<(), Box<dyn std::error::Error>> {
    // `open_db` reads a missing file as `{}` so that `set` works on a fresh
    // path. For `get` that made a typo'd filename indistinguishable from an
    // empty database: both printed `{}` and exited 0.
    if !file.exists() {
        return Err(format!("No such database: {}", file.display()).into());
    }
    let db = open_db(file)?;

    let value = match key_path {
        None => &db.data,
        Some(path) => {
            resolve_path(&db.data, path)?.ok_or_else(|| format!("Key '{path}' not found"))?
        }
    };

    emit(&serde_json::to_string_pretty(value)?);
    Ok(())
}

fn cmd_set(
    file: &Path,
    key_path: &str,
    json_value: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let new_value = parse_json_arg(json_value)?;

    let mut db = open_db(file)?;

    set_path(&mut db.data, key_path, new_value)?;
    db.write()?;

    emit(&format!("Updated '{key_path}'"));
    Ok(())
}

fn cmd_delete(file: &Path, key_path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let mut db = open_db(file)?;

    delete_path(&mut db.data, key_path)?;
    db.write()?;

    emit(&format!("Deleted '{key_path}'"));
    Ok(())
}

/// Name a JSON value's type the way a user would say it.
fn type_name(value: &serde_json::Value) -> &'static str {
    match value {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "a boolean",
        serde_json::Value::Number(_) => "a number",
        serde_json::Value::String(_) => "a string",
        serde_json::Value::Array(_) => "an array",
        serde_json::Value::Object(_) => "an object",
    }
}

/// Read a path segment as an array index.
///
/// Canonical decimal only. `usize::from_str` also accepts a leading `+` and
/// leading zeros, which made `arr.1`, `arr.+1` and `arr.01` three spellings of
/// the same element — harmless until a path is used as an identity.
fn as_index(segment: &str) -> Option<usize> {
    if segment.is_empty() || !segment.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if segment.len() > 1 && segment.starts_with('0') {
        return None;
    }
    segment.parse().ok()
}

/// Resolve a dot-separated path like "posts.0.title" to a JSON value reference.
///
/// `Err` is a malformed path, `Ok(None)` a path that simply is not there — the
/// two used to collapse together, so `get 'a..b'` reported "Key 'a..b' not
/// found" while `set` and `delete` correctly called it an empty segment.
fn resolve_path<'a>(
    data: &'a serde_json::Value,
    path: &str,
) -> Result<Option<&'a serde_json::Value>, Box<dyn std::error::Error>> {
    let mut current = data;
    for key in path_segments(path)? {
        match descend(current, key) {
            Some(next) => current = next,
            None => return Ok(None),
        }
    }
    Ok(Some(current))
}

/// Resolve one path segment against a container.
///
/// The *container* decides how the segment is read, not the segment's spelling.
/// Indexing first would make `{"0": "zero"}` unreachable, since
/// `Value::get(0usize)` only ever matches arrays.
fn descend<'a>(current: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    match current {
        serde_json::Value::Object(_) => current.get(key),
        serde_json::Value::Array(_) => current.get(as_index(key)?),
        _ => None,
    }
}

/// Mutable counterpart of [`descend`], used to walk to a path's parent.
fn descend_mut<'a>(
    current: &'a mut serde_json::Value,
    key: &str,
) -> Result<&'a mut serde_json::Value, Box<dyn std::error::Error>> {
    match current {
        serde_json::Value::Object(_) => current
            .get_mut(key)
            .ok_or_else(|| format!("Key '{key}' not found").into()),
        serde_json::Value::Array(_) => {
            let idx = as_index(key).ok_or_else(|| format!("Cannot index an array with '{key}'"))?;
            current
                .get_mut(idx)
                .ok_or_else(|| format!("Index {idx} out of bounds").into())
        }
        // Name the value that cannot be descended into. Reporting `key` was
        // backwards: `key` is what we were looking *for*, `current` is
        // the scalar that has no members.
        other => Err(format!(
            "Cannot look up '{key}': the value it is under is {}, not an object or array",
            type_name(other)
        )
        .into()),
    }
}

/// Split a dot path into segments, rejecting empty ones (`a..b`, `.a`, `a.`).
fn path_segments(path: &str) -> Result<Vec<&str>, Box<dyn std::error::Error>> {
    let keys: Vec<&str> = path.split('.').collect();
    if keys.iter().any(|k| k.is_empty()) {
        return Err(format!("Invalid path '{path}': empty segment").into());
    }
    Ok(keys)
}

/// Set a value at a dot-separated path.
///
/// Missing intermediate objects are created, so `set a.b.c 1` works on an empty
/// database instead of failing on the first absent segment.
fn set_path(
    data: &mut serde_json::Value,
    path: &str,
    value: serde_json::Value,
) -> Result<(), Box<dyn std::error::Error>> {
    let keys = path_segments(path)?;

    let mut current = data;
    for (i, key) in keys[..keys.len() - 1].iter().enumerate() {
        // The *next* segment decides what shape to create: `posts.0.title`
        // wants `posts` to be an array, `user.name.first` wants an object.
        // Always creating an object meant `set posts.0.title` on a fresh
        // database produced `{"posts":{"0":{...}}}` — permanently losing append
        // semantics — while the same command against an existing `"posts": []`
        // failed outright with "Index 0 out of bounds". Two shapes for one
        // command, and two of the five examples in `--help` did not work.
        let vivified = || {
            if as_index(keys[i + 1]).is_some() {
                serde_json::Value::Array(Vec::new())
            } else {
                serde_json::Value::Object(Default::default())
            }
        };
        match current {
            serde_json::Value::Object(obj) if !obj.contains_key(*key) => {
                obj.insert((*key).to_string(), vivified());
            }
            // Appending exactly one past the end reads as a push, the same rule
            // the final segment follows. A wider gap is left to fail: filling it
            // with nulls would be a guess.
            serde_json::Value::Array(arr) if as_index(key) == Some(arr.len()) => {
                arr.push(vivified());
            }
            // Anything else is either already present or not a container;
            // `descend_mut` below reports it.
            _ => {}
        }
        current = descend_mut(current, key)?;
    }

    let last_key = keys[keys.len() - 1];
    match current {
        serde_json::Value::Array(arr) => {
            let idx = as_index(last_key)
                .ok_or_else(|| format!("Cannot index an array with '{last_key}'"))?;
            match idx.cmp(&arr.len()) {
                std::cmp::Ordering::Less => arr[idx] = value,
                // Setting exactly one past the end appends, which reads as a push.
                std::cmp::Ordering::Equal => arr.push(value),
                // Further out we would silently land the value somewhere else
                // and then report the path the caller asked for as updated.
                std::cmp::Ordering::Greater => {
                    return Err(format!(
                        "Index {idx} out of bounds (array has {} elements)",
                        arr.len()
                    )
                    .into());
                }
            }
        }
        serde_json::Value::Object(obj) => {
            obj.insert(last_key.to_string(), value);
        }
        _ => return Err(format!("Cannot set key '{last_key}' on non-object").into()),
    }

    Ok(())
}

/// Delete a value at a dot-separated path.
fn delete_path(data: &mut serde_json::Value, path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let keys = path_segments(path)?;

    let mut current = data;
    for key in &keys[..keys.len() - 1] {
        current = descend_mut(current, key)?;
    }

    let last_key = keys[keys.len() - 1];
    match current {
        serde_json::Value::Array(arr) => {
            let idx = as_index(last_key)
                .ok_or_else(|| format!("Cannot index an array with '{last_key}'"))?;
            if idx < arr.len() {
                arr.remove(idx);
            } else {
                return Err(format!("Index {idx} out of bounds").into());
            }
        }
        serde_json::Value::Object(obj) => {
            obj.remove(last_key)
                .ok_or_else(|| format!("Key '{last_key}' not found"))?;
        }
        _ => return Err(format!("Cannot delete key '{last_key}' from non-object").into()),
    }

    Ok(())
}
