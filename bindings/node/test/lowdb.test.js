// lowdb 7.0.1's own tests for Low, Memory, TextFile and JSONFile, unchanged but
// for the imports, the TypeScript annotations and the comments.
// Copyright (c) 2021 typicode. MIT License.
// https://github.com/typicode/lowdb/tree/v7.0.1/src

import { deepEqual, equal, throws } from 'node:assert/strict'
import fs from 'node:fs'
import test from 'node:test'

import lodash from 'lodash'
import { Low, LowSync, Memory, MemorySync } from 'rufdb-js'
import { JSONFile, JSONFileSync, TextFile, TextFileSync } from 'rufdb-js/node'

import { temporaryFile } from './helpers.js'

function createJSONFile(obj) {
  const file = temporaryFile()
  fs.writeFileSync(file, JSON.stringify(obj))
  return file
}

function readJSONFile(file) {
  return JSON.parse(fs.readFileSync(file).toString())
}

await test('CheckArgs', () => {
  const adapter = new Memory()
  throws(() => new Low())
  throws(() => new LowSync())
  throws(() => new Low(adapter))
  throws(() => new LowSync(adapter))
})

await test('Low', async () => {
  const obj = { a: 1 }
  const file = createJSONFile(obj)

  const defaultData = {}
  const adapter = new JSONFile(file)
  const low = new Low(adapter, defaultData)
  await low.read()

  deepEqual(low.data, obj)

  const newObj = { b: 2 }
  low.data = newObj
  await low.write()

  deepEqual(readJSONFile(file), newObj)

  await low.update((data) => {
    data.b = 3
  })
  deepEqual(readJSONFile(file), { b: 3 })
})

await test('LowSync', () => {
  const obj = { a: 1 }
  const file = createJSONFile(obj)

  const defaultData = {}
  const adapter = new JSONFileSync(file)
  const low = new LowSync(adapter, defaultData)
  low.read()

  deepEqual(low.data, obj)

  const newObj = { b: 2 }
  low.data = newObj
  low.write()

  deepEqual(readJSONFile(file), newObj)

  low.update((data) => {
    data.b = 3
  })
  deepEqual(readJSONFile(file), { b: 3 })
})

await test('Lodash', async () => {
  class LowWithLodash extends Low {
    chain = lodash.chain(this).get('data')
  }

  const obj = { todos: ['foo', 'bar'] }
  const file = createJSONFile(obj)

  const defaultData = { todos: [] }
  const adapter = new JSONFile(file)
  const low = new LowWithLodash(adapter, defaultData)
  await low.read()

  const firstTodo = low.chain.get('todos').first().value()

  equal(firstTodo, 'foo')
})

await test('Memory', async () => {
  const obj = { a: 1 }

  const memory = new Memory()

  equal(await memory.read(), null)
  equal(await memory.write(obj), undefined)
  deepEqual(await memory.read(), obj)
})

await test('MemorySync', () => {
  const obj = { a: 1 }

  const memory = new MemorySync()

  equal(memory.read(), null)
  equal(memory.write(obj), undefined)
  deepEqual(memory.read(), obj)
})

await test('TextFile', async () => {
  const str = 'foo'
  const file = new TextFile(temporaryFile())

  equal(await file.read(), null)
  equal(await file.write(str), undefined)
  deepEqual(await file.read(), str)
})

await test('TextFileSync', () => {
  const str = 'foo'
  const file = new TextFileSync(temporaryFile())

  equal(file.read(), null)
  equal(file.write(str), undefined)
  deepEqual(file.read(), str)
})

await test('RaceCondition', async () => {
  const file = new TextFile(temporaryFile())
  const promises = []

  let i = 0
  for (; i <= 100; i++) {
    promises.push(file.write(String(i)))
  }

  await Promise.all(promises)

  equal(await file.read(), String(i - 1))
})

await test('JSONFile', async () => {
  const obj = { a: 1 }
  const file = new JSONFile(temporaryFile())

  equal(await file.read(), null)
  equal(await file.write(obj), undefined)
  deepEqual(await file.read(), obj)
})

await test('JSONFileSync', () => {
  const obj = { a: 1 }
  const file = new JSONFileSync(temporaryFile())

  equal(file.read(), null)
  equal(file.write(obj), undefined)
  deepEqual(file.read(), obj)
})
