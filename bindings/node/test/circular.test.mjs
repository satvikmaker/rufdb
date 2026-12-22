// Run with `npm test` (which is `node --test`), after `npm run build`.
//
// These assert a *catchable* error. That is the whole point: before the binding
// converted JS values itself, a circular object recursed through napi's
// `serde_json::Value` converter until V8 aborted the process — "Fatal error
// ... Check failed: isolate_->IsOnCentralStack()". A `try/catch` could not stop
// it, so a caller could not recover or even log. If any of these regress, the
// test run dies rather than failing, which is its own loud signal.

import { test } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { RufDb, readDb, writeDb } from '../index.js'

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'rufdb-circular-'))
let counter = 0
const dbPath = () => path.join(dir, `${counter++}.json`)

/** Every shape of cycle that reaches the converter by a different route. */
const cycles = {
  'self-referencing object': () => {
    const o = {}
    o.self = o
    return o
  },
  'self-referencing array': () => {
    const a = []
    a.push(a)
    return a
  },
  'indirect cycle a -> b -> a': () => {
    const a = {}
    a.b = { a }
    return a
  },
  'cycle nested under a key': () => {
    const o = {}
    o.self = o
    return { wrap: o }
  },
  'cycle nested inside an array': () => {
    const o = {}
    o.self = o
    return { list: [1, 2, { o }] }
  },
  'cycle returned by toJSON': () => {
    const o = {
      toJSON() {
        return o
      },
    }
    return o
  },
}

for (const [name, build] of Object.entries(cycles)) {
  test(`setData rejects a ${name}`, () => {
    const db = new RufDb(dbPath(), {})
    assert.throws(() => db.setData(build()), /circular/i)
  })
}

test('the constructor rejects a circular default', () => {
  const o = {}
  o.self = o
  assert.throws(() => new RufDb(dbPath(), o), /circular/i)
})

test('update rejects a circular patch', () => {
  const db = new RufDb(dbPath(), {})
  db.write()
  const o = {}
  o.self = o
  assert.throws(() => db.update(o), /circular/i)
})

test('writeDb rejects a circular value', () => {
  const o = {}
  o.self = o
  assert.throws(() => writeDb(dbPath(), o), /circular/i)
})

test('the error is a normal JS Error with a branchable code', () => {
  const db = new RufDb(dbPath(), {})
  const o = {}
  o.self = o
  try {
    db.setData(o)
    assert.fail('expected a throw')
  } catch (e) {
    assert.ok(e instanceof Error)
    assert.equal(e.code, 'InvalidArg')
  }
})

test('a rejected setData leaves the database usable', () => {
  const file = dbPath()
  const db = new RufDb(file, { keep: 1 })
  db.write()
  const o = {}
  o.self = o
  assert.throws(() => db.setData(o), /circular/i)
  // The failed conversion must not have half-applied anything.
  db.write()
  assert.deepEqual(readDb(file, {}), { keep: 1 })
})

test('shared references are not cycles', () => {
  // The naive fix — refusing any object seen twice — would break this. Only an
  // object that is its own ancestor is a cycle.
  const shared = { v: 1 }
  const source = { l: shared, r: shared, again: [shared, shared] }
  const file = dbPath()
  writeDb(file, source)
  assert.deepEqual(readDb(file, {}), JSON.parse(JSON.stringify(source)))

  const wide = {}
  for (let i = 0; i < 100; i++) wide[`k${i}`] = shared
  const file2 = dbPath()
  writeDb(file2, wide)
  assert.equal(Object.keys(readDb(file2, {})).length, 100)
})

test('a deep but acyclic document reports depth, not a cycle', () => {
  const deep = JSON.parse('{"a":'.repeat(300) + '1' + '}'.repeat(300))
  try {
    writeDb(dbPath(), deep)
    assert.fail('expected a throw')
  } catch (e) {
    assert.match(e.message, /limit/i)
    assert.doesNotMatch(e.message, /circular/i)
  }
})
