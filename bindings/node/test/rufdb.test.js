import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import fs from 'node:fs'
import path from 'node:path'
import test from 'node:test'
import { pathToFileURL } from 'node:url'

import {
  DataFile,
  DataFileSync,
  JSONFile,
  JSONFilePreset,
  JSONFileSync,
  JSONFileSyncPreset,
  Low,
  LowSync,
  Memory,
  MemorySync
} from 'rufdb-js'

import { readJSON, temporaryFile } from './helpers.js'

test('the presets open a file, and do not create one', async () => {
  const file = temporaryFile()
  const db = await JSONFilePreset(file, { posts: [] })
  const sync = JSONFileSyncPreset(file, { posts: [] })
  assert.ok(!fs.existsSync(file))

  await db.update(({ posts }) => posts.push('a'))
  assert.equal(fs.readFileSync(file, 'utf8'), '{\n  "posts": [\n    "a"\n  ]\n}')
  sync.read()
  assert.deepEqual(sync.data, { posts: ['a'] })
})

test('the presets keep data in memory when NODE_ENV is test', async t => {
  const before = process.env.NODE_ENV
  process.env.NODE_ENV = 'test'
  t.after(() => {
    if (before === undefined) delete process.env.NODE_ENV
    else process.env.NODE_ENV = before
  })

  const file = temporaryFile()
  await (await JSONFilePreset(file, {})).write()
  JSONFileSyncPreset(file, {}).write()
  assert.ok(!fs.existsSync(file))
})

test('falsy data is stored like any other', async () => {
  for (const value of [0, '', false]) {
    const [file, sync] = [temporaryFile(), temporaryFile()]
    await new Low(new JSONFile(file), value).write()
    new LowSync(new JSONFileSync(sync), value).write()
    assert.equal((await JSONFilePreset(file, 'default')).data, value)
    assert.equal(JSONFileSyncPreset(sync, 'default').data, value)
  }
})

test('update waits for an async function', async () => {
  const file = temporaryFile()
  const db = await JSONFilePreset(file, { n: 0 })
  await db.update(async data => {
    await new Promise(resolve => setTimeout(resolve, 5))
    data.n = 1
  })
  assert.deepEqual(readJSON(file), { n: 1 })
})

test('paths can be file URLs', async () => {
  const file = temporaryFile()
  await (await JSONFilePreset(pathToFileURL(file), 1)).write()
  assert.equal(readJSON(file), 1)
})

test('missing directories are created', async () => {
  const file = path.join(temporaryFile(), 'a', 'b.json')
  await (await JSONFilePreset(file, 1)).write()
  assert.equal(readJSON(file), 1)
})

test('durable files read and write like any other', async () => {
  const file = temporaryFile()
  await (await JSONFilePreset(file, 1, { durable: true })).write()
  JSONFileSyncPreset(file, 0, { durable: true }).update(() => {})
  assert.equal(readJSON(file), 1)
})

const canReadEverything = process.platform === 'win32' || process.getuid() === 0
test('durable is passed on', { skip: canReadEverything }, async t => {
  const file = temporaryFile()
  const directory = path.dirname(file)
  t.after(() => fs.chmodSync(directory, 0o700))
  // Only a durable write opens the directory, to flush it.
  fs.chmodSync(directory, 0o300)
  const options = { durable: true }
  await new JSONFile(file).write(1)
  new JSONFileSync(file).write(1)
  await assert.rejects(new JSONFile(file, options).write(2), { code: 'EACCES', path: directory })
  assert.throws(() => new JSONFileSync(file, options).write(2), { code: 'EACCES', path: directory })
})

test('data files take any format', async () => {
  const lines = { parse: text => text.split('\n'), stringify: items => items.join('\n') }
  const file = temporaryFile()
  await new DataFile(file, lines).write(['a', 'b'])
  assert.equal(fs.readFileSync(file, 'utf8'), 'a\nb')
  assert.deepEqual(new DataFileSync(file, lines).read(), ['a', 'b'])
})

test('memory keeps copies', async () => {
  const data = { tags: ['a'] }
  const [memory, sync] = [new Memory(), new MemorySync()]
  await memory.write(data)
  sync.write(data)
  data.tags.push('b')
  assert.deepEqual(await memory.read(), { tags: ['a'] })
  assert.deepEqual(sync.read(), { tags: ['a'] })
})

test('errors say what failed, and have a code', async () => {
  const directory = path.dirname(temporaryFile())
  // Windows does not say why it will not read a directory.
  const code = process.platform === 'win32' ? 'EPERM' : 'EISDIR'
  const expected = { code, path: directory }
  await assert.rejects(JSONFilePreset(directory, {}), expected)
  assert.throws(() => JSONFileSyncPreset(directory, {}), expected)

  const file = temporaryFile()
  fs.writeFileSync(file, '{"posts": [}')
  const message = new RegExp(`${path.basename(file)} is not valid JSON`)
  await assert.rejects(JSONFilePreset(file, {}), { name: 'SyntaxError', message })
  assert.throws(() => JSONFileSyncPreset(file, {}), { name: 'SyntaxError', message })
})

test('errors have the codes that fs gives them', { skip: process.platform === 'win32' }, () => {
  const loop = temporaryFile()
  fs.symlinkSync(loop, loop)
  const inAFile = path.join(import.meta.filename, 'db.json')
  for (const file of [loop, inAFile, `/${'x'.repeat(300)}`]) {
    let expected
    try {
      fs.readFileSync(file)
    } catch ({ code }) {
      expected = { code, path: file }
    }
    assert.throws(() => JSONFileSyncPreset(file, {}), expected)
  }
})

test('a path of the wrong type is refused', () => {
  for (const bad of [undefined, null, 5, { path: 'db.json' }]) {
    assert.throws(() => new JSONFileSync(bad), { name: 'TypeError', message: /path must be a string/ })
  }
})

test('data JSON cannot hold is refused, and the file kept', async () => {
  const file = temporaryFile()
  const db = await JSONFilePreset(file, { a: 1 })
  await db.write()
  const { data } = db
  db.data = undefined
  await assert.rejects(db.write(), { name: 'TypeError', message: /undefined cannot be stored/ })
  db.data = data
  db.data.self = db.data
  await assert.rejects(db.write(), { name: 'TypeError', message: /circular/ })
  assert.deepEqual(readJSON(file), { a: 1 })
})

test('a transaction starts from what is stored, and returns a value', async () => {
  const file = temporaryFile()
  const stale = await JSONFilePreset(file, { n: 0 })
  await (await JSONFilePreset(file, { n: 10 })).write()

  assert.equal(await stale.transaction(data => ++data.n), 11)
  assert.deepEqual(stale.data, { n: 11 })
  assert.equal(JSONFileSyncPreset(file, {}).transaction(data => ++data.n), 12)
  assert.deepEqual(readJSON(file), { n: 12 })
})

test('a failed transaction changes nothing', async () => {
  const fail = data => {
    data.n = 99
    throw new Error('no')
  }
  for (const db of [
    new Low(new JSONFile(temporaryFile()), { n: 1 }),
    new Low(new Memory(), { n: 1 }),
    new LowSync(new MemorySync(), { n: 1 })
  ]) {
    for (const stored of [false, true]) {
      if (stored) await db.write()
      await assert.rejects(async () => db.transaction(fail), /no/)
      assert.deepEqual(db.data, { n: 1 })
    }
    await db.read()
    assert.deepEqual(db.data, { n: 1 })
    // And it let go of the lock.
    assert.equal(await db.transaction(data => ++data.n), 2)
  }
})

test('a sync transaction refuses an async function, and stores nothing', () => {
  const file = temporaryFile()
  const db = JSONFileSyncPreset(file, { n: 1 })
  db.write()
  assert.throws(() => db.transaction(async data => void data.n++), { name: 'TypeError', message: /async/ })
  assert.deepEqual(readJSON(file), { n: 1 })
  assert.equal(db.transaction(data => ++data.n), 2)
})

test('transactions in one process take turns', async () => {
  const file = temporaryFile()
  const one = await JSONFilePreset(file, { n: 0 })
  const two = await JSONFilePreset(file, { n: 0 })
  const increment = async data => {
    const { n } = data
    await new Promise(setImmediate)
    data.n = n + 1
  }
  await Promise.all(Array.from({ length: 40 }, (_, i) => (i % 2 ? one : two).transaction(increment)))
  assert.deepEqual(readJSON(file), { n: 40 })
})

test('transactions in memory take turns, as they do in a file', async () => {
  const db = new Low(new Memory(), { n: 0 })
  const add = data => new Promise(resolve => setImmediate(() => resolve(++data.n)))
  const failing = db.transaction(() => Promise.reject(new Error('no'))).catch(e => e.message)
  const results = await Promise.all(Array.from({ length: 10 }, () => db.transaction(add)))
  assert.deepEqual(results, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10])
  assert.deepEqual(db.data, { n: 10 })
  assert.equal(await failing, 'no')
})

test('transactions in several processes take turns', async () => {
  const file = temporaryFile()
  const script = `
    import { JSONFileSyncPreset } from ${JSON.stringify(import.meta.resolve('rufdb-js'))}
    const db = JSONFileSyncPreset(${JSON.stringify(file)}, { n: 0 })
    for (let i = 0; i < 25; i++) db.transaction(data => data.n++)
  `
  const workers = Array.from({ length: 4 }, () =>
    spawn(process.execPath, ['--input-type=module', '-e', script], { stdio: 'inherit' })
  )
  const codes = await Promise.all(workers.map(async worker => (await once(worker, 'exit'))[0]))
  assert.deepEqual(codes, [0, 0, 0, 0])
  assert.deepEqual(readJSON(file), { n: 100 })
})
