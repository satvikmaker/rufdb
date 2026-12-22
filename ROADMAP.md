# Roadmap

What may come after 2.0. There are no dates, and nothing here is promised. To move something up, [open an issue](https://github.com/satvikmaker/rufdb/issues) and say what you need it for.

## Next

- **Prebuilt command-line tool**: `rufdb` without a Rust toolchain, from GitHub Releases and Homebrew.
- **Prebuilt C library**: the same for `librufdb` and its header.
- **`asyncio` for Python**: `async with db.transaction()`, instead of `asyncio.to_thread`.
- **Watching for changes**: be told when another program has changed the file, to read it again.

## Later

- **Validation**: a schema of your choice, checked when the data is read and before it is written.
- **Bun and Deno**, tested on every change like Node.js is.
- **A timeout for transactions**, for programs that would rather fail than wait.

## Not planned

- **A query language or indexes.** Your language can filter a list, and SQLite does the rest better.
- **A server, or sync between machines.**
- **A binary or append-only format.** That the file is plain JSON is the point.
