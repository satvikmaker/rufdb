import { fileURLToPath } from 'node:url'

import native from './native.cjs'

function toPath(path) {
  if (path instanceof URL) return fileURLToPath(path)
  if (typeof path === 'string' || Buffer.isBuffer(path)) return path.toString()
  throw new TypeError(`rufdb: the path must be a string, a Buffer or a URL, not ${String(path)}`)
}

function checkArguments(adapter, defaultData) {
  if (adapter === undefined) throw new TypeError('rufdb: missing adapter')
  if (defaultData === undefined) throw new TypeError('rufdb: missing default data')
}

export class Low {
  constructor(adapter, defaultData) {
    checkArguments(adapter, defaultData)
    this.adapter = adapter
    this.data = defaultData
  }

  async read() {
    this.data = (await this.adapter.read()) ?? this.data
  }

  async write() {
    await this.adapter.write(this.data)
  }

  async update(fn) {
    await fn(this.data)
    await this.write()
  }

  async transaction(fn) {
    const lock = await this.adapter.lock?.()
    try {
      const data = (await this.adapter.read()) ?? structuredClone(this.data)
      const result = await fn(data)
      await this.adapter.write(data)
      this.data = data
      return result
    } finally {
      lock?.release()
    }
  }
}

export class LowSync {
  constructor(adapter, defaultData) {
    checkArguments(adapter, defaultData)
    this.adapter = adapter
    this.data = defaultData
  }

  read() {
    this.data = this.adapter.read() ?? this.data
  }

  write() {
    this.adapter.write(this.data)
  }

  update(fn) {
    fn(this.data)
    this.write()
  }

  transaction(fn) {
    const lock = this.adapter.lock?.()
    try {
      const data = this.adapter.read() ?? structuredClone(this.data)
      const result = fn(data)
      if (typeof result?.then === 'function') {
        throw new TypeError('rufdb: a LowSync transaction cannot wait for an async function, use Low')
      }
      this.adapter.write(data)
      this.data = data
      return result
    } finally {
      lock?.release()
    }
  }
}

export class TextFile extends native.TextFile {
  constructor(path, { durable = false } = {}) {
    super(toPath(path), durable)
  }
}

export class TextFileSync extends native.TextFileSync {
  constructor(path, { durable = false } = {}) {
    super(toPath(path), durable)
  }
}

export class DataFile {
  #file
  #parse
  #stringify

  constructor(path, { parse, stringify, ...options }) {
    this.#file = new TextFile(path, options)
    this.#parse = parse
    this.#stringify = stringify
  }

  async read() {
    const text = await this.#file.read()
    return text === null ? null : this.#parse(text)
  }

  async write(data) {
    await this.#file.write(this.#stringify(data))
  }

  lock() {
    return this.#file.lock()
  }
}

export class DataFileSync {
  #file
  #parse
  #stringify

  constructor(path, { parse, stringify, ...options }) {
    this.#file = new TextFileSync(path, options)
    this.#parse = parse
    this.#stringify = stringify
  }

  read() {
    const text = this.#file.read()
    return text === null ? null : this.#parse(text)
  }

  write(data) {
    this.#file.write(this.#stringify(data))
  }

  lock() {
    return this.#file.lock()
  }
}

function jsonFormat(path) {
  return {
    parse(text) {
      try {
        return JSON.parse(text)
      } catch (cause) {
        throw new SyntaxError(`${toPath(path)} is not valid JSON: ${cause.message}`, { cause })
      }
    },
    stringify(data) {
      const text = JSON.stringify(data, null, 2)
      // The answer for `undefined`, functions and symbols.
      if (text === undefined) throw new TypeError(`rufdb: ${typeof data} cannot be stored as JSON`)
      return text
    }
  }
}

export class JSONFile extends DataFile {
  constructor(path, options) {
    super(path, { ...options, ...jsonFormat(path) })
  }
}

export class JSONFileSync extends DataFileSync {
  constructor(path, options) {
    super(path, { ...options, ...jsonFormat(path) })
  }
}

// Copies in and out, so that changing `db.data` never changes what is stored.
export class Memory {
  #data = null
  #unlocked = Promise.resolve()

  async lock() {
    const before = this.#unlocked
    const { promise, resolve } = Promise.withResolvers()
    this.#unlocked = promise
    await before
    return { release: resolve }
  }

  async read() {
    return structuredClone(this.#data)
  }

  async write(data) {
    this.#data = structuredClone(data)
  }
}

export class MemorySync {
  #data = null

  read() {
    return structuredClone(this.#data)
  }

  write(data) {
    this.#data = structuredClone(data)
  }
}

export async function JSONFilePreset(path, defaultData, options) {
  const adapter = process.env.NODE_ENV === 'test' ? new Memory() : new JSONFile(path, options)
  const db = new Low(adapter, defaultData)
  await db.read()
  return db
}

export function JSONFileSyncPreset(path, defaultData, options) {
  const adapter = process.env.NODE_ENV === 'test' ? new MemorySync() : new JSONFileSync(path, options)
  const db = new LowSync(adapter, defaultData)
  db.read()
  return db
}
