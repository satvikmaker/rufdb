# rufdb vs lowdb: Behavioral Differences

rufdb is a faithful Rust port of [lowdb](https://github.com/typicode/lowdb). This
document records where rufdb deliberately behaves differently from lowdb.
The first three are places where rufdb fixes a JavaScript-truthiness quirk;
the rest are design choices Rust forced or made worthwhile.

## 1. `read()` uses `Option`, not JavaScript truthiness

**lowdb:**
```typescript
async read(): Promise<void> {
    const data = await this.adapter.read()
    if (data) this.data = data   // ← truthiness check
}
```
If the adapter returns a falsy value (`0`, `""`, `false`), the data is
silently discarded and `this.data` retains its previous value. This is a
JavaScript truthiness quirk: only "nothing was stored" should be discarded,
but `0`, `""` and `false` are falsy too and get caught by the same check.

rufdb draws that line at the type level instead of at the value. "Nothing
stored" is `None`, which an adapter returns when the file does not exist; every
value that *was* stored comes back as `Some`. Note the consequence: a file whose
contents are the literal JSON `null` holds stored data, so reading it into a
`serde_json::Value` database yields `Value::Null` rather than keeping the
default. Deserializing into an `Option<T>` field gives `None`, as usual.

**rufdb:**
```rust
pub async fn read(&mut self) -> Result<(), RufDbError> {
    let data = self.adapter.read().await?;
    if let Some(d) = data {
        self.data = d;       // ← only None is discarded
    }
    Ok(())
}
```
rufdb uses `Option<T>` — only `None` is discarded. All valid values
(including `0`, empty strings, and `false`) are preserved correctly.

**Impact:** If your lowdb database stored a top-level falsy value (rare
in practice since most databases are objects/arrays), lowdb would silently
fail to load it. rufdb handles all types correctly.

---

## 2. `write()` always writes

**lowdb:**
```typescript
async write(): Promise<void> {
    if (this.data) await this.adapter.write(this.data)  // ← truthiness check
}
```
If `this.data` is falsy (`0`, `""`, `false`), the write is silently
skipped. This is almost never intentional.

**rufdb:**
```rust
pub async fn write(&self) -> Result<(), RufDbError> {
    self.adapter.write(&self.data).await  // ← always writes
}
```
rufdb unconditionally writes `self.data` to the adapter.

**Impact:** If you set `db.data = 0` (or any falsy value) in lowdb and
call `write()`, nothing happens. In rufdb, the value is persisted as
expected.

---

## 3. `MemorySync.read()` is consistent with `Memory.read()`

**lowdb:**
```typescript
// Memory (async) — correct
read(): Promise<T | null> {
    return Promise.resolve(this.#data)   // ← returns #data directly
}

// MemorySync — inconsistent
read(): T | null {
    return this.#data || null             // ← || converts falsy to null
}
```
lowdb's `MemorySync.read()` uses `||` which converts any falsy stored
value to `null`. The async `Memory.read()` does not have this bug.

**rufdb:**
```rust
// Both Memory and MemorySync use the same correct logic:
fn read(&self) -> Result<Option<T>, RufDbError> {
    let guard = self.data.read().map_err(|_| RufDbError::Lock)?;
    Ok(guard.clone())   // ← returns the stored value directly
}
```
Both async and sync memory adapters behave identically — they return the
stored value without any truthiness coercion.

---

## Summary

### Where rufdb fixes a lowdb bug

| Behavior | lowdb | rufdb | Who's correct? |
|---|---|---|---|
| `read()` with falsy data | Discards it | Preserves it | rufdb |
| `write()` with falsy data | Silently skips | Always writes | rufdb |
| `MemorySync.read()` with falsy data | Returns `null` | Returns stored value | rufdb |

### Other deliberate divergences

| Area | lowdb | rufdb | Why |
|---|---|---|---|
| Test-mode switch | `NODE_ENV === 'test'`, inside the preset | `RUFDB_TEST_MODE=1`, in separate `*_preset_auto` functions | A Rust fn cannot return two adapter types without boxing, so the branch is its own entry point |
| Browser presets | Read the global `localStorage` | Take a `StorageBackend` you supply | Keeps the crate free of wasm dependencies and testable off-target |
| `LocalStorage` vs `SessionStorage` | Different global objects | Both build a `WebStorage`; the distinction lives in your backend | There is no global to pick between |
| Atomic writes | `steno` write coalescer | Same coalescer, plus a per-write staging file and permission inheritance | Two writers on one path must not share a staging file; see `tests/durability_tests.rs` |
| Errors | JS exceptions | `RufDbError`, carrying the operation, the path, and the `io::ErrorKind` | "No such file or directory" without the path is not actionable |
| Missing parent directories | `writeFile` throws `ENOENT` | Created on write via `create_dir_all` | `json_file_preset("data/db.json", ..)` should work on a fresh checkout without a manual `mkdir` |
| Nesting depth | Reads any depth — V8's JSON parser is iterative. The stack bound is on the *write* side: `JSON.stringify` throws `RangeError` past roughly 10k | Refused past 120 levels, on read *and* write | `serde_json` parses recursively, so an over-deep document aborts the process — uncatchable, and through the FFI or either binding it takes the host runtime down. 120 is sized for the smallest stack a caller might have (musl gives a thread 128 KiB); see `adapters::MAX_DEPTH` |
| Object key order | Integer-like keys first in ascending numeric order, then string keys in insertion order — V8's object ordering, so `{"10":_, "2":_, "zebra":_}` serializes as `2, 10, zebra` | Sorted by UTF-8 byte order, so the same object gives `10, 2, zebra` | `serde_json`'s `preserve_order` is contagious — it swaps `Map` for an `IndexMap` across the whole dependency graph, imposing it on every downstream crate — and it silently redefines `Map::remove` as a *swap*-remove, which would scramble the surviving keys on every merge-patch deletion. Sorted-but-stable beats unpredictable |
| Invalid UTF-8 in the file | Node decodes lossily, so `{"s":"\xff\xfe"}` parses and yields U+FFFD characters | Hard error (`InvalidData`) | Silently substituting replacement characters corrupts the document in place, and the next write persists the corruption |
| `Memory` adapter storage | Stores the *reference*: `write(obj)` then mutating `obj` changes what `read()` returns | Clones on write and on read | A test double that aliases the caller's data hides exactly the bugs it is there to catch |
| New database permissions | Created at the umask default (typically `0644`) | Created `0600` | Consistent with rufdb already preserving a restrictive mode where lowdb widens it; a database's default should be private |
| Rename retries | `steno` retries the rename up to 10 times, 100 ms apart, for Windows (transient `EPERM`/`EBUSY` under AV scanners and open handles) | Single attempt | Not yet ported. On Windows this is a real gap — see the note below |
| Bindings' `update()` | `update(fn)` — a mutation callback | `update(patch)` — an RFC 7396 merge patch | See the caveat below |

### Beyond lowdb

rufdb also ships things lowdb has no counterpart for, so there is nothing to
compare them against: a CLI (`rufdb db.json get posts`), a C FFI layer for
embedding in other runtimes, `read_db`/`write_db` one-shot helpers in both
bindings, and a public `json_merge_patch`.

### Known gap: rename retries on Windows

`steno` wraps its rename in a retry loop because Windows fails it transiently
when a virus scanner or another handle holds the target. rufdb renames once, and
`bindings/node/package.json` lists `x86_64-pc-windows-msvc` among its targets —
so a Windows write can fail where lowdb's would have succeeded on the second
attempt. Not yet fixed; it needs a Windows host to verify against, and guessing
at a retry policy without being able to reproduce the failure would be worse
than recording the gap.

### Caveat: the bindings are not yet at lowdb parity

The Rust API matches lowdb item for item. The Node and Python bindings do not
yet, and a lowdb user will notice:

- `db.data` is not exposed. `getData()` returns a **copy**, so
  `db.getData().posts.push(x)` mutates that copy and is silently lost. Use
  `getData()` -> mutate -> `setData()` -> `write()`.
- `update()` takes a merge patch, not a callback. RFC 7396 replaces arrays
  wholesale, so it cannot append to a collection.
- There is no preset, no in-memory adapter, and no way to choose an adapter;
  the JSON-file adapter is hardcoded.

The three truthiness fixes only affect databases whose top-level `data` is a
JavaScript-falsy value; for an object or array they never come into play. The
divergences in the table above are a separate matter — several of them (key
order, file permissions, error types, the depth cap) apply to every database,
whatever shape its data has.
