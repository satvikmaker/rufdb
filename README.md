<div align="center">

<img src="website/public/logo.svg" alt="" width="72" height="72">

# rufdb

**A JSON file you can trust with your data.**

[![npm](https://img.shields.io/npm/v/rufdb-js?color=c2410c&label=npm)](https://www.npmjs.com/package/rufdb-js)
[![PyPI](https://img.shields.io/pypi/v/rufdb?color=c2410c&label=PyPI)](https://pypi.org/project/rufdb/)
[![crates.io](https://img.shields.io/crates/v/rufdb?color=c2410c&label=crates.io)](https://crates.io/crates/rufdb)
[![CI](https://img.shields.io/github/actions/workflow/status/satvikmaker/rufdb/ci.yml?branch=main&label=CI)](https://github.com/satvikmaker/rufdb/actions/workflows/ci.yml)
[![license](https://img.shields.io/badge/license-MIT-black)](LICENSE)

[Documentation](https://satvikmaker.github.io/rufdb/docs/) · [Quick start](https://satvikmaker.github.io/rufdb/docs/quick-start/) · [Recipes](https://satvikmaker.github.io/rufdb/docs/guides/recipes/) · [API reference](https://satvikmaker.github.io/rufdb/docs/reference/) · [Coming from lowdb](https://satvikmaker.github.io/rufdb/docs/from-lowdb/) · [Comparison](#how-it-compares)

</div>

---

rufdb keeps your app's data in a plain `db.json`. You change it as an ordinary object, and it is written back safely: a crash never leaves half a file, and several programs can change it at once without losing each other's work.

It is fast, too. In JavaScript, an update takes a few **microseconds**, in a file with a hundred records or a hundred thousand, because only what changed is written.

rufdb is written in Rust, with packages for **JavaScript**, **Python** and **Rust**, a **C** library and a **command-line** tool. Code written for [lowdb](https://github.com/typicode/lowdb) 7 runs on it unchanged.

## Quick look

**JavaScript**: `npm install rufdb-js`

```js
import { JSONFile, RufDB } from 'rufdb-js'

const db = new RufDB(new JSONFile('db.json'), { posts: [] })
await db.read()

await db.update(({ posts }) => posts.push({ title: 'Hello', views: 0 }))

const popular = db.data.posts.filter(post => post.views > 100)
```

**Python**: `pip install rufdb`

```python
import rufdb

db = rufdb.open("db.json", {"posts": []})

db.data["posts"].append({"title": "Hello", "views": 0})
db.write()

popular = [post for post in db.data["posts"] if post["views"] > 100]
```

**Rust**: `cargo add rufdb`

```rust
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Post {
    title: String,
    views: u32,
}

fn main() -> Result<(), rufdb::Error> {
    let mut db = rufdb::open("db.json", Vec::<Post>::new())?;

    db.update(|posts| posts.push(Post { title: "Hello".into(), views: 0 }))?;

    let popular = db.data.iter().filter(|post| post.views > 100);
    Ok(())
}
```

**Shell**: `cargo install rufdb --features cli`

```console
$ rufdb db.json init '{"posts": []}'
$ rufdb db.json set posts.0 '{"title": "Hello", "views": 0}'
$ rufdb db.json get posts.0.title
"Hello"
```

## Why rufdb

- **A write lands whole or not at all.** New contents go to a private file that then replaces the old one in a single step. Kill the program at any point, and `db.json` is still valid. With `durable`, it also survives a power cut.
- **Small changes are cheap.** In JavaScript, `update` adds a line to a journal beside the file, and a thread in the background puts it into `db.json` within about a second. rufdb reads both, in every language, so nobody sees old data.
- **Several programs can share a file.** A transaction reads, changes and writes as one step, and others wait for it. That holds between threads, processes and languages: a Node.js server, a Python script and a shell command can all edit one file.
- **The file stays yours.** It is indented JSON. Open it in an editor, commit it, read it with `jq`. rufdb keeps the permissions you gave it.
- **There is nothing to run or learn.** No server, no schema, no query language. Your data is an object, a dict or a struct.

### Transactions

```js
import { JSONFile, RufDB } from 'rufdb-js'

const db = new RufDB(new JSONFile('stock.json'), { left: 10 })

await db.update(data => {
  if (data.left === 0) throw new Error('sold out') // nothing is written
  data.left--
})
```

```python
import rufdb

db = rufdb.open("stock.json", {"left": 10})

with db.transaction() as data:
    if data["left"] == 0:
        raise ValueError("sold out")  # nothing is written
    data["left"] -= 1
```

In JavaScript, every update is a transaction. The data in it is what is in the file at that moment, not what your program loaded earlier. More in the [guide](https://satvikmaker.github.io/rufdb/docs/guides/transactions/).

The [recipes](https://satvikmaker.github.io/rufdb/docs/guides/recipes/) have complete programs for records with IDs, settings, a job queue, an HTTP API and more.

## How it compares

| | rufdb 3 | lowdb 7 | lowdb 8 |
|---|---|---|---|
| Change one of 100 records | **3.6 µs** | 320 µs | 4.1 µs |
| Change one of 10,000 records | **4.1 µs** | 8.3 ms | 4.5 µs |
| Change one of 100,000 records | 4.7 µs | 78 ms | **4.6 µs** |
| Add one to 10,000 records | **4.7 µs** | 8.2 ms | 5.1 µs |
| Change all of 10,000 records | **6.1 ms** | 8.1 ms | 13 ms |
| Look through 10,000 records | **39 µs** | 40 µs | 1.6 ms |
| Open a file with 10,000 records | 9.6 ms | 9.4 ms | **6.3 ms** |
| A program that opens a small file, changes it and ends | 48 ms | 51 ms | **46 ms** |
| 8 programs add 1 to a number, 100 times each | **800 of 800** | 765 of 800 | 600 of 800 |
| How long that took | 120 ms | 4.0 s | 120 ms |

Measured on **23 December 2026** in a container on Linux 6.18.60-instabox x64, 4 × AMD EPYC, with Node.js 24.24.0, lowdb 7.0.1 and 8.0.3. Every number is the median of nine rounds.

**lowdb 7** is where the API comes from. It is a fine library for one process and a small file. It writes all of the file for every change, so the time grows with the file.

**lowdb 8** is a new design: a `.jsonl` log that every update adds a line to. rufdb 3 learned that from it, and keeps the changes beside the file, so that `db.json` stays plain JSON. lowdb 8 opens a large file faster. It is for one process at a time: when another one has changed the file, it reports an error and stops.

**SQLite** is what to use for more than some tens of megabytes, or for queries that need an index. rufdb holds all of the data in memory.

Python and Rust still write the whole file for every change. The [comparison page](https://satvikmaker.github.io/rufdb/docs/project/comparison/) has the rest of the numbers, how they were measured, and how to repeat that.

## Coming from lowdb

Change the import. Your code and your `db.json` stay as they are.

```diff
- import { JSONFilePreset } from 'lowdb/node'
+ import { JSONFilePreset } from 'rufdb-js/node'
```

`Low`, `LowSync` and the presets work like lowdb 7's, and pass its own tests. They also write the whole file for every change, like lowdb 7. When you are ready, move to `RufDB` for the fast updates. The [guide](https://satvikmaker.github.io/rufdb/docs/from-lowdb/) shows how, and lists the few differences.

## Packages

| | Install | Needs | Reference |
|---|---|---|---|
| **JavaScript** | `npm install rufdb-js` | Node.js 22.12 | [Docs](https://satvikmaker.github.io/rufdb/docs/reference/javascript/) |
| **Python** | `pip install rufdb` | Python 3.11 | [Docs](https://satvikmaker.github.io/rufdb/docs/reference/python/) |
| **Rust** | `cargo add rufdb` | Rust 1.89 | [Docs](https://satvikmaker.github.io/rufdb/docs/reference/rust/), [docs.rs](https://docs.rs/rufdb) |
| **Command line** | `cargo install rufdb --features cli` | Rust 1.89 | [Docs](https://satvikmaker.github.io/rufdb/docs/reference/cli/) |
| **C** | Build from source | Rust 1.89 | [Docs](https://satvikmaker.github.io/rufdb/docs/reference/c/) |

The JavaScript and Python packages come compiled for Linux (glibc and musl), macOS and Windows, on x64 and arm64. They have no dependencies, and include types.

## Stability

rufdb follows [semantic versioning](https://semver.org). Every change is tested on Linux, macOS and Windows, with the oldest and newest supported Node.js and Python, and every example in this README and the documentation is run. What changed in each version is in the [changelog](CHANGELOG.md).

## Contributing

Bug reports, ideas and pull requests are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md). Report vulnerabilities [privately](SECURITY.md).

## Author

rufdb is built and maintained by **Satvik Jagannath** ([satvikmaker](https://github.com/satvikmaker) on GitHub).

The API is the work of [typicode](https://github.com/typicode), who made lowdb.

## License

MIT © Satvik Jagannath and rufdb contributors
