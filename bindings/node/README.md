# rufdb

**A JSON file you can trust with your data.**

A small database that keeps your app's data in a plain `db.json`. An update takes a few microseconds however large the file is, a crash never leaves half a file, and several processes can change it at once.

```sh
npm install rufdb-js
```

```js
import { JSONFile, RufDB } from 'rufdb-js'

// Load db.json, or start from the default if there is none yet.
const db = new RufDB(new JSONFile('db.json'), { posts: [] })
await db.read()

// Change the data. Only what changed is written, in one step that no other
// process can come in between.
await db.update(({ posts }) => posts.push({ title: 'Hello', views: 0 }))

// The data is an ordinary object.
const popular = db.data.posts.filter(post => post.views > 100)
```

## API in short

| | |
|---|---|
| [`new RufDB(adapter, defaultData)`](https://satvikmaker.github.io/rufdb/docs/reference/javascript/#rufdb) | A database. `RufDBSync` is the same without promises |
| [`db.read()`](https://satvikmaker.github.io/rufdb/docs/reference/javascript/#dbread) | Load what is stored |
| [`db.data`](https://satvikmaker.github.io/rufdb/docs/reference/javascript/#dbdata) | The data, to look things up in |
| [`db.update(fn)`](https://satvikmaker.github.io/rufdb/docs/reference/javascript/#dbupdatefn) | Change the data, and store the change |
| [`db.transaction(fn)`](https://satvikmaker.github.io/rufdb/docs/reference/javascript/#dbtransactionfn) | The same, and get a result back |
| [`db.write()`](https://satvikmaker.github.io/rufdb/docs/reference/javascript/#dbwrite) | Store all of `db.data` |
| [`db.close()`](https://satvikmaker.github.io/rufdb/docs/reference/javascript/#dbclose) | Put everything into `db.json` now |
| [`new JSONFile(path, { durable })`](https://satvikmaker.github.io/rufdb/docs/reference/javascript/#jsonfile) | Keep the data in a JSON file |
| [`DataFile`, `TextFile`, `Memory`](https://satvikmaker.github.io/rufdb/docs/reference/javascript/#adapters) | Or somewhere else |

The [reference](https://satvikmaker.github.io/rufdb/docs/reference/javascript/) has every function, with its parameters, errors and examples, and the [recipes](https://satvikmaker.github.io/rufdb/docs/guides/recipes/) have complete programs.

## Coming from lowdb

```diff
- import { JSONFilePreset } from 'lowdb/node'
+ import { JSONFilePreset } from 'rufdb-js/node'
```

`Low`, `LowSync` and the presets work like lowdb 7's, and pass its own tests. The [guide](https://satvikmaker.github.io/rufdb/docs/from-lowdb/) lists the few differences, and shows how to move on to `RufDB`.

## Good to know

- For Node.js 22.12 or newer, on Linux (glibc and musl), macOS and Windows, on x64 and arm64.
- TypeScript types are included, and there are no dependencies.
- The part that handles files is written in Rust. The JSON is parsed by V8, and `db.data` is a normal object.
- All of the data is in memory. For more than some tens of megabytes, or queries that need an index, use SQLite.
- While your program changes the file, there is a journal beside it, `.db.json.journal`, with changes from the last second. [What to know about it](https://satvikmaker.github.io/rufdb/docs/guides/safe-writes/#the-files-beside-yours).

[Documentation](https://satvikmaker.github.io/rufdb/docs/) · [Reference](https://satvikmaker.github.io/rufdb/docs/reference/javascript/) · [Comparison](https://satvikmaker.github.io/rufdb/docs/project/comparison/) · [Changelog](https://github.com/satvikmaker/rufdb/blob/main/CHANGELOG.md)

MIT © Satvik Jagannath and rufdb contributors
