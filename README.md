# rufdb

A small, file-backed JSON database for Rust — a port of [lowdb](https://github.com/typicode/lowdb) with atomic writes, sync and async APIs, pluggable storage, a command-line tool, and native bindings for Node.js, Python, and C.

```rust,no_run
use rufdb::presets::json_file_sync_preset;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Default)]
struct Db {
    posts: Vec<Post>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Post {
    id: u64,
    title: String,
}

fn main() -> Result<(), rufdb::RufDbError> {
    // Open db.json, or start from the default if it does not exist yet.
    let mut db = json_file_sync_preset("db.json", Db::default())?;

    // Change the data with ordinary Rust, and write it back, in one call.
    db.update(|data| {
        data.posts.push(Post { id: 1, title: "hello rufdb".into() });
    })?;

    // Query it with ordinary Rust too.
    let titles: Vec<&str> = db.data.posts.iter().map(|p| p.title.as_str()).collect();
    println!("{titles:?}");
    Ok(())
}
```

`db.json` is plain JSON that you can open, diff, and edit by hand:

```json
{
  "posts": [
    {
      "id": 1,
      "title": "hello rufdb"
    }
  ]
}
```

## Why rufdb

- **Your data is just a Rust value.** `db.data` is your own `serde` type, or untyped `serde_json::Value`. There is no query language: filter with iterators, change with assignment.
- **Writes are atomic.** Every write goes to a private staging file that is then renamed over the database, so no reader ever sees half a file. Enable the `fsync` feature to make writes survive power loss as well.
- **Sync or async.** `LowSync` needs nothing beyond `std`. `Low` runs on Tokio, with a write coalescer that collapses bursts of concurrent writes into one.
- **Pluggable storage.** JSON files, any text format you can parse (TOML, CSV, line lists), memory, browser-style key-value storage, or an adapter of your own in a dozen lines.
- **Exact round trips.** Floats come back bit-for-bit, 64-bit integers stay integers, and Unicode survives intact.
- **Hard to crash.** Nesting is capped so that hostile input cannot overflow the stack, and the bindings refuse circular or non-JSON values with an error instead of taking the process down.
- **One engine, five front ends.** The same core powers the Rust API, a CLI, Node.js and Python bindings, and a C API.

rufdb suits small to medium local state: application settings, CLI tools, desktop apps, prototypes, test fixtures. The whole document lives in memory and every write rewrites the whole file, so it is not the right tool for large datasets; and it has no locking between processes, so it is not a server database. See [Guarantees and limits](#guarantees-and-limits).

## Contents

- [Installation](#installation)
- [Quick start](#quick-start)
- [How it works](#how-it-works)
- [Rust API](#rust-api)
  - [Imports at a glance](#imports-at-a-glance)
  - [LowSync: the synchronous database](#lowsync-the-synchronous-database)
  - [Low: the asynchronous database](#low-the-asynchronous-database)
  - [Presets](#presets)
  - [Adapters](#adapters)
  - [Writing your own adapter](#writing-your-own-adapter)
  - [Merge patches](#merge-patches)
  - [JsonDb](#jsondb)
  - [Errors](#errors)
  - [Patterns](#patterns)
- [Guarantees and limits](#guarantees-and-limits)
- [Command-line tool](#command-line-tool)
- [Node.js](#nodejs)
- [Python](#python)
- [C API](#c-api)
- [Differences from lowdb](#differences-from-lowdb)
- [Project layout](#project-layout)
- [Development](#development)
- [License](#license)

## Installation

> **Not published yet.** rufdb 0.2.0 has not been released to crates.io, npm, or PyPI. The registry commands below are what they will be once it is; until then, use the from-source instructions under each heading.

### Rust library

```toml
[dependencies]
rufdb = "0.2"
serde = { version = "1", features = ["derive"] }
```

From source, until the crate is published:

```toml
[dependencies]
rufdb = { git = "https://github.com/satvikmaker/rufdb" }
```

The async API also needs a Tokio runtime to run on. rufdb depends on Tokio itself, but only enables what it uses, so add the runtime features to your own manifest:

```toml
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

### Command-line tool

```sh
cargo install rufdb                                        # once published
cargo install --git https://github.com/satvikmaker/rufdb   # from source
```

### Node.js

```sh
npm install @rufdb/node   # once published
```

From source (needs Rust 1.88+ and Node.js 22.13+):

```sh
cd bindings/node
npm install
npm run build    # writes index.js, index.d.ts, and a platform-specific .node file
```

### Python

```sh
pip install rufdb   # once published; the module is imported as rufdb_py
```

From source (needs Rust 1.85+ and CPython 3.11+), run from the repository root:

```sh
pip install ./bindings/python
```

pip fetches maturin as the build backend and compiles the extension for the Python interpreter it is running under. While working on the binding itself, `maturin develop --release` inside `bindings/python` rebuilds and reinstalls into the active virtual environment in one step.

### C

```sh
cargo rustc --release --lib --features ffi --crate-type cdylib --crate-type staticlib
```

This writes `librufdb.so` (Linux), `librufdb.dylib` (macOS) or `rufdb.dll` (Windows), plus the static `librufdb.a`, to `target/release/`. A plain `cargo build` does not produce them. See [C API](#c-api).

### Feature flags

| Feature   | Default | Enables |
|-----------|---------|---------|
| `async`   | yes     | The Tokio-backed file adapters (`TextFile`, `DataFile`, `JSONFile`) and the async presets. Pulls in Tokio with `fs`, `sync`, and `rt`. |
| `fsync`   | no      | Flushes every write to the device before the rename, and the directory entry after it. Crash-durable, but 17–40× slower per write; see [Durability](#durability). |
| `browser` | no      | `WebStorage`, `LocalStorage`, `SessionStorage`, and their presets. Adds no wasm dependencies. |
| `ffi`     | no      | The C API in `rufdb::ffi`. |

`Low`, `LowSync`, the traits, the in-memory adapters, and the synchronous file adapters are always available; only the Tokio-backed file adapters need `async`. To build for `wasm32-unknown-unknown`, turn the defaults off, because Tokio's `fs` does not compile there:

```sh
cargo build --target wasm32-unknown-unknown --no-default-features --features browser
```

### Supported versions

| Component                  | Requires |
|----------------------------|----------|
| Rust library, CLI, C API   | Rust 1.85 or newer |
| Node.js binding            | Node.js 22.13 or newer to run; Rust 1.88 or newer to build |
| Python binding             | CPython 3.11 or newer to run; Rust 1.85 or newer to build |

## Quick start

The Rust example at the top of this page is the synchronous quick start. The same database from the other front ends:

### Rust, async

```rust,no_run
use rufdb::presets::json_file_preset;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Default)]
struct Stats {
    visits: u64,
}

#[tokio::main]
async fn main() -> Result<(), rufdb::RufDbError> {
    let mut db = json_file_preset("stats.json", Stats::default()).await?;
    db.update(|stats| stats.visits += 1).await?;
    println!("visit number {}", db.data.visits);
    Ok(())
}
```

### Command line

```console
$ rufdb db.json init '{"posts":[]}'
Initialized db.json
$ rufdb db.json set posts.0 '{"id":1,"title":"hello"}'
Updated 'posts.0'
$ rufdb db.json get posts.0.title
"hello"
```

### Node.js

```js
const { RufDb } = require('@rufdb/node')

const db = new RufDb('db.json', { posts: [] })
db.read()
db.update({ posts: [{ id: 1, title: 'hello' }] })
console.log(db.getData()) // { posts: [ { id: 1, title: 'hello' } ] }
```

### Python

```python
from rufdb_py import RufDb

db = RufDb("db.json", {"posts": []})
db.read()
db.update({"posts": [{"id": 1, "title": "hello"}]})
print(db.get_data())  # {'posts': [{'id': 1, 'title': 'hello'}]}
```

## How it works

A database is two things: **`data`**, your value held in memory, and an **adapter**, which knows how to load and store it. Nothing touches storage until you ask it to:

| Call                             | What it does |
|----------------------------------|--------------|
| `LowSync::new(adapter, default)` | Holds `default` in `data`. Reads nothing and writes nothing. |
| `db.read()`                      | Loads from the adapter into `data`. If nothing is stored yet, `data` keeps its current value. |
| `db.write()`                     | Stores `data` through the adapter, replacing whatever was there. |
| `db.update(f)`                   | Runs `f(&mut data)`, then `write()`. |
| `db.data`                        | A public field: read it, assign it, mutate it. |

The presets, such as `json_file_sync_preset`, are `new` followed by `read`, which is what you want when opening a database. None of them writes the default: a database that has only been opened does not exist on disk until its first write.

### The file format

The JSON-file adapters write the document pretty-printed with two-space indentation, the same shape as lowdb's `JSON.stringify(data, null, 2)`, and with no trailing newline. Object keys are written in sorted byte order, so the file stays stable in `git diff` however the fields were built up. (lowdb keeps JavaScript's property order instead.)

### How a write happens

1. Create the parent directory if it is missing.
2. Create a staging file beside the target, named `.<file>.<random>.tmp`. It is created exclusively, failing if anything already exists at that path, and on Unix with mode `0600`.
3. Write the whole document into it. With the `fsync` feature, flush it to the device.
4. Copy the existing database's permissions onto the staging file.
5. Rename the staging file over the target, which is atomic. With `fsync`, flush the directory entry too.

If any step fails, the staging file is removed and the error names the step and the path. The consequences worth knowing:

- A reader, in this process or any other, sees either the old file or the new one, never a partial write.
- A database you restricted with `chmod 600` stays `0600`. A brand-new database is created `0600` on Unix; `chmod` it once if other users need to read it.
- If the database path is a symlink, the first write replaces the link with a regular file and leaves the link's target untouched. lowdb behaves the same way.
- Because the staging name is unpredictable and created exclusively, another user who can write to the same directory cannot redirect a write by planting a symlink.

### Missing files, defaults, and null

`read()` treats a missing file as "nothing stored yet" and leaves `data` alone, so reading a fresh path is never an error. Every other failure is an `Err`: a directory where the file should be, a permission problem, malformed JSON.

Whatever *is* stored replaces `data`, including values JavaScript would call falsy. A file containing `0`, `""`, or `false` loads as exactly that, and an untyped `serde_json::Value` database loads `null` as `Value::Null`, where lowdb would keep the default. A typed database fails to load a `null` file with a `Json` error, because `null` is not a valid value of your type.

## Rust API

### Imports at a glance

```rust
// The database types and traits, at the crate root.
use rufdb::{Adapter, AdapterFuture, JsonDb, Low, LowSync, RufDbError, SyncAdapter, json_merge_patch};

// Adapters. `Memory` and `MemorySync` are also re-exported at the crate root.
use rufdb::adapters::{DataFileSync, JSONFileSync, MAX_DEPTH, Memory, MemorySync, TextFileSync};
use rufdb::adapters::{DataFile, JSONFile, TextFile}; // feature "async" (on by default)
use rufdb::adapters::browser::{LocalStorage, SessionStorage, StorageBackend, WebStorage}; // feature "browser"

// Presets: construct an adapter and a database, then read.
use rufdb::presets::{json_file_sync_preset, json_file_sync_preset_auto};
use rufdb::presets::{json_file_preset, json_file_preset_auto}; // feature "async"
use rufdb::presets::{local_storage_preset, session_storage_preset}; // feature "browser"
```

### LowSync: the synchronous database

```rust,ignore
pub struct LowSync<T, A: SyncAdapter<T>> {
    pub adapter: A,
    pub data: T,
}

impl<T, A: SyncAdapter<T>> LowSync<T, A> {
    pub fn new(adapter: A, default_data: T) -> Self;
    pub fn read(&mut self) -> Result<(), RufDbError>;
    pub fn write(&self) -> Result<(), RufDbError>;
    pub fn update<F: FnOnce(&mut T)>(&mut self, f: F) -> Result<(), RufDbError>;
}
```

| Member | Description |
|--------|-------------|
| `new(adapter, default_data)` | Creates the database with `data = default_data`. Performs no I/O. |
| `read()` | Replaces `data` with what the adapter has stored. If the adapter has nothing (for a file adapter, the file does not exist), `data` is left as it is. |
| `write()` | Stores `data` through the adapter. Takes `&self`, so it can be called through a shared reference. |
| `update(f)` | Calls `f(&mut self.data)`, then `write()`. |
| `data` | Your data. Mutate it freely; nothing is stored until `write()` or `update()`. |
| `adapter` | The adapter, public so that you can reach one you wrote yourself. |

```rust
use rufdb::{LowSync, MemorySync};

fn main() -> Result<(), rufdb::RufDbError> {
    let mut db = LowSync::new(MemorySync::new(), vec!["a".to_string()]);

    db.read()?; // nothing stored yet, so the default stays
    assert_eq!(db.data, ["a"]);

    db.data.push("b".into()); // mutate directly...
    db.write()?; // ...then store

    db.update(|items| items.push("c".into()))?; // or both in one call

    db.data.clear(); // throw away the in-memory copy
    db.read()?; // and load what was stored
    assert_eq!(db.data, ["a", "b", "c"]);
    Ok(())
}
```

`update` is not a transaction. If the write fails, the change your closure made stays in `data`, so a later `write()` would store it. When a failed write must leave no trace, keep a copy to roll back to:

```rust,no_run
use rufdb::presets::json_file_sync_preset;

fn main() -> Result<(), rufdb::RufDbError> {
    let mut db = json_file_sync_preset("scores.json", Vec::<u32>::new())?;

    let before = db.data.clone();
    if let Err(e) = db.update(|scores| scores.push(100)) {
        db.data = before; // undo the in-memory change
        return Err(e);
    }
    Ok(())
}
```

The Node.js and Python bindings do this rollback for you in their `update`.

### Low: the asynchronous database

`Low` has the same shape as `LowSync`, with `read`, `write`, and `update` returning futures. It requires `T: Send + Sync`.

```rust,ignore
pub struct Low<T: Send + Sync, A: Adapter<T>> {
    pub adapter: A,
    pub data: T,
}

impl<T: Send + Sync, A: Adapter<T>> Low<T, A> {
    pub fn new(adapter: A, default_data: T) -> Self;
    pub async fn read(&mut self) -> Result<(), RufDbError>;
    pub async fn write(&self) -> Result<(), RufDbError>;
    pub async fn update<F: FnOnce(&mut T)>(&mut self, f: F) -> Result<(), RufDbError>;
}
```

```rust
use rufdb::{Low, Memory};

#[tokio::main]
async fn main() -> Result<(), rufdb::RufDbError> {
    let mut db = Low::new(Memory::new(), 0_u32);
    db.update(|n| *n += 1).await?;

    db.data = 0; // discard the in-memory value
    db.read().await?; // and reload the stored one
    assert_eq!(db.data, 1);
    Ok(())
}
```

The file adapters (`TextFile`, `DataFile`, `JSONFile`) do their I/O on Tokio's blocking thread pool, so they must be polled inside a Tokio runtime; outside one they panic. `Memory` does no I/O and works on any executor.

`read` and `update` take `&mut self`, so to use one database from several tasks, put it behind an async mutex:

```rust,no_run
use std::sync::Arc;

use rufdb::presets::json_file_preset;
use tokio::sync::Mutex;

#[tokio::main]
async fn main() -> Result<(), rufdb::RufDbError> {
    let db = Arc::new(Mutex::new(json_file_preset("counter.json", 0_u64).await?));
    let start = db.lock().await.data;

    let mut tasks = Vec::new();
    for _ in 0..10 {
        let db = Arc::clone(&db);
        tasks.push(tokio::spawn(async move {
            db.lock().await.update(|n| *n += 1).await
        }));
    }
    for task in tasks {
        task.await.expect("task panicked")?;
    }

    assert_eq!(db.lock().await.data, start + 10);
    Ok(())
}
```

### Presets

A preset builds the adapter and the database, calls `read()`, and returns the database ready to use. It is the quickest way to open a file. None of them writes the default.

| Function | Returns | Bounds on `T` |
|----------|---------|---------------|
| `json_file_sync_preset(path, default)` | `LowSync<T, JSONFileSync<T>>` | `Serialize + DeserializeOwned + Clone` |
| `json_file_preset(path, default).await` | `Low<T, JSONFile<T>>` | `Serialize + DeserializeOwned + Send + Sync + Clone + 'static` |
| `json_file_sync_preset_auto(path, default)` | `LowSync<T, Box<dyn SyncAdapter<T>>>` | `Serialize + DeserializeOwned + Send + Sync + Clone + 'static` |
| `json_file_preset_auto(path, default).await` | `Low<T, Box<dyn Adapter<T>>>` | `Serialize + DeserializeOwned + Send + Sync + Clone + 'static` |
| `local_storage_preset(key, default, backend)` | `LowSync<T, WebStorage<T>>` | `Serialize + DeserializeOwned + Clone` |
| `session_storage_preset(key, default, backend)` | `LowSync<T, WebStorage<T>>` | `Serialize + DeserializeOwned + Clone` |

Every preset returns `Result<_, RufDbError>`: opening fails if the file exists but cannot be read or parsed. The two `json_file_preset*` async functions need the `async` feature; the storage presets need `browser`.

#### Test mode

The `_auto` presets check the `RUFDB_TEST_MODE` environment variable when called. If it is `1` or `true` (in any case), they use an in-memory adapter and never touch the disk; any other value, or none, means the usual file adapter. This is rufdb's version of lowdb switching to memory when `NODE_ENV=test`.

```rust,no_run
use rufdb::presets::json_file_sync_preset_auto;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Default)]
struct Settings {
    theme: String,
}

fn main() -> Result<(), rufdb::RufDbError> {
    // Reads and writes settings.json normally. Under RUFDB_TEST_MODE=1 every
    // call gets its own in-memory store, so tests can run in parallel without
    // sharing, or leaving behind, a file.
    let mut db = json_file_sync_preset_auto("settings.json", Settings::default())?;
    db.update(|s| s.theme = "dark".into())?;
    Ok(())
}
```

```sh
RUFDB_TEST_MODE=1 cargo test
```

### Adapters

| Adapter | Kind | Stores | Feature |
|---------|------|--------|---------|
| `JSONFileSync<T>`, `JSONFile<T>` | sync, async | any serde type, as pretty-printed JSON in a file | `JSONFile`: `async` |
| `DataFileSync<T>`, `DataFile<T>` | sync, async | any type, in a file, through your own parse and stringify functions | `DataFile`: `async` |
| `TextFileSync`, `TextFile` | sync, async | a `String`, verbatim, in a file | `TextFile`: `async` |
| `MemorySync<T>`, `Memory<T>` | sync, async | a copy of `T`, in memory | none |
| `WebStorage<T>` | sync | compact JSON under one key of a key-value store | `browser` |

The file adapters are layers, not alternatives: `JSONFile` is a `DataFile` whose functions are `serde_json`'s, and `DataFile` is a `TextFile` plus those two functions. So every file adapter gets the same atomic write described in [How a write happens](#how-a-write-happens).

To call an adapter directly, without a database around it, bring its trait into scope: `rufdb::SyncAdapter` for the sync adapters, `rufdb::Adapter` for the async ones.

#### JSONFileSync and JSONFile

```rust,ignore
impl<T: Serialize + DeserializeOwned> JSONFileSync<T> {
    pub fn new<P: AsRef<Path>>(filename: P) -> Self;
}
impl<T: Serialize + DeserializeOwned + Send + Sync> JSONFile<T> {
    pub fn new<P: AsRef<Path>>(filename: P) -> Self;
}
```

- `read` returns `Ok(None)` if the file does not exist. Otherwise it checks the nesting depth against [`MAX_DEPTH`](#guarantees-and-limits), parses the file into `T`, and rejects trailing content after the JSON value.
- `write` serializes pretty-printed with two-space indentation, refuses a document nested deeper than `MAX_DEPTH`, and commits it atomically.

```rust,no_run
use rufdb::SyncAdapter;
use rufdb::adapters::JSONFileSync;
use serde_json::{Value, json};

fn main() -> Result<(), rufdb::RufDbError> {
    let file = JSONFileSync::<Value>::new("config.json");
    file.write(&json!({ "port": 8080 }))?;

    let loaded: Option<Value> = file.read()?;
    assert_eq!(loaded, Some(json!({ "port": 8080 })));
    Ok(())
}
```

#### DataFileSync and DataFile

The extension point for file formats other than JSON. You supply `parse` and `stringify`; rufdb does the file I/O and the atomic write.

```rust,ignore
impl<T> DataFileSync<T> {
    pub fn new<P, PFn, SFn>(filename: P, parse: PFn, stringify: SFn) -> Self
    where
        P: AsRef<Path>,
        PFn: Fn(&str) -> Result<T, RufDbError> + Send + Sync + 'static,
        SFn: Fn(&T) -> Result<String, RufDbError> + Send + Sync + 'static;
}
// DataFile<T> has the same constructor, and requires T: Send + Sync.
```

`parse` is only called when the file exists; a missing file reads as `None`, as with every file adapter. Report failures as `RufDbError::Custom`.

```rust,no_run
use rufdb::adapters::DataFileSync;
use rufdb::{LowSync, RufDbError};

fn main() -> Result<(), RufDbError> {
    // A plain-text list, one item per line, instead of JSON.
    let adapter = DataFileSync::new(
        "todo.txt",
        |text: &str| Ok(text.lines().map(str::to_owned).collect::<Vec<String>>()),
        |items: &Vec<String>| Ok(items.join("\n")),
    );

    let mut db = LowSync::new(adapter, Vec::new());
    db.read()?;
    db.update(|items| items.push("buy milk".into()))?;

    let on_disk = std::fs::read_to_string("todo.txt").expect("just written");
    assert_eq!(on_disk.lines().last(), Some("buy milk"));
    Ok(())
}
```

Any serde format works the same way. With the [`toml`](https://crates.io/crates/toml) crate:

```rust,ignore
// Cargo.toml: toml = "1"
use rufdb::adapters::DataFileSync;
use rufdb::{LowSync, RufDbError};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
struct Config {
    name: String,
    port: u16,
}

fn main() -> Result<(), RufDbError> {
    let adapter = DataFileSync::new(
        "config.toml",
        |text: &str| toml::from_str(text).map_err(|e| RufDbError::Custom(e.to_string())),
        |config: &Config| toml::to_string(config).map_err(|e| RufDbError::Custom(e.to_string())),
    );

    let mut db = LowSync::new(adapter, Config { name: "app".into(), port: 8080 });
    db.read()?;
    db.update(|config| config.port = 9090)?;
    Ok(())
}
```

The nesting limit is part of the JSON adapters, not of `DataFile`: with a format of your own, how deeply your parser recurses on untrusted input is up to it.

#### TextFileSync and TextFile

```rust,ignore
impl TextFileSync {
    pub fn new<P: AsRef<Path>>(filename: P) -> Self; // SyncAdapter<String>
}
impl TextFile {
    pub fn new<P: AsRef<Path>>(filename: P) -> Self; // Adapter<String>
}
```

The bottom layer: a `String`, stored verbatim. `read` returns `Ok(None)` for a missing file, and fails for a file that is not valid UTF-8.

`TextFile`, and therefore `DataFile` and `JSONFile`, also contains lowdb's write coalescer (from [steno](https://github.com/typicode/steno)). Writes through one adapter are serialized, and when several are waiting only the newest data is written; the older waiting writes are absorbed into it. Every caller still gets the real outcome of the write that covered its data. The full rules are under [Async writes](#async-writes).

```rust,no_run
use std::sync::Arc;

use rufdb::Adapter;
use rufdb::adapters::TextFile;

#[tokio::main]
async fn main() -> Result<(), rufdb::RufDbError> {
    let file = Arc::new(TextFile::new("status.txt"));

    // A hundred writers at once. Most are absorbed into a later write, because
    // only the newest waiting value has to reach the disk.
    let mut tasks = Vec::new();
    for i in 0..100 {
        let file = Arc::clone(&file);
        tasks.push(tokio::spawn(async move { file.write(&format!("update {i}")).await }));
    }
    for task in tasks {
        task.await.expect("task panicked")?; // every caller sees a real result
    }

    // The file holds exactly one complete value.
    let contents = file.read().await?.unwrap_or_default();
    assert!(contents.starts_with("update "));
    Ok(())
}
```

#### MemorySync and Memory

```rust,ignore
impl<T> MemorySync<T> { pub fn new() -> Self; } // SyncAdapter<T> where T: Clone + Send + Sync
impl<T> Memory<T> { pub fn new() -> Self; }     // Adapter<T> where T: Clone + Send + Sync
// Both also implement Default.
```

Keeps a copy of the data in memory: `write` stores a clone, and `read` returns a clone, or `None` before the first write. Useful for tests and for state that does not need to outlive the process. Unlike lowdb's `Memory`, which keeps a reference to your object, changing `db.data` after a write does not change what is stored:

```rust
use rufdb::{LowSync, MemorySync};

fn main() -> Result<(), rufdb::RufDbError> {
    let mut db = LowSync::new(MemorySync::new(), vec![1, 2, 3]);
    db.write()?;

    db.data.push(4); // not stored: the adapter holds its own copy
    db.read()?;
    assert_eq!(db.data, [1, 2, 3]);
    Ok(())
}
```

#### WebStorage, LocalStorage and SessionStorage

Behind the `browser` feature. `WebStorage<T>` stores `T` as compact JSON (no pretty-printing, as in lowdb) under a single key of a key-value store that you provide by implementing `StorageBackend`:

```rust,ignore
pub trait StorageBackend: Send + Sync {
    fn get_item(&self, key: &str) -> Option<String>;
    fn set_item(&self, key: &str, value: &str);
}

impl<T: Serialize + DeserializeOwned> WebStorage<T> {
    pub fn new<S: StorageBackend + 'static>(key: impl Into<String>, storage: S) -> Self;
}

// Convenience constructors. Both return a WebStorage<T>: the difference
// between local and session storage lives in the backend you pass.
impl LocalStorage {
    pub fn create<T, S>(key: impl Into<String>, storage: S) -> WebStorage<T>;
}
impl SessionStorage {
    pub fn create<T, S>(key: impl Into<String>, storage: S) -> WebStorage<T>;
}
```

A missing key reads as `None`. The JSON nesting limit applies on both read and write, as with the file adapters.

```rust
use std::collections::HashMap;
use std::sync::RwLock;

use rufdb::adapters::browser::StorageBackend;
use rufdb::presets::local_storage_preset;
use serde::{Deserialize, Serialize};

/// Any key-value store will do: a map here, the browser's storage on wasm.
#[derive(Default)]
struct MapStorage(RwLock<HashMap<String, String>>);

impl StorageBackend for MapStorage {
    fn get_item(&self, key: &str) -> Option<String> {
        self.0.read().unwrap().get(key).cloned()
    }

    fn set_item(&self, key: &str, value: &str) {
        self.0.write().unwrap().insert(key.to_owned(), value.to_owned());
    }
}

#[derive(Serialize, Deserialize, Clone, Default)]
struct Prefs {
    dark_mode: bool,
}

fn main() -> Result<(), rufdb::RufDbError> {
    let mut db = local_storage_preset("prefs", Prefs::default(), MapStorage::default())?;
    db.update(|prefs| prefs.dark_mode = true)?;
    assert!(db.data.dark_mode);
    Ok(())
}
```

rufdb has no wasm dependencies of its own, so on `wasm32-unknown-unknown` you wrap the browser's storage yourself, for example `web_sys::Storage`. Those types are not `Send` or `Sync`, which `StorageBackend` requires. On single-threaded wasm the usual approach is a newtype around the storage with `unsafe impl Send` and `unsafe impl Sync`, which is sound only because nothing can reach it from another thread.

### Writing your own adapter

An adapter is anything that implements `SyncAdapter<T>` or `Adapter<T>`. Both have two methods, and both require the adapter to be `Send + Sync`:

```rust,ignore
pub trait SyncAdapter<T>: Send + Sync {
    /// `Ok(None)` means nothing is stored yet.
    fn read(&self) -> Result<Option<T>, RufDbError>;
    fn write(&self, data: &T) -> Result<(), RufDbError>;
}

pub trait Adapter<T: Send + Sync>: Send + Sync {
    fn read(&self) -> AdapterFuture<'_, Option<T>>;
    fn write(&self, data: &T) -> AdapterFuture<'_, ()>;
}

/// The boxed future every async adapter method returns.
pub type AdapterFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, RufDbError>> + Send + 'a>>;
```

Return `Ok(None)` from `read` when there is nothing stored; `Low::read` and `LowSync::read` then keep the current data. A wrapper that counts the writes reaching any other adapter:

```rust
use std::sync::atomic::{AtomicUsize, Ordering};

use rufdb::{LowSync, MemorySync, RufDbError, SyncAdapter};

/// Wraps any adapter and counts the writes that reach it.
struct Counted<A> {
    inner: A,
    writes: AtomicUsize,
}

impl<T, A: SyncAdapter<T>> SyncAdapter<T> for Counted<A> {
    fn read(&self) -> Result<Option<T>, RufDbError> {
        self.inner.read()
    }

    fn write(&self, data: &T) -> Result<(), RufDbError> {
        self.writes.fetch_add(1, Ordering::Relaxed);
        self.inner.write(data)
    }
}

fn main() -> Result<(), RufDbError> {
    let adapter = Counted { inner: MemorySync::new(), writes: AtomicUsize::new(0) };
    let mut db = LowSync::new(adapter, 0_u32);

    db.update(|n| *n += 1)?;
    db.update(|n| *n += 1)?;
    assert_eq!(db.adapter.writes.load(Ordering::Relaxed), 2);
    Ok(())
}
```

An async adapter returns boxed futures, built with `Box::pin(async move { ... })`. This one refuses every write:

```rust
use rufdb::{Adapter, AdapterFuture, Low, Memory, RufDbError};

/// A read-only view of another adapter.
struct ReadOnly<A>(A);

impl<T: Send + Sync, A: Adapter<T>> Adapter<T> for ReadOnly<A> {
    fn read(&self) -> AdapterFuture<'_, Option<T>> {
        self.0.read()
    }

    fn write(&self, _data: &T) -> AdapterFuture<'_, ()> {
        let refusal = Err(RufDbError::Custom("this database is read-only".into()));
        Box::pin(async move { refusal })
    }
}

#[tokio::main]
async fn main() {
    let mut db = Low::new(ReadOnly(Memory::new()), vec![1]);
    let err = db.update(|v| v.push(2)).await.unwrap_err();
    assert_eq!(err.to_string(), "this database is read-only");
}
```

#### Choosing an adapter at runtime

`Box<dyn SyncAdapter<T>>` and `Box<dyn Adapter<T>>` implement the traits themselves, so one database type can hold whichever adapter you pick at runtime. The `_auto` presets work this way.

```rust,no_run
use rufdb::adapters::{JSONFileSync, MemorySync};
use rufdb::{LowSync, SyncAdapter};

type Notes = LowSync<Vec<String>, Box<dyn SyncAdapter<Vec<String>>>>;

fn open(persistent: bool) -> Notes {
    let adapter: Box<dyn SyncAdapter<Vec<String>>> = if persistent {
        Box::new(JSONFileSync::new("notes.json"))
    } else {
        Box::new(MemorySync::new())
    };
    LowSync::new(adapter, Vec::new())
}

fn main() -> Result<(), rufdb::RufDbError> {
    let mut db = open(std::env::args().any(|arg| arg == "--save"));
    db.read()?;
    db.update(|notes| notes.push("remember the milk".into()))?;
    Ok(())
}
```

### Merge patches

```rust,ignore
pub fn json_merge_patch(target: &mut serde_json::Value, patch: &serde_json::Value);
```

Applies a [JSON Merge Patch (RFC 7396)](https://datatracker.ietf.org/doc/html/rfc7396) to `target` in place. It is what the CLI, the C API, and the bindings' `update` use, exposed for Rust callers working with `serde_json::Value`. The rules are the RFC's, and are not a deep merge:

| Patch value at a key | Effect on the target |
|----------------------|----------------------|
| `null` | Removes the key. Removing a key that is absent does nothing. |
| An object | Merged into the target's value recursively. If the target's value is not an object, it is first replaced by `{}`. |
| Anything else, arrays included | Replaces the target's value. Arrays are never merged element by element. |
| The whole patch is not an object | Replaces the whole target. |

```rust
use rufdb::json_merge_patch;
use serde_json::json;

fn main() {
    let mut doc = json!({
        "title": "Draft",
        "author": { "name": "Ada", "email": "ada@example.com" },
        "tags": ["a", "b"]
    });

    json_merge_patch(&mut doc, &json!({
        "title": "Final",            // replaced
        "author": { "email": null }, // removed; the rest of "author" is kept
        "tags": ["c"],               // arrays are replaced, never merged
        "published": true            // added
    }));

    assert_eq!(doc, json!({
        "title": "Final",
        "author": { "name": "Ada" },
        "tags": ["c"],
        "published": true
    }));
}
```

Because arrays are replaced wholesale, a merge patch cannot append to a list; read the list, extend it, and patch the whole list back. Recursion is bounded by `MAX_DEPTH`: past 120 levels, the patch replaces rather than merges.

### JsonDb

```rust,ignore
pub type JsonDb = LowSync<serde_json::Value, JSONFileSync<serde_json::Value>>;
```

An untyped database over a JSON file: the one the CLI, the C API, and both bindings use. Reach for it when the shape of the data is not known ahead of time.

```rust,no_run
use rufdb::adapters::JSONFileSync;
use rufdb::{JsonDb, LowSync, json_merge_patch};
use serde_json::json;

fn main() -> Result<(), rufdb::RufDbError> {
    let mut db: JsonDb = LowSync::new(JSONFileSync::new("db.json"), json!({ "posts": [] }));
    db.read()?;

    db.update(|data| json_merge_patch(data, &json!({ "updated": "2026-09-27" })))?;
    println!("{} posts", db.data["posts"].as_array().map_or(0, Vec::len));
    Ok(())
}
```

### Errors

Every fallible call returns `Result<_, RufDbError>`:

```rust,ignore
#[derive(Debug, Clone)]
pub enum RufDbError {
    Io { op: &'static str, path: PathBuf, source: Arc<std::io::Error> },
    Json(Arc<serde_json::Error>),
    Lock,
    DepthLimit { depth: usize, max: usize },
    Custom(String),
}
```

| Variant | Raised when | `to_string()` looks like |
|---------|-------------|--------------------------|
| `Io` | A filesystem operation failed. `op` says which step, `path` which file. | `failed to read /srv/db.json: Is a directory (os error 21)` |
| `Json` | The stored text is not valid JSON, or does not match `T`. | `JSON error: key must be a string at line 1 column 2` |
| `Lock` | An in-memory adapter's lock was poisoned by a thread that panicked. | `lock poisoned: another thread panicked while holding it` |
| `DepthLimit` | A document nested deeper than `MAX_DEPTH`, on read or write. | `JSON nested 121 levels deep exceeds the 120-level limit` |
| `Custom` | Your own adapter's errors; also an async write task that did not complete. | your message |

The message always includes the underlying cause, so printing the error is enough for a person to act on. For code, `RufDbError` has:

| Method | Returns |
|--------|---------|
| `path()` | `Option<&Path>`: the file an `Io` error is about. |
| `io_kind()` | `Option<std::io::ErrorKind>`: branch on `NotFound` or `PermissionDenied` without parsing text. |
| `RufDbError::io(op, path, source)` | Builds an `Io` error; handy in your own adapters. |
| `source()` (from `std::error::Error`) | The concrete `std::io::Error` or `serde_json::Error`, ready to `downcast_ref`. |

It is `Clone` because the async write coalescer can hand one failure to several waiting callers; the payloads are behind `Arc` for that reason.

```rust,no_run
use std::error::Error;
use std::io::ErrorKind;

use rufdb::RufDbError;
use rufdb::presets::json_file_sync_preset;
use serde_json::Value;

fn main() {
    match json_file_sync_preset("db.json", Value::Null) {
        Ok(db) => println!("loaded: {}", db.data),
        Err(e) if e.io_kind() == Some(ErrorKind::PermissionDenied) => {
            eprintln!("no permission to read {}", e.path().unwrap().display());
        }
        Err(RufDbError::Json(json)) => {
            eprintln!("corrupt database at line {}, column {}", json.line(), json.column());
        }
        Err(e) => {
            eprintln!("could not open the database: {e}");
            if let Some(cause) = e.source() {
                eprintln!("  caused by: {cause}");
            }
        }
    }
}
```

### Patterns

#### Adding your own methods

lowdb users extend `Low` with lodash; the Rust equivalent is a wrapper type with domain methods:

```rust
use rufdb::{LowSync, MemorySync, RufDbError, SyncAdapter};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Default)]
struct Data {
    todos: Vec<Todo>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Todo {
    title: String,
    done: bool,
}

struct Todos<A: SyncAdapter<Data>>(LowSync<Data, A>);

impl<A: SyncAdapter<Data>> Todos<A> {
    fn add(&mut self, title: &str) -> Result<(), RufDbError> {
        self.0.update(|d| d.todos.push(Todo { title: title.into(), done: false }))
    }

    /// Marks a todo done. Returns whether one with that title existed.
    fn complete(&mut self, title: &str) -> Result<bool, RufDbError> {
        let Some(todo) = self.0.data.todos.iter_mut().find(|t| t.title == title) else {
            return Ok(false);
        };
        todo.done = true;
        self.0.write()?;
        Ok(true)
    }

    fn pending(&self) -> impl Iterator<Item = &Todo> {
        self.0.data.todos.iter().filter(|t| !t.done)
    }
}

fn main() -> Result<(), RufDbError> {
    let mut todos = Todos(LowSync::new(MemorySync::new(), Data::default()));
    todos.add("write docs")?;
    todos.add("ship it")?;
    todos.complete("write docs")?;

    let pending: Vec<&str> = todos.pending().map(|t| t.title.as_str()).collect();
    assert_eq!(pending, ["ship it"]);
    Ok(())
}
```

#### Sharing a database between threads

`LowSync` is `Send` whenever `T` is, so the usual `Arc<Mutex<_>>` works:

```rust
use std::sync::{Arc, Mutex};
use std::thread;

use rufdb::{LowSync, MemorySync};

fn main() {
    let db = Arc::new(Mutex::new(LowSync::new(MemorySync::new(), 0_u64)));

    let handles: Vec<_> = (0..8)
        .map(|_| {
            let db = Arc::clone(&db);
            thread::spawn(move || db.lock().unwrap().update(|n| *n += 1))
        })
        .collect();
    for handle in handles {
        handle.join().unwrap().unwrap();
    }

    assert_eq!(db.lock().unwrap().data, 8);
}
```

#### Testing code that uses a database

Three options, from lightest to most realistic:

1. Construct the database over `MemorySync` or `Memory` in the test.
2. Open it with a `_auto` preset and run the tests with `RUFDB_TEST_MODE=1`; see [Test mode](#test-mode).
3. Use real files in a temporary directory, for example with the [`tempfile`](https://crates.io/crates/tempfile) crate, when the file itself is what you are testing.

## Guarantees and limits

### Atomicity

Each write replaces the file in one atomic rename, so a concurrent reader, in any process, sees the whole previous document or the whole new one. Two writers, in the same process or in different ones, never corrupt each other: each stages into its own private file, and the last rename wins.

### Durability

By default a write is atomic but not flushed to the device, which is also lowdb's behavior: after a power loss or kernel panic, the rename can survive while the data behind it does not. The `fsync` feature flushes the staging file before the rename and the directory entry after it. Measured on an SSD (macOS, Apple silicon), that costs:

| Payload | Default     | With `fsync` |
|---------|-------------|--------------|
| 4 KiB   | 0.30 ms per write (about 3,300 per second) | 11.7 ms per write (about 85 per second) |
| 512 KiB | 0.72 ms per write | 12.3 ms per write |

The cost barely depends on size, because it is the latency of the flush itself. Enable `fsync` when a crash must never leave a truncated file behind.

### Async writes

For `TextFile`, and therefore `DataFile` and `JSONFile`:

- **Serialized.** Writes through one adapter instance happen one at a time.
- **Coalesced.** While a write is in progress, later writes wait. When it finishes, only the newest waiting data is written; the older waiting writes are absorbed into that one, and their data is never written on its own.
- **Honest results.** Every call returns the outcome of the write that covered its data. `Ok(())` means your data, or newer data, reached the file; if the covering write failed, every caller it covered gets that error.
- **Cancellation cannot reorder writes.** Dropping a write's future, through a timeout or `select!`, does not stop a write that has already begun: it runs to completion and holds the adapter's lock until it has. An abandoned write therefore never lands on top of a newer one. It also means cancellation is not a way to prevent a write.
- **One instance, one queue.** Two adapter instances on the same path do not coordinate with each other. Each of their writes is still atomic, and the last rename wins.
- **Runtime required.** These adapters use Tokio's blocking pool; poll them inside a Tokio runtime.

### Concurrency between processes

There is no lock between processes. Each write is atomic, but a read-modify-write cycle is not: if two processes each read the database, change it, and write it back, the second write discards the first process's change. This applies to the CLI too, since every `set` and `delete` reads and rewrites the whole file. Keep a single writing process, or add your own file lock around the cycle.

### Numbers

- **Floats** round-trip bit-for-bit. rufdb builds `serde_json` with `float_roundtrip`; its default parser is faster but can land one unit in the last place away from the value that was written.
- **Integers** are exact from `i64::MIN` to `u64::MAX`. An integer outside that range in a JSON file is read as a floating-point number, as JavaScript's `JSON.parse` would, and is written back as one; the CLI, for example, rewrites `99999999999999999999` as `1e+20` the next time it saves that file.
- In **Node.js**, numbers come back as JavaScript numbers, so integers beyond 2^53 lose precision exactly as they would with `JSON.parse`. Store such values as strings to keep every digit.

### Nesting depth

`rufdb::adapters::MAX_DEPTH` is 120 levels of arrays and objects. It is enforced when reading and writing files and web storage, in the C API's JSON arguments, in both bindings' value conversion, and in `json_merge_patch`. Deeper input is a `DepthLimit` error.

The limit exists because `serde_json` parses recursively, at roughly 480 bytes of stack per level, and running out of stack aborts the process rather than raising an error. 120 levels fits comfortably in the smallest stack a caller is likely to run on (musl's 128 KiB thread stacks) and sits just below `serde_json`'s own ceiling of 127, so rufdb never writes a file it could not read back. Real documents do not nest this deeply; input that does is almost always hostile.

A value you build in Rust that is thousands of levels deep can still overflow the stack while `serde_json` serializes or drops it. That is inherent to `serde_json::Value` being a recursive type; the limit protects everything that arrives from outside: files, C strings, and JavaScript or Python objects.

### Size

The whole document is held in memory, and every write serializes and rewrites the whole file, so write cost grows with the size of the database. rufdb is comfortable with thousands of records; for millions, use a database with indexes and incremental writes.

### Text encoding

Files must be UTF-8. A file that is not is an `Io` error with kind `InvalidData`, where lowdb would decode it with replacement characters and write the damage back on its next save.

## Command-line tool

```text
rufdb <file> init [json]            Initialize a new database
rufdb <file> get [key.path]         Read the whole DB or a nested key
rufdb <file> set <key.path> <json>  Set a value at a key path
rufdb <file> delete <key.path>      Delete a key

Options:
  -h, --help                        Show help (also works as `rufdb <file> --help`)
  -V, --version                     Show the version
```

| Command | Behavior |
|---------|-----------|
| `init [json]` | Writes `json`, or `{}` if it is omitted, as the whole database. **Replaces an existing file without asking.** |
| `get [path]` | Prints the whole database, or the value at `path`, as pretty-printed JSON. Strings print with their quotes, because the output is JSON. Fails if the file does not exist or the path does not resolve. |
| `set <path> <json>` | Stores `json` at `path`. Creates the file if it is missing, and creates missing containers along the path. |
| `delete <path>` | Removes the key, or the array element, at `path`. Later array elements shift down. |

**Values are JSON.** A string needs its own quotes inside the shell's: `'"text"'`. Without them, `set title Hello` fails with `Error: expected value at line 1 column 1`, because `Hello` is not a JSON value.

**Paths** are dot-separated, and each segment is read according to the container it is applied to: a key for an object, an index for an array. So `posts.0.title` is the `title` of the first element of `posts`, while `{"0": ...}` stays reachable as `.0` on an object. Indexes are plain decimal (`0`, `7`, `12`; not `+1` or `07`). Empty segments, as in `a..b`, are rejected. A key that itself contains a dot cannot be addressed.

When `set` meets a missing container along the path, it creates one of the shape the next segment needs: an array if the next segment is an index, otherwise an object. At an array, an index equal to the array's length appends; a larger one is an error, since filling the gap would be a guess.

**Output and exit status.** Results and confirmations go to standard output, with exit status 0. Errors go to standard error, prefixed `Error:`, with exit status 1; a usage error also prints the usage. A closed pipe, as in `rufdb db.json get | head -1`, ends the program quietly with status 0.

```console
$ rufdb db.json init '{"posts":[],"users":[]}'
Initialized db.json
$ rufdb db.json set posts.0 '{"id":1,"title":"Hello"}'
Updated 'posts.0'
$ rufdb db.json set posts.0.title '"Hello, world"'
Updated 'posts.0.title'
$ rufdb db.json set settings.theme '"dark"'
Updated 'settings.theme'
$ rufdb db.json get posts.0
{
  "id": 1,
  "title": "Hello, world"
}
$ rufdb db.json get settings.theme
"dark"
$ rufdb db.json delete posts.0
Deleted 'posts.0'
$ rufdb db.json get
{
  "posts": [],
  "settings": {
    "theme": "dark"
  },
  "users": []
}
```

Missing containers are created on the way:

```console
$ rufdb fresh.json set posts.0.tags.0 '"rust"'
Updated 'posts.0.tags.0'
$ cat fresh.json
{
  "posts": [
    {
      "tags": [
        "rust"
      ]
    }
  ]
}
```

And the errors say what went wrong:

```console
$ rufdb db.json get posts.5
Error: Key 'posts.5' not found
$ rufdb db.json set posts.5 1
Error: Index 5 out of bounds (array has 0 elements)
$ rufdb db.json get 'a..b'
Error: Invalid path 'a..b': empty segment
$ rufdb missing.json get
Error: No such database: missing.json
```

The CLI edits files through the same adapter as the library, so its writes are atomic and its files are formatted the same way. It takes no lock, though: see [Concurrency between processes](#concurrency-between-processes).

## Node.js

### Loading

```js
const { RufDb, readDb, writeDb } = require('@rufdb/node')
```

```js
import { RufDb, readDb, writeDb } from '@rufdb/node'
```

The package ships TypeScript declarations (`index.d.ts`), including a `JsonValue` type for everything that can be stored.

### Reference

```ts
type JsonValue = null | boolean | number | string | JsonValue[] | { [key: string]: JsonValue }

class RufDb {
  constructor(path: string, defaultData: JsonValue)
  read(): void
  write(): void
  getData(): JsonValue
  setData(data: JsonValue): void
  update(patch: JsonValue): void
}

function readDb(path: string, defaultData: JsonValue): JsonValue
function writeDb(path: string, data: JsonValue): void
```

| Member | Description |
|--------|-------------|
| `new RufDb(path, defaultData)` | Opens a database over a JSON file, holding `defaultData` in memory. Reads nothing: call `read()`. Throws if `defaultData` cannot be stored. |
| `read()` | Loads the file into memory. A missing file keeps the current data. |
| `write()` | Writes the in-memory data to the file, atomically. |
| `getData()` | Returns a **copy** of the data. Changing the copy does not change the database; pass it to `setData` for that. The whole document is converted on every call, so keep the result rather than calling it in a loop. |
| `setData(data)` | Replaces the in-memory data. Writes nothing: call `write()`. |
| `update(patch)` | Applies `patch` as an [RFC 7396 merge patch](#merge-patches), then writes. If the write fails, the in-memory data is rolled back and the error is thrown. |
| `readDb(path, defaultData)` | Reads a file in one call: returns its contents, or `defaultData` if it does not exist. |
| `writeDb(path, data)` | Writes a file in one call. |

Every method is **synchronous**: it blocks the event loop while it reads or writes the file, like lowdb's `JSONFileSync`. That is fine for small files and command-line tools; for a busy server, keep the database small or move its work to a worker thread.

```js
const { RufDb } = require('@rufdb/node')

const db = new RufDb('blog.json', { posts: [] })
db.read()

// Add: take a copy, change it, store it, write it.
const data = db.getData()
data.posts.push({ id: 1, title: 'lowdb is awesome', views: 100 })
db.setData(data)
db.write()

// Change fields with a merge patch; it writes immediately.
db.update({ updatedAt: new Date() }) // a Date is stored through its toJSON()

// Query with plain JavaScript.
const popular = db.getData().posts.filter((post) => post.views > 50)
console.log(popular.map((post) => post.title)) // [ 'lowdb is awesome' ]
```

Because a merge patch replaces arrays wholesale, append to a list by patching the whole list:

```js
const { RufDb } = require('@rufdb/node')

const db = new RufDb('blog.json', { posts: [] })
db.read()

const { posts } = db.getData()
db.update({ posts: [...posts, { id: posts.length + 1, title: 'second post' }] })
```

### Value conversion

What you pass in is stored exactly as `JSON.parse(JSON.stringify(value))` would produce it, with one deliberate exception: numbers JSON cannot represent are refused instead of becoming `null`.

| JavaScript value | Stored as |
|------------------|-----------|
| `null`; `undefined` at the top level | `null` |
| boolean, string | the same |
| number | an integer if it is whole and fits in 64 bits, otherwise a float. `NaN` and `±Infinity` throw. |
| `BigInt` | an integer, if it fits in 64 bits; larger ones throw |
| array | an array; `undefined`, function and symbol elements become `null` |
| object | its own enumerable string-keyed properties; properties whose value is `undefined`, a function, or a symbol are left out. Inherited properties are ignored. |
| object with a `toJSON()` method | whatever `toJSON()` returns, so a `Date` becomes its ISO string |
| function or symbol at the top level | throws |
| a circular structure | throws `Converting circular structure to JSON` |
| more than 120 levels of nesting | throws |

Going the other way, numbers always come back as JavaScript numbers (never `BigInt`), object keys come back in sorted order, and a stored `"__proto__"` key comes back as an ordinary property rather than becoming the object's prototype.

### Error codes

Every error is a JavaScript `Error` whose `code` says which kind it is, and whose message includes the file path and the underlying reason:

| `err.code` | Thrown when |
|------------|-------------|
| `InvalidArg` | A value cannot be stored (see the table above), or the file does not contain valid JSON, or is nested too deeply. |
| `GenericFailure` | A filesystem operation failed: permissions, a directory in the way, a full disk. |

```js
const { RufDb } = require('@rufdb/node')

const db = new RufDb('db.json', {})
try {
  db.read()
} catch (err) {
  if (err.code === 'InvalidArg') {
    console.error(`db.json is corrupt: ${err.message}`)
  } else {
    throw err
  }
}
```

### Coming from lowdb

- There is no `db.data`. Read with `getData()`, which returns a copy, and replace with `setData()`.
- `update()` takes a merge patch, not a function.
- There are no presets and no in-memory adapter; every `RufDb` is backed by a JSON file.

## Python

### Loading

The distribution is called `rufdb`; the module it installs is `rufdb_py`:

```python
from rufdb_py import RufDb, read_db, write_db
```

Type stubs and a `py.typed` marker ship with the package, so type checkers see full signatures. The stubs name two aliases: `JSONValue` for what comes back, and `JSONLike` for what may be passed in.

### Reference

```python
class RufDb:
    def __init__(self, path: str, default_data: JSONLike) -> None: ...
    def read(self) -> None: ...
    def write(self) -> None: ...
    def get_data(self) -> JSONValue: ...
    def set_data(self, data: JSONLike) -> None: ...
    def update(self, patch: JSONLike) -> None: ...

def read_db(path: str, default_data: JSONLike) -> JSONValue: ...
def write_db(path: str, data: JSONLike) -> None: ...
```

| Member | Description |
|--------|-------------|
| `RufDb(path, default_data)` | Opens a database over a JSON file, holding `default_data` in memory. Reads nothing: call `read()`. |
| `read()` | Loads the file into memory. A missing file keeps the current data. |
| `write()` | Writes the in-memory data to the file, atomically. |
| `get_data()` | Returns a **copy** of the data, as plain `dict`, `list`, `str`, `int`, `float`, `bool`, and `None`. Changing the copy does not change the database. |
| `set_data(data)` | Replaces the in-memory data. Writes nothing: call `write()`. |
| `update(patch)` | Applies `patch` as an [RFC 7396 merge patch](#merge-patches) (`None` deletes a key), then writes. If the write fails, the in-memory data is rolled back and the exception is raised. |
| `read_db(path, default_data)` | Reads a file in one call: returns its contents, or `default_data` if it does not exist. |
| `write_db(path, data)` | Writes a file in one call. |

```python
from rufdb_py import RufDb

db = RufDb("todos.json", {"todos": []})
db.read()

data = db.get_data()  # a copy
data["todos"].append({"title": "write docs", "done": False})
db.set_data(data)
db.write()

db.update({"owner": "ada"})  # a merge patch, written immediately

pending = [t["title"] for t in db.get_data()["todos"] if not t["done"]]
print(pending)  # ['write docs']
```

`default_data` itself goes through the same conversion as everything else, so `read_db` on a missing file returns a converted copy of it, not the object you passed: a tuple comes back as a list, and dictionary keys come back sorted.

### Value conversion

Conversion follows `json.dumps`, including the exception types, except that it is stricter where `json.dumps` would lose information.

| Python value | Stored as |
|--------------|-----------|
| `None` | `null` |
| `bool` | `true` or `false` |
| `int`, including `IntEnum` | an integer. Must fit in 64 bits, signed or unsigned; larger raises `OverflowError`. |
| `float` | a number. `nan` and `inf` raise `ValueError`. |
| `str`, including `StrEnum` | a string. Unpaired surrogates raise `ValueError`. |
| `list`, `tuple` | an array |
| `dict` with `str` keys | an object. Any other key type raises `TypeError`. |
| anything else: `set`, `bytes`, `datetime`, `Decimal`, `Fraction`, your own classes | raises `TypeError`. `Decimal` and `Fraction` are refused rather than silently rounded to a float. |
| a container that contains itself | raises `ValueError: Circular reference detected` |
| more than 120 levels of nesting | raises `ValueError` |

Subclasses of `int`, `float`, `str`, `list`, and `dict` are accepted as their base type. Coming back, JSON integers become `int` (exact across the whole 64-bit range), and objects become `dict` with their keys in sorted order.

### Exceptions

| Exception | Raised when |
|-----------|-------------|
| `FileNotFoundError` | The operating system reports a missing file or directory. |
| `PermissionError` | The operating system refuses access. |
| `OSError` | Any other filesystem failure. The two above are `OSError` subclasses, so `except OSError` catches all three. |
| `ValueError` | The file is not valid JSON or is nested too deeply, or a value cannot be stored (see above). |
| `TypeError` | A value is not a JSON type. |
| `OverflowError` | An integer does not fit in 64 bits. |
| `RuntimeError` | An internal lock was poisoned by a thread that panicked. |

Messages include the file path and the operating system's reason; the `errno` and `filename` attributes are not set.

### Threads

A `RufDb` can be shared between threads. Operations on one instance are serialized internally, and the GIL is released during disk I/O and while waiting for another thread's operation, so other Python threads keep running.

## C API

The C API is a JSON-in, JSON-out interface over the same untyped database as the CLI. Build the libraries with the `ffi` feature (see [Installation](#c)), and save these declarations as `rufdb.h`:

```c
/* rufdb.h: declarations for the rufdb C API. */
#ifndef RUFDB_H
#define RUFDB_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct rufdb_db rufdb_db; /* opaque */

enum {
    RUFDB_OK            =  0,
    RUFDB_NULL_ARGUMENT = -1, /* a required pointer was NULL */
    RUFDB_INVALID_UTF8  = -2, /* a string argument was not UTF-8 */
    RUFDB_INVALID_JSON  = -3, /* JSON did not parse, or nests too deeply */
    RUFDB_IO            = -4, /* the filesystem refused the operation */
    RUFDB_LOCK          = -5, /* reserved; not produced by file databases */
    RUFDB_OTHER         = -6  /* anything else */
};

rufdb_db   *rufdb_open(const char *path, const char *default_data_json);
int32_t     rufdb_read(rufdb_db *db);
int32_t     rufdb_write(rufdb_db *db);
char       *rufdb_get_data(const rufdb_db *db);
int32_t     rufdb_set_data(rufdb_db *db, const char *json);
int32_t     rufdb_update(rufdb_db *db, const char *patch_json);
void        rufdb_free_string(char *s);
void        rufdb_close(rufdb_db *db);
const char *rufdb_last_error(void);
const char *rufdb_status_str(int32_t status);

#ifdef __cplusplus
}
#endif

#endif /* RUFDB_H */
```

### Functions

| Function | Description |
|----------|-------------|
| `rufdb_open(path, default_json)` | Creates a database over the JSON file at `path`, holding `default_json` in memory. Reads nothing. Returns `NULL` on failure. |
| `rufdb_read(db)` | Loads the file. A missing file is success, and keeps the current data; no status distinguishes the two. |
| `rufdb_write(db)` | Writes the in-memory data to the file, atomically. |
| `rufdb_get_data(db)` | Returns the data as pretty-printed JSON, in a new string that you must release with `rufdb_free_string`. Returns `NULL` on failure. |
| `rufdb_set_data(db, json)` | Replaces the in-memory data. Writes nothing. |
| `rufdb_update(db, patch_json)` | Applies an [RFC 7396 merge patch](#merge-patches), then writes. If the write fails, the patched data **stays** in memory, and a later successful `rufdb_write` will store it; call `rufdb_read` to discard it. |
| `rufdb_free_string(s)` | Releases a string from `rufdb_get_data`. Does nothing with `NULL`. |
| `rufdb_close(db)` | Releases a database. Does nothing with `NULL`. |
| `rufdb_last_error()` | Describes the most recent failure on the calling thread, or returns `NULL` if the most recent fallible call succeeded. |
| `rufdb_status_str(status)` | A fixed description of a status code, for when there is no message. |

Functions returning `int32_t` return `RUFDB_OK` (0) on success and a negative status on failure. `rufdb_open` and `rufdb_get_data` signal failure with `NULL`; call `rufdb_last_error()` for the reason.

### Rules

- **Strings in** must be NUL-terminated UTF-8. JSON arguments are subject to the same 120-level nesting limit as files.
- **Strings out.** A string from `rufdb_get_data` belongs to you: release it with `rufdb_free_string`, exactly once, and **unmodified**. The release recomputes the string's length, so shortening it in place, or overwriting its terminating NUL, corrupts the heap; copy it first if you need to edit it. Strings from `rufdb_last_error` and `rufdb_status_str` belong to rufdb: never free them.
- **Lifetime of errors.** `rufdb_last_error()` follows the `errno` convention: its string stays valid until the next rufdb call on the same thread, and is per-thread. `rufdb_free_string` and `rufdb_close` never change it.
- **Handles** from `rufdb_open` must be released with `rufdb_close` exactly once, and not used afterwards. A `NULL` handle is always safe to pass: fallible functions return `RUFDB_NULL_ARGUMENT`.
- **Threads.** One handle must not be used from two threads at the same time. Separate handles, even on the same file, are independent.
- **No unwinding.** A Rust panic never crosses into C. Nothing in the API is known to panic; if something did, the process would abort instead.

### Example

```c
#include <stdio.h>

#include "rufdb.h"

static int failed(int32_t status, const char *what) {
    if (status == RUFDB_OK) {
        return 0;
    }
    const char *detail = rufdb_last_error();
    fprintf(stderr, "%s failed: %s\n", what, detail ? detail : rufdb_status_str(status));
    return 1;
}

int main(void) {
    rufdb_db *db = rufdb_open("db.json", "{\"posts\":[]}");
    if (!db) {
        fprintf(stderr, "open failed: %s\n", rufdb_last_error());
        return 1;
    }

    if (failed(rufdb_read(db), "read") ||
        failed(rufdb_update(db, "{\"title\":\"hello from C\"}"), "update")) {
        rufdb_close(db);
        return 1;
    }

    char *json = rufdb_get_data(db);
    if (!json) {
        fprintf(stderr, "get_data failed: %s\n", rufdb_last_error());
        rufdb_close(db);
        return 1;
    }
    printf("%s\n", json);
    rufdb_free_string(json); /* unmodified, exactly once */

    rufdb_close(db);
    return 0;
}
```

Build and run it from the repository root, linking the shared library:

```sh
cargo rustc --release --lib --features ffi --crate-type cdylib --crate-type staticlib
cc example.c -I. -Ltarget/release -lrufdb -Wl,-rpath,"$PWD/target/release" -o example
./example
```

```json
{
  "posts": [],
  "title": "hello from C"
}
```

To link the static `librufdb.a` instead, add the system libraries that Rust's standard library needs on your platform; `cargo rustc --release --lib --features ffi --crate-type staticlib -- --print native-static-libs` lists them.

## Differences from lowdb

rufdb follows lowdb's model (`Low`, `LowSync`, adapters, presets), but deliberately differs in places. The main ones:

- **Falsy values are ordinary values.** lowdb skips writing, and discards on reading, data that JavaScript considers falsy (`0`, `""`, `false`). rufdb stores and loads them like anything else.
- **Keys are written in sorted order**, not JavaScript's property order.
- **Writes are hardened.** Each write stages into a private, unpredictably named file; permissions are preserved; missing parent directories are created; new databases are created `0600`.
- **Nesting is limited to 120 levels**, on read and on write.
- **A file that is not UTF-8 is an error**, rather than being decoded with replacement characters.
- **`Memory` stores copies**, not references to your object.
- **Test mode** uses `RUFDB_TEST_MODE` and the `_auto` presets, rather than `NODE_ENV=test`.
- **Errors are typed** (`RufDbError`), carrying the operation, the path, and the cause.
- **The Node.js and Python bindings** return copies from `getData()` / `get_data()` and take merge patches in `update()`.
- **Known gap:** lowdb's write library retries a failed rename on Windows, where virus scanners briefly lock files. rufdb does not yet.

[DIFFERENCES.md](DIFFERENCES.md) lists every difference, with the reasoning behind each; the repository's `tests/differences_tests.rs` pins them so the list cannot drift from the code.

## Project layout

```text
rufdb/
├── Cargo.toml              crate manifest and feature flags
├── src/
│   ├── lib.rs              public re-exports and the JsonDb alias
│   ├── core/               Low, LowSync, and the Adapter and SyncAdapter traits
│   ├── adapters/           MAX_DEPTH and the shared JSON parsing policy
│   │   ├── memory.rs       Memory and MemorySync
│   │   ├── node/           the file adapters: TextFile, DataFile, JSONFile (sync and async)
│   │   └── browser/        WebStorage, LocalStorage, SessionStorage (feature "browser")
│   ├── presets/            the json_file_* and *_storage presets
│   ├── merge.rs            json_merge_patch (RFC 7396)
│   ├── error.rs            RufDbError
│   ├── ffi/                the C API (feature "ffi")
│   └── bin/cli.rs          the rufdb command-line tool
├── tests/                  integration tests
├── bindings/
│   ├── node/               @rufdb/node, built with napi-rs
│   │   ├── src/lib.rs      the RufDb class, readDb, writeDb
│   │   ├── src/convert.rs  conversion between JavaScript values and JSON
│   │   └── test/           tests, run with node --test
│   └── python/             rufdb on PyPI, built with PyO3 and maturin, imported as rufdb_py
│       ├── src/lib.rs      the RufDb class, read_db, write_db
│       ├── rufdb_py.pyi    type stubs
│       └── tests/          tests, run with unittest
├── DIFFERENCES.md          every behavioral difference from lowdb
├── CHANGELOG.md
└── LICENSE
```

`adapters/node/` keeps lowdb's directory name; the adapters in it are ordinary filesystem adapters and work anywhere `std::fs` does. Build output (`target/` directories, the generated `index.js`, `index.d.ts` and `.node` files, and Python wheels) is not part of the source tree and is ignored by git.

## Development

```sh
# Tests, across feature sets
cargo test --all-features
cargo test --no-default-features

# Formatting and lints
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings

# The minimum supported Rust version
cargo +1.85.0 build --all-targets --all-features

# Documentation, as docs.rs builds it
cargo doc --no-deps --all-features

# wasm: the browser adapters only
cargo check --target wasm32-unknown-unknown --lib --no-default-features --features browser

# The Node.js binding
cd bindings/node && npm install && npm run build && npm test

# The Python binding, inside a virtual environment
cd bindings/python && pip install maturin && maturin develop --release && python -m unittest discover -s tests
```

The Rust examples in this README are compiled as doctests by `cargo test --all-features`, so they cannot silently fall out of date with the API.

## License

[MIT](LICENSE)
