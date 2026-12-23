// `RufDB` and `RufDBSync` on a JSON file: only what changed is written.

import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import fs from 'node:fs'
import path from 'node:path'
import test from 'node:test'
import { setTimeout as sleep } from 'node:timers/promises'

import lodash from 'lodash'
import { JSONFile, JSONFileSync, Low, Memory, RufDB, RufDBSync } from 'rufdb'

import { readJSON, temporaryFile } from './helpers.js'

const open = (file, data = {}, options) => new RufDB(new JSONFile(file, options), data)
const openSync = (file, data = {}, options) => new RufDBSync(new JSONFileSync(file, options), data)

/** What anybody who opens the file gets. */
const stored = file => new JSONFileSync(file).read()
const journalOf = file => path.join(path.dirname(file), `.${path.basename(file)}.journal`)
const lockOf = file => path.join(path.dirname(file), `.${path.basename(file)}.lock`)

const run = (script, options) =>
  spawn(process.execPath, ['--input-type=module', '-e', script], { stdio: 'inherit', ...options })
const rufdb = JSON.stringify(import.meta.resolve('rufdb'))

/** The same small random numbers every time. */
function randomNumbers(seed) {
  let state = seed
  return below => {
    state = (Math.imul(state, 1103515245) + 12345) >>> 0
    return (state >>> 8) % below
  }
}

test('an update is stored, and shows in data', async () => {
  const file = temporaryFile()
  const db = open(file, { posts: [] })
  await db.update(({ posts }) => posts.push({ title: 'a', tags: [] }))
  assert.deepEqual(readJSON(file), { posts: [{ title: 'a', tags: [] }] })
  assert.equal(await db.transaction(({ posts }) => posts[0].tags.push('x', 'y')), 2)
  assert.deepEqual(db.data, { posts: [{ title: 'a', tags: ['x', 'y'] }] })
  assert.deepEqual(stored(file), db.data)

  const sync = openSync(file)
  assert.equal(sync.transaction(data => (data.posts[0].title = 'b')), 'b')
  sync.update(data => delete data.posts[0].tags)
  assert.deepEqual(sync.data, { posts: [{ title: 'b' }] })
  await db.read()
  assert.deepEqual(db.data, sync.data)
  sync.close()
  await db.close()
  assert.equal(fs.readFileSync(file, 'utf8'), JSON.stringify(db.data, null, 2))
})

test('close leaves only the JSON file, and it can be used again', async () => {
  const file = temporaryFile()
  const db = open(file, { n: 0 })
  for (let i = 0; i < 2; i++) {
    await db.update(data => data.n++)
    await db.update(data => data.n++)
    assert.ok(fs.existsSync(journalOf(file)))
    await db.close()
    assert.deepEqual(readJSON(file), { n: 2 * i + 2 })
    if (process.platform !== 'win32') assert.ok(!fs.existsSync(journalOf(file)) && !fs.existsSync(lockOf(file)))
  }
  await db.close()

  const sync = openSync(file)
  sync.update(data => data.n++)
  sync[Symbol.dispose]()
  assert.deepEqual(readJSON(file), { n: 5 })
  await db.update(data => data.n++)
  await db[Symbol.asyncDispose]()
  assert.deepEqual(readJSON(file), { n: 6 })
})

test('the file follows by itself', async () => {
  const file = temporaryFile()
  const db = openSync(file, { n: 0 })
  db.update(data => data.n++)
  db.update(data => data.n++)
  assert.deepEqual(readJSON(file), { n: 1 })
  for (let i = 0; i < 100 && readJSON(file).n !== 2; i++) await sleep(50)
  assert.deepEqual(readJSON(file), { n: 2 })
  db.close()
})

/** Something random to do with an array and an object. */
function change(data, random, fresh) {
  // An update copies what it is given, so do not use anything twice here.
  const value = fresh()
  const { list, map } = data
  const at = random(list.length + 1)
  const key = ['a/b', 'm~n', '~1', '', 'é"\\', '7', 'constructor'][random(7)]
  switch (random(24)) {
    case 0: return list.push(value, 1)
    case 1: return list.pop()
    case 2: return list.shift()
    case 3: return list.unshift(value)
    case 4: return list.splice(at, random(3), value, 'x')
    case 5: return list.splice(-random(4))
    case 6: return void (list[at] = value)
    case 7: return void (list.length = at)
    case 8: return void list.sort((a, b) => JSON.stringify(a).length - JSON.stringify(b).length)
    case 9: return void list.reverse()
    case 10: return list.filter((item, i) => i % 2 === 0 && typeof item === 'object').length
    case 11: return list.find(item => item?.n > 2)?.n
    case 12: return list.map(item => typeof item)
    case 13: return void list.forEach(item => { if (item?.deep) item.deep.count = (item.deep.count ?? 0) + 1 })
    case 14: return void (map[key] = value)
    case 15: return delete map[key]
    case 16: return Object.keys(map)
    case 17: return void Object.assign(map, { [key]: value })
    case 18: return key in map
    case 19: { for (const item of list) if (Array.isArray(item)) item.push(value); return }
    case 20: { const found = list.findIndex(item => item?.deep); if (found >= 0) list[found].deep.list.unshift(at); return found }
    case 21: return JSON.stringify(map[key])
    case 22: return void (data.other = JSON.parse(JSON.stringify({ ...map, copied: list.slice(0, 2) })))
    case 23: return list.some(item => item?.n === 3) || list.every(item => item !== 'x') || list.includes(1)
  }
}

test('random changes do what they do to plain data', async () => {
  for (let seed = 1; seed <= 40; seed++) {
    const file = temporaryFile()
    const start = { list: [], map: {}, kept: [1.5, null] }
    const [db, other] = [openSync(file, start), openSync(file, start)]
    let expected = structuredClone(start)
    for (let step = 0; step < 60; step++) {
      const count = 1 + (step % 4)
      const fresh = () => [step, 'text', { n: step % 5, deep: { list: [] } }, [step], null, true][step % 6]
      const steps = seed * 1000 + step
      const all = (data, results = []) => {
        const random = randomNumbers(steps)
        for (let i = 0; i < count; i++) results.push(JSON.stringify(change(data, random, fresh)))
        return results
      }

      // One that fails changes nothing.
      if (step % 5 === 0) {
        assert.throws(() => db.update(data => { all(data); throw new Error('no') }), /no/)
      }
      const plain = structuredClone(expected)
      const results = all(plain)
      const who = step % 7 === 0 ? other : db
      assert.deepEqual(who.transaction(data => all(data)), results, `seed ${seed}, step ${step}`)
      expected = JSON.parse(JSON.stringify(plain))
      // With the order of the keys.
      assert.equal(JSON.stringify(who.data), JSON.stringify(expected), `seed ${seed}, step ${step}`)
      if (step % 9 === 0) assert.equal(JSON.stringify(stored(file)), JSON.stringify(expected))
    }
    other.close()
    db.close()
    assert.equal(JSON.stringify(readJSON(file)), JSON.stringify(expected))
  }
})

test('changes made to data itself are not stored by an update', () => {
  const file = temporaryFile()
  const db = openSync(file, { list: [{ n: 1 }], n: 0 })
  db.update(() => {})
  db.data.list.length = 0
  db.data.n = 'mine'
  db.update(data => (data.list[0].n = 2))
  assert.deepEqual(stored(file), { list: [{ n: 2 }], n: 0 })
  assert.deepEqual(db.data, { list: [{ n: 2 }], n: 0 }, 'what does not fit is not kept')

  db.data = { list: [], n: 5 }
  db.update(data => data.n++)
  assert.deepEqual(db.data, { list: [{ n: 2 }], n: 1 })

  db.data = { list: [], n: 5 }
  db.write()
  assert.deepEqual(readJSON(file), { list: [], n: 5 })
  db.update(data => data.n++)
  assert.deepEqual(db.data, { list: [], n: 6 })
  db.close()
})

test('objects given to an update are copied', () => {
  const file = temporaryFile()
  const db = openSync(file, { a: {}, b: [] })
  const item = { at: new Date(0), skip: undefined, list: [NaN, undefined] }
  db.update(data => {
    data.a.item = item
    data.b.push(item, data.a.item)
    data.b[1].list.push('second')
    item.late = true
    assert.equal(data.a.item.at, '1970-01-01T00:00:00.000Z')
  })
  const copy = { at: '1970-01-01T00:00:00.000Z', list: [null, null] }
  assert.deepEqual(db.data, { a: { item: copy }, b: [copy, { ...copy, list: [null, null, 'second'] }] })
  assert.deepEqual(stored(file), db.data)
  db.close()
})

test('what cannot be stored is refused, and nothing is changed', () => {
  const file = temporaryFile()
  const db = openSync(file, { list: [1, 2], map: { x: { y: 1 } } })
  db.update(() => {})
  const circular = {}
  circular.self = circular
  const cases = [
    [data => (data.map.c = circular), /circular/],
    [data => (data.list[5] = 1), /past the end/],
    [data => (data.list.length = 9), /longer/],
    [data => delete data.list[0], /splice/],
    [data => (data.list.name = 1), /JSON can hold/],
    [data => (data[Symbol('s')] = 1), /JSON can hold/],
    [data => Object.defineProperty(data, 'x', { get: () => 1 }), /JSON can hold/],
    [data => Object.setPrototypeOf(data.map, null), /JSON can hold/],
    [data => Object.freeze(data.map), /JSON can hold/],
    [data => (data.map.n = 1n), /BigInt/]
  ]
  for (const [fn, message] of cases) {
    const all = data => {
      data.list.push(3)
      data.map.x.y = 2
      fn(data)
    }
    assert.throws(() => db.update(all), { name: 'TypeError', message }, String(fn))
  }

  // It would be lost without a word.
  const removed = data => {
    const { x } = data.map
    delete data.map.x
    x.y = 5
  }
  assert.throws(() => db.update(removed), /removed or replaced/)
  let leaked
  db.update(data => (leaked = data.map.x))
  assert.throws(() => (leaked.y = 5), /the update is over/)

  assert.deepEqual(stored(file), { list: [1, 2], map: { x: { y: 1 } } })
  assert.deepEqual(db.data, stored(file))
  db.close()
})

test('names and text that need care', () => {
  const file = temporaryFile()
  fs.writeFileSync(file, '{"__proto__": {"a": 1}, "n": 1.0, "twice": 1, "twice": 2}')
  const db = openSync(file)
  db.update(data => {
    data.half = '\ud800'
    data['line\nbreak\u2028'] = '\n'
  })
  assert.throws(() => db.update(data => (data.__proto__ = { b: 1 })), /JSON can hold/)
  assert.equal({}.a, undefined)
  // Not a name that UTF-8 can hold, so the whole file is written.
  db.update(data => (data['\udfff'] = 1))
  db.update(data => {
    for (let i = 0; i < 200; i++) data = data.d = {}
  })
  db.update(data => {
    while (data.d) data = data.d
    data.end = true
  })
  let deep = db.data
  while (deep.d) deep = deep.d
  assert.deepEqual(deep, { end: true })
  assert.ok(Object.hasOwn(db.data, '__proto__'))
  assert.equal(JSON.stringify(stored(file)), JSON.stringify(db.data))
  db.close()
  assert.equal(JSON.stringify(readJSON(file)), JSON.stringify(db.data))
})

test('data does not have to be an object', async () => {
  for (const [start, fn, end] of [
    [[3, 1, 2], list => void list.sort(), [1, 2, 3]],
    [[], list => void list.push(1), [1]],
    ['text', () => {}, 'text'],
    [0, () => {}, 0]
  ]) {
    const file = temporaryFile()
    const db = open(file, start)
    await db.update(() => {})
    await db.update(fn)
    assert.deepEqual(db.data, end)
    assert.deepEqual(stored(file), end)
    await db.close()
  }

  // As in every adapter, it means that nothing is stored.
  const file = temporaryFile()
  fs.writeFileSync(file, 'null')
  const db = open(file, { n: 0 })
  await db.read()
  await db.update(data => data.n++)
  assert.deepEqual(readJSON(file), { n: 1 })
})

test('an update that changes nothing writes nothing', () => {
  const file = temporaryFile()
  const db = openSync(file, { n: 1, list: [{}] })
  db.update(() => {})
  assert.deepEqual(readJSON(file), { n: 1, list: [{}] }, 'but the first one creates the file')
  db.update(data => {
    data.n = 1
    data.list[0] = data.list[0]
    delete data.none
    data.none = undefined
  })
  assert.ok(!fs.existsSync(journalOf(file)))
})

test('updates of one database take turns', async () => {
  const file = temporaryFile()
  const [one, two] = [open(file, { n: 0 }), open(file, { n: 0 })]
  const increment = async data => {
    const { n } = data
    await new Promise(setImmediate)
    data.n = n + 1
  }
  const failing = one.update(() => Promise.reject(new Error('no'))).catch(error => error.message)
  await Promise.all(Array.from({ length: 60 }, (_, i) => (i % 3 ? one : two).update(increment)))
  assert.equal(await failing, 'no')
  assert.deepEqual(stored(file), { n: 60 })
  await Promise.all([one.update(increment), one.write(), one.update(increment), one.read(), one.close()])
  assert.deepEqual(one.data, { n: 62 })
  await two.close()
  assert.deepEqual(readJSON(file), { n: 62 })
})

test('an update cannot be made inside another one of the same database', () => {
  const file = temporaryFile()
  const db = openSync(file, { n: 0 })
  assert.throws(() => db.update(() => db.update(() => {})), /inside an update/)
  assert.throws(() => db.update(() => db.write()), /inside an update/)
  db.update(data => data.n++)
  assert.deepEqual(db.data, { n: 1 })
  assert.throws(() => db.update(async data => void data.n++), { name: 'TypeError', message: /async/ })
  assert.deepEqual(stored(file), { n: 1 })
  assert.deepEqual(db.data, { n: 1 })
  db.close()
})

test('durable updates, one by one and together', async () => {
  const file = temporaryFile()
  const db = open(file, { list: [] }, { durable: true })
  await db.update(data => data.list.push(-1))
  await Promise.all(Array.from({ length: 50 }, (_, i) => db.update(data => data.list.push(i))))
  assert.equal(stored(file).list.length, 51)
  const sync = openSync(file, {}, { durable: true })
  sync.update(data => (data.list.length = 1))
  sync.close()
  await db.close()
  assert.deepEqual(readJSON(file), { list: [-1] })
})

test('whole files and changes mix', async () => {
  const file = temporaryFile()
  const [db, low] = [open(file, { n: 0 }), new Low(new JSONFile(file), { n: 0 })]
  for (let i = 0; i < 3; i++) {
    await db.update(data => data.n++)
    await low.read()
    await low.update(data => (data.n += 10))
    assert.deepEqual(readJSON(file), { n: 11 * (i + 1) })
    assert.equal(await low.transaction(data => (data.n -= 0)), 11 * (i + 1))
  }
  await db.update(data => data.n++)
  assert.equal(db.data.n, 34)
  await db.close()

  // An editor.
  fs.writeFileSync(file, '{"n": 100}')
  await db.update(data => data.n++)
  assert.deepEqual(db.data, { n: 101 })
  fs.rmSync(file)
  await db.update(data => data.n++)
  assert.deepEqual(db.data, { n: 102 })
  await db.close()
  assert.deepEqual(readJSON(file), { n: 102 })
})

test('only our own JSON files get a journal', async () => {
  class Encrypted extends JSONFile {
    async read() {
      const data = await super.read()
      return data && JSON.parse(atob(data))
    }

    write(data) {
      return super.write(btoa(JSON.stringify(data)))
    }
  }
  const file = temporaryFile()
  const spied = new JSONFile(temporaryFile())
  const { write } = spied
  let writes = 0
  spied.write = data => (writes++, write.call(spied, data))
  const custom = { read: async () => null, write: async data => (custom.data = data) }
  for (const adapter of [new Encrypted(file), spied, new Memory(), custom]) {
    const db = new RufDB(adapter, { n: 0 })
    await db.update(data => data.n++)
    assert.equal(await db.transaction(data => data.n), 1)
    await assert.rejects(db.update(data => { data.n = 9; throw new Error('no') }), /no/)
    assert.equal(db.data.n, 1)
    await db.close()
  }
  assert.equal(writes, 2)
  assert.equal(readJSON(file), btoa('{"n":1}'))

  // The adapter can be another one later.
  const [first, second] = [temporaryFile(), temporaryFile()]
  const db = open(first, { n: 0 })
  await db.update(data => data.n++)
  await db.close()
  db.adapter = new JSONFile(second)
  await db.update(data => data.n++)
  await db.close()
  assert.deepEqual([readJSON(first), readJSON(second)], [{ n: 1 }, { n: 2 }])
})

test('errors leave the database as it was', { skip: process.platform === 'win32' || process.getuid() === 0 }, async t => {
  const file = temporaryFile()
  const directory = path.join(file, 'a')
  const inside = path.join(directory, 'db.json')
  const db = open(inside, { n: 0 })
  await db.update(data => data.n++)
  await db.close()
  t.after(() => fs.chmodSync(directory, 0o700))
  fs.chmodSync(directory, 0o500)
  await assert.rejects(db.update(data => data.n++), { code: 'EACCES' })
  assert.deepEqual(db.data, { n: 1 })
  fs.chmodSync(directory, 0o700)
  await db.update(data => data.n++)
  assert.deepEqual(db.data, { n: 2 })
  await db.close()

  fs.writeFileSync(inside, '{"n": ')
  await assert.rejects(db.update(() => {}), { name: 'SyntaxError', message: /db\.json is not valid JSON/ })
  await assert.rejects(db.update(() => {}), { name: 'SyntaxError' }, 'and not only the first time')
  fs.writeFileSync(inside, '{"n": 7}')
  await db.update(data => data.n++)
  assert.deepEqual(db.data, { n: 8 })
  await db.close()
})

test('the file is up to date when the program ends', async () => {
  for (const end of ['', 'await new Promise(resolve => setTimeout(resolve, 2500))', 'process.exit(0)', "throw new Error('expected, ignore')"]) {
    const file = temporaryFile()
    const script = `
      import { JSONFile, RufDB } from ${rufdb}
      const db = new RufDB(new JSONFile(${JSON.stringify(file)}), { n: 0 })
      for (let i = 0; i < 5; i++) await db.update(data => data.n++)
      ${end}
    `
    await once(run(script, { stdio: 'ignore' }), 'exit')
    assert.deepEqual(readJSON(file), { n: 5 })
    if (process.platform !== 'win32') assert.ok(!fs.existsSync(journalOf(file)) && !fs.existsSync(lockOf(file)))
  }
})

test('several processes do not lose each other’s updates, even if killed', async () => {
  const file = temporaryFile()
  const script = kind => `
    import { ${kind}, JSONFile, JSONFileSync } from ${rufdb}
    const adapter = new JSONFile${kind === 'RufDB' ? '' : 'Sync'}(${JSON.stringify(file)})
    const db = new ${kind}(adapter, { n: 0, by: {} })
    for (let i = 0; i < 2000; i++) {
      await db.update(data => {
        data.n++
        data.by[process.pid] = (data.by[process.pid] ?? 0) + 1
      })
    }
  `
  const workers = ['RufDB', 'RufDBSync', 'RufDB', 'RufDBSync'].map(kind => run(script(kind)))
  const killed = run(script('RufDBSync').replace('2000', '1e9'))
  const exits = workers.map(async worker => (await once(worker, 'exit'))[0])
  const isKilled = once(killed, 'exit')
  await Promise.race(exits)
  killed.kill('SIGKILL')
  await isKilled
  assert.deepEqual(await Promise.all(exits), [0, 0, 0, 0])

  const { n, by } = stored(file)
  for (const { pid } of workers) assert.equal(by[pid], 2000)
  assert.equal(n, 8000 + (by[killed.pid] ?? 0))
})

test('a polluted prototype does not get into the data', async t => {
  const db = open(temporaryFile(t), { a: { b: 1 } })
  await db.write()
  Object.prototype.polluted = { yes: true }
  try {
    await db.read()
    await db.update(data => {
      data.c = { d: [1] }
    })
    assert.deepEqual(Object.keys(db.data), ['a', 'c'])
    assert.deepEqual(Object.keys(db.data.a), ['b'])
    await db.write()
  } finally {
    delete Object.prototype.polluted
  }
  assert.deepEqual(db.data, { a: { b: 1 }, c: { d: [1] } })
})

test('an array is only ever as long as it says', () => {
  const file = temporaryFile()
  const db = openSync(file, { list: [1, 2, 3], other: [1, 2, 3] })
  for (const length of [-1, 1.5, NaN, 'many', 2 ** 32]) {
    assert.throws(() => db.update(({ list }) => (list.length = length)), RangeError)
  }
  assert.throws(() => db.update(({ list }) => (list.length = 4)), /cannot be made longer/)
  db.update(({ list }) => (list.length = '1'))
  assert.deepEqual(db.data, { list: [1], other: [1, 2, 3] })
  assert.deepEqual(stored(file), db.data)
})

test('data can be read while it is changed', async () => {
  const file = temporaryFile()
  const change = data => {
    data.n++
    data.list.push({ n: 1 })
    data.list.reverse()
    data.list[0].n = 5
    delete data.old
    data.new = [1]
  }
  const before = { n: 0, list: [{ n: 0 }], old: {} }
  const after = { n: 1, list: [{ n: 5 }, { n: 0 }], new: [1] }
  const db = openSync(file, before)
  db.write()
  const read = data => {
    change(data)
    assert.deepEqual(db.data, before)
    // The drafts are still of the same data.
    assert.deepEqual(data.list.pop(), { n: 0 })
    data.list.push({ n: 0 })
  }
  assert.throws(() =>
    db.update(data => {
      read(data)
      throw new Error('stop')
    })
  )
  assert.deepEqual(db.data, before)
  // Nothing has been looked at in this one before.
  const other = open(file)
  await other.update(async data => {
    change(data)
    await sleep(1)
    assert.deepEqual(other.data, before)
  })
  assert.deepEqual(other.data, after)
  assert.deepEqual(stored(file), after)
})

test('the adapter can be replaced at any moment', async () => {
  const [first, second] = [temporaryFile(), temporaryFile()]
  const db = open(first, { n: 0 }, { durable: true })
  const updates = [
    db.update(async data => {
      await sleep(5)
      data.n++
    })
  ]
  await sleep(1)
  db.adapter = new JSONFile(second, { durable: true })
  updates.push(db.update(data => void (data.n += 10)))
  await Promise.all(updates)
  assert.deepEqual([stored(first), stored(second)], [{ n: 1 }, { n: 11 }])

  const update = db.update(async data => {
    await sleep(5)
    data.n++
  })
  await sleep(1)
  db.adapter = new Memory()
  await update
  assert.deepEqual(stored(second), { n: 12 })
  await db.update(data => data.n++)
  assert.deepEqual([db.data, stored(second)], [{ n: 13 }, { n: 12 }])

  let finish
  const written = []
  const slow = name => ({
    read: () => new Promise(resolve => (finish = () => resolve({ n: 0 }))),
    write: async data => void written.push([name, data.n])
  })
  db.adapter = slow('a')
  const last = db.update(data => data.n++)
  await sleep(1)
  db.adapter = slow('b')
  finish()
  await last
  assert.deepEqual(written, [['a', 1]])
})

test('data that is assigned during an update is what write stores', async () => {
  const file = temporaryFile()
  const db = open(file, { n: 0 })
  const update = db.update(async data => {
    await sleep(5)
    data.n++
  })
  await sleep(1)
  db.data = { n: 100 }
  const write = db.write()
  await update
  assert.deepEqual(stored(file), { n: 1 })
  await write
  assert.deepEqual([db.data, stored(file)], [{ n: 100 }, { n: 100 }])

  // Without that, the next update starts from what is stored.
  db.data = { n: 7 }
  await db.update(data => data.n++)
  assert.deepEqual([db.data, stored(file)], [{ n: 101 }, { n: 101 }])
  // And `read` always gets what is stored.
  const read = db.read()
  db.data = { n: 7 }
  await read
  assert.deepEqual(db.data, { n: 101 })
})

test('what a comparison changes is stored as well', () => {
  const file = temporaryFile()
  const db = openSync(file, { list: [{ n: 3 }, { n: 1 }, { n: 2 }], names: ['b', 'a', null, 10, 9] })
  db.update(({ list, names }) => {
    list.sort((a, b) => {
      a.seen = b.seen = true
      return a.n - b.n
    })
    names.sort()
    names.sort((a, b) => (typeof a === 'number' ? 0 : 1) - (typeof b === 'number' ? 0 : 1))
  })
  const list = [1, 2, 3].map(n => ({ n, seen: true }))
  assert.deepEqual(stored(file), { list, names: [10, 9, 'a', 'b', null] })
  assert.deepEqual(db.data, stored(file))
})

test('many items can be added and removed at once', () => {
  const file = temporaryFile()
  const numbers = Array.from({ length: 100_000 }, (_, i) => i)
  const db = openSync(file, { numbers })
  db.write()
  db.data
  const started = Date.now()
  const change = ({ numbers }) => {
    numbers.splice(0, 50_000)
    numbers.splice(10, 0, ...numbers.slice(0, 40_000))
    for (let i = 0; i < 300; i++) numbers.unshift(numbers.shift() + 1)
  }
  assert.throws(() =>
    db.update(data => {
      change(data)
      throw new Error('stop')
    })
  )
  assert.deepEqual(db.data, { numbers })
  db.update(change)
  const expected = { numbers: [...numbers] }
  change(expected)
  assert.deepEqual(db.data, expected)
  assert.deepEqual(stored(file), expected)
  // With one step for each item, it is over a minute.
  assert.ok(Date.now() - started < 10_000)

  // Many small ones, and then an error.
  assert.throws(() =>
    db.update(data => {
      data.first = 1
      data.numbers[0] = 'x'
      for (let i = 0; i < 150; i++) data.numbers.splice(i, 1, { i }, i)
      data.numbers[0].i = 'y'
      data.numbers.reverse()
      throw new Error('stop')
    })
  )
  db.update(data => (data.last = 1))
  assert.deepEqual(stored(file), { ...expected, last: 1 })
})

test('libraries can remove items', () => {
  const file = temporaryFile()
  const list = [1, 2, 3, 4, 5, 6].map(n => ({ n }))
  const db = openSync(file, { list })
  const removed = db.transaction(data => lodash.remove(data.list, ({ n }) => n % 2 === 0).map(({ n }) => n))
  assert.deepEqual(removed, [2, 4, 6])
  db.update(data => void lodash.pullAt(data.list, [0]))
  assert.deepEqual(db.data, { list: [{ n: 3 }, { n: 5 }] })
  db.update(data => void Array.prototype.splice.call(data.list, 0, 2, { n: 7 }))
  assert.deepEqual(db.data, { list: [{ n: 7 }] })
  assert.deepEqual(stored(file), db.data)
  // As JSON has it.
  db.update(data => delete data.list[0])
  assert.deepEqual(stored(file), { list: [null] })
  assert.throws(() => db.update(data => (data.list.push(1, 2), delete data.list[0])), /holes/)
})

test('what JSON makes of a value is what is stored', () => {
  const file = temporaryFile()
  const db = openSync(file)
  // The first update of a new file writes all of it.
  db.write()
  const hidden = Object.defineProperty({ n: 1 }, 'toJSON', { value: () => 'hidden' })
  db.update(data => Object.assign(data, { raw: JSON.rawJSON('1.50'), hidden, list: [hidden] }))
  assert.deepEqual(db.data, { raw: 1.5, hidden: 'hidden', list: ['hidden'] })
  assert.match(fs.readFileSync(journalOf(file), 'utf8'), /1\.50/)
  assert.deepEqual(stored(file), db.data)
})
