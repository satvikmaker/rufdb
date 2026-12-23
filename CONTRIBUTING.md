# Contributing

Bug reports and pull requests are welcome. For anything larger than a fix, open an issue first, so that we agree on what it should do.

## Where things are

| | |
|---|---|
| `src/` | The Rust crate: the core, the command line (`src/bin`), the C API (`src/ffi.rs`) |
| `src/journal/` | Small changes to large files. Start with the comment in `mod.rs` |
| `bindings/node/` | The npm package: `index.js` is the API, `changes.js` notes what an update changes, `src/` handles the files |
| `bindings/python/` | The Python package, built the same way |
| `website/` | The documentation |
| `bench/` | The comparison with lowdb. [How it measures](bench/README.md) |

## Test

You need Rust 1.89, Node.js 22.12 and Python 3.11, or newer.

```sh
# Rust, the command line and the C API
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
cargo test --release --features ffi --test ffi

# JavaScript
cd bindings/node
npm ci && npm run build
npm test && npm run typecheck

# Python, in a virtual environment
pip install ./bindings/python mypy
python -m unittest discover bindings/python/tests
mypy --strict bindings/python/python

# One file changed from Node.js, Python and the command line at once
cargo build --features cli
python tests/together.py target/debug/rufdb

# Every example in the documentation; needs both packages above and a C compiler
node website/check-examples.js

# Only those on some pages
node website/check-examples.js reference/python
```

Examples in the documentation are complete programs, and they are run. If a comment follows a `console.log`, `print`, `println!` or `puts`, the program has to print just that. Signatures go into blocks marked `ts`, `py`, `rs` or `c`, and are not run.

`bindings/node/test/lowdb.test.js` has lowdb 7's own tests. Do not change what they expect.

If you add a test, break the code it covers and see it fail.

To work on the website, you need Node.js 24:

```sh
cd website
npm ci && npm run dev
```

## Release

1. Set the new version in `Cargo.toml`, `bindings/node/Cargo.toml`, `bindings/node/package.json` and `bindings/python/Cargo.toml`, and run `cargo check` in the first, second and fourth, and `npm install` in `bindings/node`, to update the lock files.
2. Add a section to `CHANGELOG.md`, and write `.github/release-notes/<version>.md`: a title, an empty line, and what is new for users.
3. Merge that to `main`.
4. Run the **Release** workflow on `main`. It is a dry run: it builds and tests everything, and publishes nothing.
5. Run it again with **dry-run** off.

The workflow has no passwords or tokens. crates.io, npm and PyPI are told to trust it instead. That has to be set up once per registry, by an owner of the package:

| | Where | What |
|---|---|---|
| crates.io | The crate's Settings, Trusted Publishing | Repository `satvikmaker/rufdb`, workflow `release.yml`, environment `release` |
| npm | The package's Settings, Trusted Publisher | The same, with `npm publish` as an allowed action |
| PyPI | The project's Settings, Publishing | The same |

PyPI accepts this before the first release, as a "pending" publisher. crates.io and npm only do for a package that exists, so its first version has to be published by hand.
