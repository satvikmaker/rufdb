# Changelog

rufdb follows [semantic versioning](https://semver.org). The crate, the npm package and the Python package share one version number.

## 2.0.0

The first version on crates.io, npm and PyPI. Versions 0.1 and 0.2 existed only in this repository; everything below is compared to 0.2.

### New

- **Transactions.** `transaction` reads, changes and writes a file as one step, and keeps other transactions out until it is done: from other threads, other processes and other languages. If it fails, nothing changes.
- **`durable`**, for writes that survive a power cut.
- **The JavaScript package has the API of lowdb 7**, and passes its tests: `Low`, `LowSync`, the presets, and the JSON, text, data and memory adapters. `db.data` is an ordinary object.
- **The Python package has live data too.** `rufdb.open()` returns a database whose `data` is an ordinary dict or list, with `update()`, and `transaction()` as a context manager.
- **`rufdb::open` and `rufdb::open_async`** open a file in one call.
- **`DataFile`** keeps any text format, not only JSON.
- **Command line**: `init`, `delete` and `patch`. Every edit is a transaction, and keeps the order of keys and every digit of numbers.
- Compiled packages for Linux (glibc and musl), macOS and Windows, on x64 and arm64.
- A [website](https://satvikmaker.github.io/rufdb/) with guides, references and measurements.

### Faster

- Reading and writing in JavaScript. V8 parses and writes the JSON, and only the text goes through Rust. Every value used to be converted on its own.
- Writing in Rust. The limit on nesting is checked while writing, not in a separate pass.

### Fixed

- Two processes that write one file no longer use the same temporary file.
- On Windows, a write tries again for up to a second when a virus scanner has the file open.
- Deeply nested or circular data causes an error, and no longer ends the process.
- An async write that is abandoned halfway can no longer replace a newer one.
- An error names the file or directory that caused it, also when that is not the database itself.
- A path that names no file, such as an empty one, is an error at once. Reading used to work, and writing failed.

### Changed

- The npm package is `rufdb`, and was `@rufdb/node`. The Python module is `rufdb`, and was `rufdb_py`.
- `RufDbError` is `rufdb::Error`, and always says which file it is about. Your own errors go into it with `Error::custom`.
- `JSONFile` and `JSONFileSync` are `JsonFile` and `JsonFileSync` in Rust.
- `LocalStorage` and `SessionStorage` are one adapter, `WebStorage`.
- Async adapters are written with `async fn`.
- New files get ordinary permissions, like those of any other program, and not `0600`. Existing files keep theirs, as before.
- The oldest supported versions are Rust 1.89, Node.js 22.12 and Python 3.11.

### Removed

- The Rust presets, and the `RUFDB_TEST_MODE` variable. Use `rufdb::open`, or `LowSync::new` with the adapter you want.
- `getData`, `setData`, `read_db` and `write_db` in the JavaScript and Python packages. Use `db.data`.
- The `browser` and `fsync` features. `WebStorage` is always there, and `durable` replaces the other.
