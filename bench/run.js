// Runs all measurements, prints Markdown, and writes JSON to the file named on
// the command line, if there is one. `ROUNDS=1` is for trying it out.
//
// Everything is measured once in each round, in a new order, by a process of its
// own. So what else the machine does at some moment is spread over all of them,
// and it shows, as a difference between the rounds.

import { spawn } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { text } from 'node:stream/consumers'

import { databases } from './databases.js'

const ROUNDS = Number(process.env.ROUNDS ?? 9)
const PROCESSES = 8
const ADDITIONS = 100

const all = ['rufdb', 'rufdb sync', 'lowdb 7', 'lowdb 7 sync', 'lowdb 8']
const plan = [
  { what: 'update', sizes: [100, 10_000, 100_000], names: all },
  { what: 'update', sizes: [10_000], names: ['rufdb durable'] },
  { what: 'push', sizes: [10_000], names: all },
  { what: 'update all', sizes: [10_000], names: all },
  { what: 'read', sizes: [10_000], names: all },
  { what: 'open', sizes: [100, 10_000], names: all },
  { what: 'memory', sizes: [100_000], names: ['rufdb sync', 'lowdb 7 sync', 'lowdb 8'] },
  { what: 'program', sizes: [0], names: [...all, ''] },
  { what: 'count', sizes: [0], names: ['rufdb', 'lowdb 7', 'lowdb 8'] }
].flatMap(({ what, sizes, names }) => sizes.flatMap(records => names.map(name => ({ what, records, name }))))

/** Always the same orders, so that two runs can be compared. */
function shuffled(items, seed) {
  const random = () => {
    seed = (seed * 48271) % 2147483647
    return seed / 2147483647
  }
  return items
    .map(item => [random(), item])
    .sort(([a], [b]) => a - b)
    .map(([, item]) => item)
}

async function run(...args) {
  const child = spawn(process.execPath, args, {
    cwd: import.meta.dirname,
    stdio: ['ignore', 'pipe', 'inherit']
  })
  const ended = new Promise(resolve => child.on('close', resolve))
  const output = await text(child.stdout)
  if ((await ended) !== 0) throw new Error(`failed: node ${args.join(' ')}`)
  return JSON.parse(output)
}

/** A whole program: start, open, change one thing, end. */
async function timeProgram(name, file) {
  const start = performance.now()
  await run('program.js', ...(name ? [name, file, '1'] : []))
  return { median: performance.now() - start }
}

/** Several processes add to one number. Is the total right? */
async function countTogether(name, file) {
  const start = performance.now()
  const program = () => run('program.js', name, file, ADDITIONS)
  const results = await Promise.all(Array.from({ length: PROCESSES }, program))
  const median = performance.now() - start
  const reported = results.reduce((sum, { succeeded }) => sum + succeeded, 0)
  const result = { median, count: 0, reported, error: results.find(({ error }) => error)?.error }
  try {
    result.count = (await databases[name].open(file)).data.count
  } catch (error) {
    // The file is damaged, and all of the additions are gone with it.
    result.damage = error.message
  }
  return result
}

async function measure({ what, name, records }) {
  const directory = fs.mkdtempSync(path.join(process.env.DIRECTORY ?? os.tmpdir(), 'bench-'))
  try {
    if (what !== 'program' && what !== 'count') {
      return await run('--expose-gc', 'measure.js', what, name, String(records), directory)
    }
    const { extension = 'json', create } = databases[name] ?? {}
    const file = path.join(directory, `db.${extension}`)
    create?.(file, { count: 0 })
    return await (what === 'program' ? timeProgram : countTogether)(name, file)
  } finally {
    fs.rmSync(directory, { recursive: true })
  }
}

const middle = numbers => numbers.toSorted((a, b) => a - b)[numbers.length >> 1]

const samples = new Map(plan.map(item => [item, []]))
for (let round = 1; round <= ROUNDS; round++) {
  const start = performance.now()
  for (const item of shuffled(plan, round)) samples.get(item).push(await measure(item))
  console.error(`round ${round} of ${ROUNDS}: ${((performance.now() - start) / 1000).toFixed(0)} s`)
}

const results = [...samples].map(([{ what, name, records }, rounds]) => {
  const of = key => rounds.map(round => round[key])
  const result = { what, name, records, median: middle(of('median')) }
  result.rounds = [Math.min(...of('median')), Math.max(...of('median'))]
  for (const key of ['p99', 'mean', 'cpu', 'max', 'count', 'reported']) {
    if (key in rounds[0]) result[key] = middle(of(key))
  }
  if (what === 'count') {
    result.counts = of('count')
    result.damaged = of('damage').filter(Boolean).length
  }
  const error = rounds.find(round => round.error)?.error
  if (error) result.error = error
  return result
})

const { version } = JSON.parse(fs.readFileSync(new URL('package.json', import.meta.resolve('rufdb-js'))))
const report = {
  date: new Date().toISOString().slice(0, 10),
  versions: { rufdb: version, 'lowdb 7': '7.0.1', 'lowdb 8': '8.0.3', node: process.versions.node },
  machine: `${os.type()} ${os.release()} ${os.arch()}, ${os.cpus().length} × ${os.cpus()[0].model.trim()}`,
  rounds: ROUNDS,
  results
}

const milliseconds = value => (value === undefined ? '' : value.toPrecision(3))
console.log(`${report.date}, Node ${report.versions.node}, ${report.machine}, ${ROUNDS} rounds. In milliseconds.\n`)
console.log('| | Records | | Median | Least and most of all rounds | 99% are below | Mean | Processor time |')
console.log('|---|---|---|---|---|---|---|---|')
for (const { what, name, records, median, rounds, p99, mean, cpu, count, reported } of results) {
  const cells = [what, records || '', name || 'Node.js alone', milliseconds(median)]
  cells.push(rounds.map(milliseconds).join(' to '))
  if (what === 'count') cells.push(`${count} of ${PROCESSES * ADDITIONS}`, `${reported} reported`, '')
  else cells.push(...[p99, mean, cpu].map(milliseconds))
  console.log(`| ${cells.join(' | ')} |`)
}

const output = process.argv[2]
if (output) fs.writeFileSync(output, `${JSON.stringify(report, null, 2)}\n`)
