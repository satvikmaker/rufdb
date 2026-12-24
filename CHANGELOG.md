# Changelog

rufdb follows [semantic versioning](https://semver.org). The crate, the npm package and the Python package share one version number.

## 3.0.1

### New

- The JavaScript package is on npm, as `rufdb-js`. npm does not allow the name `rufdb`: it is too close to that of another package.

### Fixed

- Windows: reading a file could fail with "Access is denied" at the moment that its journal was deleted, which happens when a program closes the file or ends. Nothing was lost, but the read returned an error. Now it waits until that is over, as writing always has.
- The READMEs on crates.io and PyPI give the right name of the npm package.

## 3.0.0

The fast one. In JavaScript, an update takes a few microseconds, however large the file is.

### New

- **`RufDB`** and `RufDBSync`, the main classes of the JavaScript package. `update` and `transaction` store only what changed, in a journal beside `db.json`, which a thread in the background folds into it within about a second. `db.json` is a whole, plain JSON file at every moment, and rufdb finds the newest changes in every language. ([How it works](https://satvikmaker.github.io/rufdb/docs/project/how-it-works/#writing-what-changed))
- `update` in `RufDB` is a transaction: it starts from what is in the file, and nothing changes if it fails.
- `close()`, and `await using`, put everything into `db.json` and leave no other file behind. That also happens by itself when the program ends.
- Rust: `RufDB` and `RufDBSync` are the names of the database types.

### Faster

Compared to 2.0, with 10,000 records:

- An update with `RufDB` instead of `Low`: about a thousand times.
- Durable updates in JavaScript that do not wait for each other share the wait for the disk.
- Writing whole files from JavaScript and Python. They write compact JSON, and Rust adds the line breaks and spaces. In Python that is several times as fast.

### Fixed

- TypeScript: `new RufDB(new JSONFile('db.json'), { visits: 0 })` compiles without a type argument, and the data has the type of the default. So does `Low`.
- Python: a process that is forked during a transaction no longer keeps the lock after it. Processes that are forked from one no longer use the same names for their temporary files, which made writes fail.

### Changed

- `Low` and `LowSync` in JavaScript extend `RufDB` and `RufDBSync`, and work as before: like lowdb 7, writing the whole file for each change. They are there for code written for lowdb. So are the presets, which return them.
- In Rust, `Low` and `LowSync` are other names of `RufDB` and `RufDBSync`.
- A plain write takes the lock too, so it waits for a transaction on the same file to finish. It used to go ahead. So writing to a file inside its own transaction, through another object, waits forever.
- **Do not use 2.0 and 3.0 on the same file at the same time.** 2.0 does not know the journal: it would not see the newest changes, and what it writes would replace them.

## 2.0.0

The first version on crates.io and PyPI. Versions 0.1 and 0.2 existed only in this repository; everything below is compared to 0.2.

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

- The JavaScript package is no longer called `@rufdb/node`. The Python module is `rufdb`, and was `rufdb_py`.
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
