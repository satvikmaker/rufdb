# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.2.0] — unreleased

Version 0.1.0 existed only in git and was never published. Everything below is
breaking relative to that tree.

### Changed — breaking

- **The project was renamed `rsdb` to `rufdb`.** This is the single largest
  break: the crate name, the npm scope (`@rsdb/node` to `@rufdb/node`), the PyPI
  distribution (`rsdb` to `rufdb`), the Python import name (`rsdb_py` to
  `rufdb_py`), every Rust path, the CLI binary, and every exported C symbol.
  Nothing was published under the old name, so no upgrade path is needed.

- **`RufDbError` is `Clone`, and its variants changed shape.** The async write
  coalescer hands one failure to several waiting writers, so the payloads moved
  behind `Arc`:
  - `Io(std::io::Error)` → `Io { op: &'static str, path: PathBuf, source: Arc<std::io::Error> }`.
    Errors now name the operation and the file: "No such file or directory" on
    its own is not actionable, and on the write path it was ambiguous between
    the parent directory, the staging file, and the target.
  - `Json(serde_json::Error)` → `Json(Arc<serde_json::Error>)`.
  - `Lock(String)` → `Lock`. The string was always the same constant.
- **`impl From<std::io::Error> for RufDbError` was removed.** The new `Io`
  variant needs an operation and a path, which `From` cannot supply. Use
  `RufDbError::io(op, path, source)`; `?` on an `io::Result` no longer converts
  automatically. `From<serde_json::Error>` is retained.
- **`rufdb::core` is private.** Use the crate-root re-exports:
  `rufdb::{Adapter, AdapterFuture, Low, LowSync, SyncAdapter}`.
- **`rufdb::adapters::{memory, node}` are private.** The types are re-exported
  one level up, so `rufdb::adapters::node::JSONFile` becomes
  `rufdb::adapters::JSONFile`.
- **The `wasm` feature is now `browser`.** It gates key-value adapters and
  contains no wasm-specific code or dependencies; the old name implied a target
  requirement that does not exist.
- **Edition 2021 → 2024**, with `rust-version = "1.85"` now declared and
  verified against that toolchain.
- **Every C FFI entry point that dereferences a caller pointer is now
  `unsafe`**: `#[no_mangle] pub extern "C" fn` became
  `#[unsafe(no_mangle)] pub unsafe extern "C" fn`. Rust callers of the `ffi`
  feature now need `unsafe` blocks; declaring these safe was wrong, since they
  dereference pointers Rust cannot check. `rufdb_status_str` takes an `i32` and
  stays safe.
- **Every exported C symbol was renamed** `rsdb_*` to `rufdb_*` as part of the
  project rename below. The ABI *shape* is unchanged, but a C caller linking the
  old library gets undefined symbols and must update its declarations.

### Changed — breaking, bindings only

- **Python**: `requires-python` `>=3.8` → `>=3.11`. 3.8, 3.9 and 3.10 are all
  EOL or imminently so. The PyPy classifier was dropped — pyo3 0.29 needs
  PyPy 7.3 targeting 3.11+, and no PyPy wheel is built or tested.
- **Node**: `engines.node` is now declared as `>= 22.13.0`. There was no
  `engines` field before, so any Node version appeared supported; Node 20 and
  below are EOL, and `@napi-rs/cli` does not run on 21.x or 23.0–23.4.
- **Node**: `@napi-rs/cli` `^2` → `^3.8.6`, and the `napi` config moved to the
  v3 schema (`name`/`triples` → `binaryName`/`targets`). Anyone building this
  binding from source needs the new CLI.

### Added

- `RufDbError::io()`, `::path()`, and `::io_kind()` — the last lets callers
  branch on `NotFound` or `PermissionDenied` without parsing a message.
- `json_merge_patch` (RFC 7396), previously duplicated in three crates.
- `JsonDb`, the alias for `LowSync<Value, JSONFileSync<Value>>` shared by the
  FFI layer and both bindings.
- `AdapterFuture`, naming the boxed future every async adapter returns.
- C FFI: `RufDbStatus`, `rufdb_last_error()`, and `rufdb_status_str()`. Failures
  were previously an undifferentiated `-1`.
- `[package.metadata.docs.rs] all-features = true`, so docs.rs stops omitting
  the `ffi` and browser modules.

### Removed

- The `thiserror` dependency. `Display` and `Error` are hand-written so that
  `source()` yields the concrete error rather than `&Arc<E>`, keeping
  `downcast_ref::<io::Error>()` and `serde_json::Error::line()` reachable.

### Fixed

- **Concurrent writers were told a write succeeded when nothing was written.**
  A writer whose data another writer had already taken returned an
  unconditional `Ok(())` without consulting that flush's result. Measured
  against 0.1.0 at ~94% of writers under contention (1200 of 1280, writing to a
  path where every write must fail). Writers now report the covering flush's
  real outcome.
- **Two writers on one path corrupted each other.** Every write staged through
  a single fixed `.<name>.tmp`; staging paths are now private per write.
- **Writes silently widened file permissions.** A rename replaces the inode, so
  a database restricted to `0600` came back `0644`.
- **Documents could be written but not read back.** Serialization has no depth
  limit but `serde_json`'s reader caps nesting at 128; the adapter and the C FFI
  now parse with the cap lifted.
- **A cancelled async write could overwrite a later one that already reported
  success.** `spawn_blocking` made the commit itself uncancellable, but the
  coalescer's own future was not — dropping it released the write lock while the
  abandoned rename was still in flight, so the next writer committed
  concurrently and the older payload frequently landed last. Measured at 86
  reverts per 95 cancellations. The lock guard and the outcome record now move
  into the blocking task, making the flush indivisible.
- **The staging file was predictable and opened without `O_EXCL`.** The name was
  `.{db}.{pid}.{seq}.tmp` with `seq` counting from zero in every process, so
  anyone able to create files in the database's directory could pre-plant a
  symlink and redirect the write — overwriting a file of their choosing and
  leaving the database itself a symlink that every later read followed. Staging
  names are now unpredictable and created with `create_new`, which refuses to
  follow a plant. Affects the sync path too, so this reached the CLI, the C FFI
  and both bindings.
- **The staging file was world-readable while it held the whole database.** It
  was created at the umask default and only chmod'd after the payload was
  written, so a `0600` database was exposed at `0644` for the duration of every
  write. It is now created `0600` and widened just before the rename. New
  databases are consequently created `0600` rather than at the umask default.
- **Node: a circular object was reported as a depth failure.** Once the binding
  did its own conversion the crash was gone — the depth bound stopped the
  recursion — but a self-referencing object was rejected as "nested deeper than
  the 120-level limit", pointing the reader at deep nesting that does not exist.
  It now tracks the containers it is inside and raises "Converting circular
  structure to JSON", matching `JSON.stringify` and the Python binding's
  `json.dumps`-identical message. Identity goes through `napi_strict_equals`,
  since one JS object can be reached through several handles. Shared
  (non-cyclic) references are unaffected — only an object that is its own
  ancestor is a cycle.
- Both bindings gained test suites, run with `npm test` and
  `python -m unittest discover -s tests`. Neither had one before.
- **Node: deeply nested input aborted the process.** napi's `serde_json::Value`
  conversion recurses unbounded, so a ~1700-deep payload exhausted the native
  stack and V8 aborted — not a JS exception, so `try/catch` could not stop it,
  and the input can be an ordinary request body. The binding now does its own
  conversion with a depth bound. Python had the same defect at ~50,000 levels
  (SIGSEGV) and is fixed the same way.
- **Node: integers past 2^53 came back as `BigInt`.** A number written to the
  database returned as a value `JSON.stringify` throws on and arithmetic refuses
  to mix, while `index.d.ts` declared `number` — so `tsc --strict` accepted code
  that threw twice at runtime. Results are now always JS numbers, matching
  `JSON.parse` of the same file.
- **Node: a `"__proto__"` key was dropped and installed as the result's
  prototype.** Result objects were built with `[[Set]]`, which runs the
  `Object.prototype.__proto__` setter. The key vanished from the data, arbitrary
  property reads then succeeded on the returned object, and a round trip
  corrupted the document. Keys are now defined, not assigned.
- **Node: inherited enumerable properties were written to the database.** napi's
  `Object::keys` is `for...in`, so any `Object.create(defaults)` silently gained
  the defaults as stored keys. Own enumerable string keys only now.
- **Node: `toJSON` was ignored and oversized `BigInt`s were stringified.**
  `new Date()` stored as `{}`; a `BigInt` wider than 64 bits silently became a
  JSON *string*, permanently changing a field's type. Now `toJSON` is honoured
  as `JSON.stringify` does, and an oversized `BigInt` raises — matching what
  Python already did.
- **Python: `Decimal` and `Fraction` were silently rounded to floats.** The
  numeric arms went through `extract`, which honours `__index__`/`__float__`.
  `json.dumps` raises `TypeError` for both, and now so does this — the numeric
  arms gate on the exact type.
- **Python: `get_data`/`set_data` blocked on the lock while holding the GIL.**
  The earlier fix covered `read`/`write` only, which bought nothing when another
  thread then parked on the same lock: an unrelated pure-Python thread ran at
  52% of baseline. Both now release the GIL before taking the lock, and
  `get_data` no longer holds the read guard across Python allocation. Measured
  at 98% of baseline after.
- **`update()` could wedge a database permanently.** Both bindings applied the
  merge patch in memory and then wrote; when the write failed the patch stayed
  applied, so every later `write()` retried it — and if the patch was what made
  the write fail, there was no way back, since `data` is not exposed. Both now
  roll back on failure.
- **The depth cap was set against the wrong stack.** `MAX_DEPTH` was 1024,
  sized against the 8 MiB main thread. Parsing costs ~480 bytes per level, so a
  C caller on an ordinary worker thread (512 KiB on macOS, 128 KiB on musl) died
  with a bare `SIGBUS` — and `rufdb_read` triggered it from *file contents*, in
  exactly the band the check let through. Now 120, sized for the smallest
  realistic stack, with `serde_json`'s own limit restored underneath as a
  backstop rather than switched off.
- **`json_merge_patch` recursed without a bound**, though it is public and both
  bindings reach it without going through the depth-checked parser.
- CLI: `println!` panics on `EPIPE`, so `rufdb db.json get | head` exited 101 —
  and on the mutating commands the panic came *after* the write had landed,
  reporting a crash for a change that succeeded. A closed pipe is now a clean
  exit.
- CLI: two of the five examples in `--help` failed against the database the
  first example creates. A numeric path segment vivified as an object key, so
  `set posts.0.title` produced `{"posts":{"0":...}}` on a fresh database and
  "Index 0 out of bounds" on an existing `[]`. The following segment now decides
  the shape, and appending one past the end works mid-path as it already did at
  the end.
- CLI: a non-UTF-8 argument panicked with exit 101; argument 1 is a file path,
  which on Linux is arbitrary bytes. Also: `rufdb <file> --help` was "Unknown
  command", `get` on a missing file printed `{}` and exited 0, `get` reported a
  malformed path as a missing key, `arr.+1`/`arr.01` aliased `arr.1`, and the
  "cannot descend" error named the key being looked up rather than the value
  that had no members.
- `RufDbError::Cancelled` is gone — nothing produced it once the coalescer fix
  landed. Over-depth failures are now `DepthLimit` rather than a `Custom`
  string, so the C FFI reports `InvalidJson` instead of `Other` and Python
  raises `ValueError` instead of `RuntimeError`.
- Packaging: the npm tarball and the Python wheel shipped no license text
  despite both declaring MIT; `@rufdb/node` is scoped and had no
  `publishConfig.access`, so `npm publish` would have failed or published
  privately; the wheel's metadata had no author or keywords.

- **Floats did not survive a round trip.** `serde_json`'s default parser is fast
  but approximate: over a sample of 100,000 finite `f64`s, 29.58% came back an
  ULP away from what was written, so reading a database silently altered stored
  values. Building with `float_roundtrip` makes parsing bit-exact.
- **Node: integers above `u32::MAX` were written as floats.** napi's
  `serde_json::Value` conversion only recognizes integers up to `u32::MAX`, so a
  timestamp or a large ID landed in the file as `5000000000.0`. A Rust or Python
  consumer reading that field as an integer got `invalid type: floating point`,
  making Node-written databases unreadable elsewhere. Integral numbers are now
  encoded the way `JSON.stringify` writes them.
- **Python: integers above `i64::MAX` lost precision**, silently becoming floats
  (`2**63 + 1` was stored as `9.223372036854776e18`). `u64` is now exact and
  anything wider raises `OverflowError`. `NaN`/`Infinity` raise `ValueError`
  instead of being stored as `null`, and non-JSON types raise `TypeError`
  instead of being stringified.
- **Python held the GIL across disk writes.** `read`/`write` now release it.
- CLI: objects with numeric keys (`{"0": …}`) were unreachable; out-of-range
  array `set` silently appended while reporting the requested index; `--help`
  exited 1 and wrote to stderr; there was no `--version`.
- `tokio` narrowed from `features = ["full"]` to `["fs", "sync", "rt"]`. `rt` is
  required but not implied — `tokio::fs` dispatches through `spawn_blocking`,
  which without it compiles to a stub that panics at runtime.
