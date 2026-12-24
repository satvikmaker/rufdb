# rufdb

**A JSON file you can trust with your data.**

A small database that keeps your app's data in a plain `db.json`. Writes are atomic, and several processes can change the file at once.

```sh
pip install rufdb
```

```python
import rufdb

# Load db.json, or start from the default if there is none yet.
db = rufdb.open("db.json", {"posts": []})

# The data is an ordinary dict. Change it, and write it when you are ready.
db.data["posts"].append({"title": "Hello", "views": 0})
db.write()

# Read, change and write in one step that no other process can come in between.
with db.transaction() as data:
    data["posts"][0]["views"] += 1
```

## API in short

| | |
|---|---|
| [`rufdb.open(path, default, *, durable=False)`](https://satvikmaker.github.io/rufdb/docs/reference/python/#rufdbopenpath-default--durablefalse) | Open a JSON file |
| [`db.data`](https://satvikmaker.github.io/rufdb/docs/reference/python/#dbdata) | The data, as ordinary dicts and lists |
| [`db.write()`](https://satvikmaker.github.io/rufdb/docs/reference/python/#dbwrite) | Store it |
| [`db.update(change)`](https://satvikmaker.github.io/rufdb/docs/reference/python/#dbupdatechange) | Change it and store it, in one line |
| [`with db.transaction() as data:`](https://satvikmaker.github.io/rufdb/docs/reference/python/#dbtransaction) | Change what is in the file now, while others wait |
| [`db.read()`](https://satvikmaker.github.io/rufdb/docs/reference/python/#dbread) | Load the file again |

The [reference](https://satvikmaker.github.io/rufdb/docs/reference/python/) has every function, with its parameters, exceptions and examples, and the [recipes](https://satvikmaker.github.io/rufdb/docs/guides/recipes/) have complete programs.

## Good to know

- For Python 3.11 or newer, on Linux (glibc and musl), macOS and Windows, on x86-64 and ARM64.
- Type hints are included, and there are no dependencies.
- The part that handles files is written in Rust, and shared with packages for [JavaScript](https://www.npmjs.com/package/rufdb-js) and [Rust](https://crates.io/crates/rufdb). They can all use one file at the same time.
- All of the data is in memory, and every write replaces the whole file. For more than a few megabytes, or many writes per second, use SQLite.

[Documentation](https://satvikmaker.github.io/rufdb/docs/) · [Reference](https://satvikmaker.github.io/rufdb/docs/reference/python/) · [Changelog](https://github.com/satvikmaker/rufdb/blob/main/CHANGELOG.md)

MIT © Satvik Jagannath and rufdb contributors
