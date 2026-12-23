// One measurement, in a process of its own, so that no other can have an
// influence on how the code is compiled or how much garbage there is:
// `measure.js <what> <database> <records> <directory>`. Prints JSON.

import fs from 'node:fs'
import path from 'node:path'

import { databases } from './databases.js'

const [what, name, records, directory] = process.argv.slice(2)
const count = Number(records)
const { extension, isSync, create, open } = databases[name]
const file = path.join(directory, `db.${extension}`)

/** Before the measurement: V8 needs a while until the code is as fast as it gets. */
const WARM_UP = { calls: 20_000, milliseconds: 1000 }
const MEASURED = { calls: 50_000, milliseconds: 2000 }

const makeRecord = i => ({
  id: i,
  title: `Post number ${i}`,
  views: 0,
  author: { name: `author ${i % 50}`, admin: false },
  tags: ['json', 'local']
})

const total = data => data.posts.reduce((sum, post) => sum + post.views, 0)

/** Calls it until there were enough calls, or it took long enough. */
async function repeat(fn, { calls, milliseconds }, isSync) {
  const times = []
  const end = performance.now() + milliseconds
  for (let i = 0; i < calls; i++) {
    const start = performance.now()
    // `await` takes time as well. Whoever does not need it does not pay for it.
    if (isSync) fn()
    else await fn()
    const now = performance.now()
    times.push(now - start)
    if (now > end) break
  }
  return times
}

async function measure(fn, isSync) {
  await repeat(fn, WARM_UP, isSync)
  const before = process.cpuUsage()
  const times = await repeat(fn, MEASURED, isSync)
  const { user, system } = process.cpuUsage(before)
  return { times, cpu: (user + system) / 1000 / times.length }
}

/** Fails if not everything that was measured is in the file. */
async function check(db, expected) {
  await db.close?.()
  const again = await open(file)
  const found = total(again.data)
  if (found !== expected) throw new Error(`${name} has ${found} of ${expected} changes`)
  await again.close?.()
}

const cases = {
  /** Changes one record, somewhere. */
  async update() {
    const db = await open(file)
    // As in a program that reads as well.
    total(db.data)
    let n = 0
    const change = data => {
      // Next to no memory is close to the last.
      data.posts[(n * 7919) % count].views++
    }
    const result = await measure(() => {
      n++
      return db.update(change)
    }, isSync)
    await check(db, n)
    return result
  },

  /** Adds one record. */
  async push() {
    const db = await open(file)
    total(db.data)
    let n = 0
    const change = data => {
      data.posts.push({ ...makeRecord(count + n), views: 1 })
    }
    const result = await measure(() => {
      n++
      return db.update(change)
    }, isSync)
    await check(db, n)
    return result
  },

  /** Changes every record at once. */
  async 'update all'() {
    const db = await open(file)
    total(db.data)
    let n = 0
    const change = data => {
      for (const post of data.posts) post.views++
    }
    const result = await measure(() => {
      n++
      return db.update(change)
    }, isSync)
    await check(db, n * count)
    return result
  },

  /** Goes through all records. */
  async read() {
    const db = await open(file)
    let found
    const result = await measure(() => {
      found = db.data.posts.filter(post => post.views === 0).length
    }, true)
    if (found !== count) throw new Error(`${name} found ${found} of ${count}`)
    return result
  },

  /** Opens a file and looks at one record. */
  async open() {
    let found
    const step = isSync
      ? () => {
          const db = open(file)
          found = db.data.posts[count - 1].id
          db.close?.()
        }
      : async () => {
          const db = await open(file)
          found = db.data.posts[count - 1].id
          await db.close?.()
        }
    const result = await measure(step, isSync)
    if (found !== count - 1) throw new Error(`${name} found ${found}`)
    return result
  },

  /** What the data takes, in megabytes. */
  async memory() {
    // Not that of the libraries.
    const small = path.join(directory, `small.${extension}`)
    create(small, { posts: [makeRecord(0)] })
    total((await open(small)).data)
    gc()
    const before = process.memoryUsage()
    const db = await open(file)
    await db.update(data => {
      data.posts[0].views++
    })
    total(db.data)
    gc()
    const after = process.memoryUsage()
    const megabytes = (after.heapUsed + after.external - before.heapUsed - before.external) / 1e6
    total(db.data)
    return { times: [megabytes], cpu: 0 }
  }
}

create(file, { posts: Array.from({ length: count }, (_, i) => makeRecord(i)) })
const { times, cpu } = await cases[what]()

times.sort((a, b) => a - b)
const at = share => times[Math.min(times.length - 1, Math.floor(times.length * share))]
const mean = times.reduce((sum, time) => sum + time, 0) / times.length
console.log(JSON.stringify({ median: at(0.5), p99: at(0.99), max: at(1), mean, cpu, calls: times.length }))
