// What happens to your data, and how long it takes. Prints Markdown.

import { spawn } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { text } from 'node:stream/consumers'

import { databases } from './databases.js'

const PROCESSES = 8
const INCREMENTS = 100
const RECORDS = [100, 10_000]
const UPDATES = 60

const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'compare-'))
let files = 0
const newFile = name => path.join(directory, `${files++}.${databases[name].extension}`)
const names = Object.keys(databases)

/** Several processes add to one counter. Is the total right? */
async function countTogether(name) {
  const file = newFile(name)
  const workers = Array.from({ length: PROCESSES }, () =>
    spawn(process.execPath, ['increment.js', name, file, INCREMENTS], {
      cwd: import.meta.dirname,
      stdio: ['ignore', 'pipe', 'ignore']
    })
  )
  const outputs = await Promise.all(workers.map(worker => text(worker.stdout)))
  const results = outputs.map(output => JSON.parse(output))
  for (const error of new Set(results.map(result => result.error))) {
    if (error) console.error(`${name}: ${error.replaceAll(directory, '')}`)
  }
  const reported = results.reduce((sum, result) => sum + result.succeeded, 0)
  let count
  const db = await databases[name].open(file, { count: 0 })
  await db.update(data => {
    count = data.count
  })
  return { reported, count }
}

/** What becomes of a file that only its owner may read? */
async function permissionsAfterUpdate(name) {
  const file = newFile(name)
  const db = await databases[name].open(file, { n: 0 })
  await db.update(data => data.n++)
  fs.chmodSync(file, 0o600)
  await db.update(data => data.n++)
  return (fs.statSync(file).mode & 0o777).toString(8).padStart(4, '0')
}

const makeRecord = i => ({ id: i, title: `Post number ${i}`, views: i * 7, tags: ['a', 'b'] })

/** The median time to change one record and have it in the file. */
async function timeUpdate(name, records) {
  const db = await databases[name].open(newFile(name), {
    posts: Array.from({ length: records }, (_, i) => makeRecord(i))
  })
  const times = []
  for (let i = 0; i < UPDATES; i++) {
    const start = performance.now()
    await db.update(data => data.posts[i % records].views++)
    times.push(performance.now() - start)
  }
  return times.sort((a, b) => a - b)[UPDATES >> 1]
}

const results = {}
for (const name of names) {
  const { reported, count } = await countTogether(name)
  results[name] = {
    [`${PROCESSES} processes, ${INCREMENTS} increments each`]: `${count} of ${PROCESSES * INCREMENTS}`,
    'increments that reported success': reported,
    'a 0600 file, after an update': await permissionsAfterUpdate(name)
  }
  for (const records of RECORDS) {
    const milliseconds = await timeUpdate(name, records)
    results[name][`one update, ${records.toLocaleString('en')} records`] = `${milliseconds.toFixed(3)} ms`
  }
}

const cpu = os.cpus()[0].model.trim()
console.log(`${new Date().toISOString().slice(0, 10)}, Node ${process.versions.node}, ${os.type()} ${os.arch()}, ${cpu}\n`)
console.log(`| | ${names.join(' | ')} |\n|---|${'---|'.repeat(names.length)}`)
for (const row of Object.keys(results[names[0]])) {
  console.log(`| ${row} | ${names.map(name => results[name][row]).join(' | ')} |`)
}
fs.rmSync(directory, { recursive: true })
