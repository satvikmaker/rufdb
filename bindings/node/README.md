# rufdb

**A JSON file you can trust with your data.**

A small database that keeps your app's data in a plain `db.json`. Writes are atomic, several processes can change the file at once, and the API is that of lowdb 7.

```sh
npm install rufdb
```

```js
import { JSONFilePreset } from 'rufdb'

// Load db.json, or start from the default if there is none yet.
const db = await JSONFilePreset('db.json', { posts: [] })

// Change the data and write it.
await db.update(({ posts }) => posts.push({ title: 'Hello', views: 0 }))

// The data is an ordinary object.
const popular = db.data.posts.filter(post => post.views > 100)

// Read, change and write in one step that no other process can come in between.
await db.transaction(({ posts }) => posts[0].views++)
```

## Coming from lowdb

```diff
- import { JSONFilePreset } from 'lowdb/node'
+ import { JSONFilePreset } from 'rufdb/node'
```

rufdb passes lowdb 7.0.1's own tests. The [guide](https://satvikmaker.github.io/rufdb/docs/from-lowdb/) lists the few differences.

## Good to know

- For Node.js 22.12 or newer, on Linux (glibc and musl), macOS and Windows, on x64 and arm64.
- TypeScript types are included, and there are no dependencies.
- The part that handles files is written in Rust. The JSON is parsed by V8, and `db.data` is a normal object.
- All of the data is in memory, and every write writes the whole file. For more than a few megabytes, or many writes per second, use SQLite.

[Documentation](https://satvikmaker.github.io/rufdb/docs/) · [Reference](https://satvikmaker.github.io/rufdb/docs/reference/javascript/) · [Comparison](https://satvikmaker.github.io/rufdb/docs/project/comparison/) · [Changelog](https://github.com/satvikmaker/rufdb/blob/main/CHANGELOG.md)

MIT © Satvik Jagannath and rufdb contributors
