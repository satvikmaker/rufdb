// The table in the README, in the release notes and on the website, made from the
// report that run.js writes. `node summary.js <report>` prints it as Markdown.

import fs from 'node:fs'
import { pathToFileURL } from 'node:url'

const databases = ['rufdb', 'lowdb 7', 'lowdb 8']

/** Two digits are what these measurements are good for. */
function round(value) {
  if (value >= 100) return Number(value.toPrecision(2)).toLocaleString('en-US')
  return value.toPrecision(2)
}

export function formatTime(milliseconds) {
  if (milliseconds < 1) return `${round(milliseconds * 1000)} µs`
  if (milliseconds < 1000) return `${round(milliseconds)} ms`
  return `${round(milliseconds / 1000)} s`
}

const median = result => result.median
const rows = [
  { label: 'Change one of 100 records', what: 'update', records: 100 },
  { label: 'Change one of 10,000 records', what: 'update', records: 10_000 },
  { label: 'Change one of 100,000 records', what: 'update', records: 100_000 },
  { label: 'Add one to 10,000 records', what: 'push', records: 10_000 },
  { label: 'Change all of 10,000 records', what: 'update all', records: 10_000 },
  { label: 'Look through 10,000 records', what: 'read', records: 10_000 },
  { label: 'Open a file with 10,000 records', what: 'open', records: 10_000 },
  { label: 'A program that opens a small file, changes it and ends', what: 'program', records: 0 },
  {
    label: '8 programs add 1 to a number, 100 times each',
    what: 'count',
    records: 0,
    value: result => -result.count,
    format: value => `${-value} of 800`
  },
  { label: 'How long that took', what: 'count', records: 0, hasNoBest: true }
]

/** `[{ label, cells: [{ text, isBest }] }]`, with a cell for each of `databases`. */
export function summarize({ results }) {
  return rows.map(({ label, what, records, value = median, format = formatTime, hasNoBest }) => {
    const values = databases.map(name =>
      value(results.find(result => result.what === what && result.records === records && result.name === name))
    )
    // What rounds to the same is the same.
    const best = format(Math.min(...values))
    const cells = values.map(format).map(text => ({ text, isBest: !hasNoBest && text === best }))
    return { label, cells }
  })
}

export const columns = databases

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  const report = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'))
  console.log(`| | ${databases.join(' | ')} |\n|---|---|---|---|`)
  for (const { label, cells } of summarize(report)) {
    console.log(`| ${label} | ${cells.map(({ text, isBest }) => (isBest ? `**${text}**` : text)).join(' | ')} |`)
  }
}
