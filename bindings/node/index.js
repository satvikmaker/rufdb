import { fileURLToPath } from 'node:url'

import { applyPatch, Changes, copy } from './changes.js'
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

// The native half of a file, if `adapter` is one of ours and its methods are too:
// a class that extends it may well keep something else in the file.
let journalOf

const isPromise = value => typeof value?.then === 'function'

/** Those who want to use something, one at a time. */
class Turns {
  #isTaken = false
  #waiting = []

  /** Returns a promise if somebody else has it. */
  take() {
    if (this.#isTaken) return new Promise(resolve => this.#waiting.push(resolve))
    this.#isTaken = true
  }

  release() {
    if (this.#waiting.length > 0) this.#waiting.shift()()
    else this.#isTaken = false
  }
}

const isObject = value => typeof value === 'object' && value !== null

/** On a prototype: every change writes the whole file. */
const WRITES_ALL = Symbol('writes all')

// The data of a database, and the journal that its changes go to, if it is in a
// JSON file. `RufDB` and `RufDBSync` take the same steps, and wait differently.
class State {
  /** The journal of the adapter. An update in progress keeps the one it has. */
  nextJournal
  journal
  /** What the file has. Nobody else sees it, so nobody can change it by mistake. */
  #stored
  #isMissing = false
  /** A copy for everybody else, made when somebody looks at it. */
  #shown
  #isShown = true
  /** Whether it was a copy to begin with. */
  #isCopy = false
  /** Whether it is from somebody who did not wait for the step in progress. */
  #isNews = false
  /** Those of the update in progress. */
  #changes

  constructor(data) {
    this.#shown = data
  }

  get data() {
    if (!this.#isShown) {
      const show = () => copy(this.#stored)
      // An update can still fail, so what it changed is not to be seen.
      this.#shown = this.#changes === undefined ? show() : this.#changes.without(show)
      this.#isShown = this.#isCopy = true
    }
    return this.#shown
  }

  set data(data) {
    this.#shown = data
    this.#isShown = this.#isNews = true
    this.#isCopy = false
  }

  /** Whoever changes or reads the data is about to begin. */
  start() {
    this.#isNews = false
    return (this.journal = this.nextJournal)
  }

  /** Take what the journal read, as the new data. */
  read(read) {
    this.#isNews = false
    this.load(read)
  }

  /** The same for an update. Returns false if nothing is stored yet. */
  load(read) {
    try {
      const stored = read && withChanges(parseJSON(read[0], this.journal.path), read[1])
      if (stored !== null) {
        this.#stored = stored
        this.#hide()
        return true
      }
    } catch (error) {
      this.journal.forget()
      throw error
    }
    this.journal.forget()
    return false
  }

  /** With the lock: start to note down what is changed. */
  begin(news, read) {
    this.#isMissing = false
    if (news !== undefined) this.#catchUp(news, read)
    return (this.#changes = isObject(this.#stored) ? new Changes(this.#stored) : undefined)
  }

  #catchUp(news, read) {
    this.#isMissing = news === 'missing' || (news === 'replaced' && !this.load(read))
    if (this.#isMissing) {
      this.#stored = JSON.parse(toJSON(this.data))
    } else if (news !== 'replaced') {
      try {
        withChanges(this.#stored, news)
      } catch (error) {
        this.journal.forget()
        throw error
      }
      this.#show(data => withChanges(data, news))
    }
  }

  /** What the function that makes the changes gets. */
  draftOf(changes) {
    return changes === undefined ? this.#stored : changes.draft
  }

  /** Store what was changed, and unlock. Returns whether there was anything. */
  commit(changes, flush) {
    const isChanged = changes !== undefined && changes.operations.length > 0
    if (isChanged || this.#isMissing) {
      const patch = isChanged ? changes.toPatch() : ''
      try {
        if (this.#isMissing || changes.isRewritten) this.journal.replace(toJSON(this.#stored))
        else if (flush) this.journal.append(patch, true)
        else this.journal.append(patch)
      } catch (error) {
        // It can be ahead of what is in memory now.
        this.journal.forget()
        throw error
      }
      if (changes?.isRewritten) this.#hide()
      else if (isChanged && this.#isShown) this.#show(data => changes.applyTo(data))
    } else {
      this.journal.unlock()
    }
    changes?.end()
    this.#changes = undefined
    return isChanged || this.#isMissing
  }

  abort(changes) {
    this.#changes = undefined
    changes?.end()
    if (changes?.undo() === false) this.journal.forget()
    this.journal.unlock()
  }

  #hide() {
    if (this.#isNews) return
    this.#shown = undefined
    this.#isShown = false
  }

  /** Make the same change to the copy, unless it is something else by now. */
  #show(change) {
    if (!this.#isShown || this.#isNews) return
    try {
      if (this.#isCopy) return void change(this.#shown)
    } catch {
      // Somebody changed it, so that the change does not fit.
    }
    this.#hide()
  }
}

function withChanges(data, changes) {
  for (const line of changes.split('\n')) {
    if (line !== '') applyPatch(data, JSON.parse(line))
  }
  return data
}

export class RufDB {
  #adapter
  #state
  #turns = new Turns()

  constructor(adapter, defaultData) {
    checkArguments(adapter, defaultData)
    this.#state = new State(defaultData)
    this.adapter = adapter
  }

  get adapter() {
    return this.#adapter
  }

  set adapter(adapter) {
    this.#adapter = adapter
    this.#state.nextJournal = this[WRITES_ALL] ? undefined : journalOf(adapter)
  }

  get data() {
    return this.#state.data
  }

  set data(data) {
    this.#state.data = data
  }

  read() {
    return this.#inTurn(async journal => {
      if (journal) this.#state.read(await journal.read())
      else this.data = (await this.adapter.read()) ?? this.data
    })
  }

  write() {
    return this.#inTurn(() => this.adapter.write(this.data))
  }

  update(fn) {
    return this.#change(fn, false)
  }

  transaction(fn) {
    return this.#change(fn, true)
  }

  // One async function for all of it, because each takes time. Everything that
  // does not have to wait is done at once.
  async #change(fn, isResultWanted) {
    const state = this.#state
    let result
    let isStored = false
    const turn = this.#turns.take()
    if (turn) await turn
    const journal = state.start()
    try {
      if (journal === undefined) {
        result = await this.#replace(fn)
      } else {
        let changes
        try {
          let news = journal.begin()
          if (news === 'busy') {
            await journal.waitForLock()
            news = journal.begin()
          }
          changes = state.begin(news, news === 'replaced' ? await journal.read() : undefined)
          result = fn(state.draftOf(changes))
          if (isPromise(result)) result = await result
          isStored = state.commit(changes, false)
        } catch (error) {
          state.abort(changes)
          throw error
        }
      }
    } finally {
      this.#turns.release()
    }
    // Others can go on meanwhile, and share the flush.
    if (isStored && journal.durable) await flush(journal)
    if (isResultWanted) return result
  }

  async #inTurn(step) {
    const turn = this.#turns.take()
    if (turn) await turn
    try {
      return await step(this.#state.start())
    } finally {
      this.#turns.release()
    }
  }

  // For an adapter that can only read and write everything.
  async #replace(fn) {
    // It can be replaced while this waits.
    const { adapter } = this
    const lock = await adapter.lock?.()
    try {
      const data = (await adapter.read()) ?? structuredClone(this.data)
      const result = await fn(data)
      await adapter.write(data)
      this.data = data
      return result
    } finally {
      lock?.release()
    }
  }

  close() {
    return this.#inTurn(journal => journal?.close())
  }

  [Symbol.asyncDispose]() {
    return this.close()
  }
}

export class RufDBSync {
  #adapter
  #state
  #isBusy = false

  constructor(adapter, defaultData) {
    checkArguments(adapter, defaultData)
    this.#state = new State(defaultData)
    this.adapter = adapter
  }

  get adapter() {
    return this.#adapter
  }

  set adapter(adapter) {
    this.#adapter = adapter
    this.#state.nextJournal = this[WRITES_ALL] ? undefined : journalOf(adapter)
  }

  get data() {
    return this.#state.data
  }

  set data(data) {
    this.#state.data = data
  }

  read() {
    if (this.#state.nextJournal) this.#alone(journal => this.#state.read(journal.readSync()))
    else this.data = this.adapter.read() ?? this.data
  }

  write() {
    if (this.#state.nextJournal) this.#alone(() => this.adapter.write(this.data))
    else this.adapter.write(this.data)
  }

  update(fn) {
    this.transaction(fn)
  }

  transaction(fn) {
    const journal = this.#start()
    try {
      return journal ? this.#append(fn, journal) : this.#replace(fn)
    } finally {
      this.#isBusy = false
    }
  }

  #start() {
    if (this.#isBusy) throw new Error('rufdb: this cannot be done inside an update of the same database')
    this.#isBusy = true
    return this.#state.start()
  }

  #alone(step) {
    const journal = this.#start()
    try {
      return step(journal)
    } finally {
      this.#isBusy = false
    }
  }

  #append(fn, journal) {
    const state = this.#state
    let changes
    try {
      let news = journal.begin()
      if (news === 'busy') {
        journal.waitForLockSync()
        news = journal.begin()
      }
      changes = state.begin(news, news === 'replaced' ? journal.readSync() : undefined)
      const result = refusePromise(fn(state.draftOf(changes)))
      state.commit(changes, journal.durable)
      return result
    } catch (error) {
      state.abort(changes)
      throw error
    }
  }

  // For an adapter that can only read and write everything.
  #replace(fn) {
    const { adapter } = this
    const lock = adapter.lock?.()
    try {
      const data = adapter.read() ?? structuredClone(this.data)
      const result = refusePromise(fn(data))
      adapter.write(data)
      this.data = data
      return result
    } finally {
      lock?.release()
    }
  }

  close() {
    this.#alone(journal => journal?.closeSync())
  }

  [Symbol.dispose]() {
    this.close()
  }
}

function refusePromise(result) {
  if (isPromise(result)) {
    result.then(undefined, () => {})
    throw new TypeError('rufdb: a sync update cannot wait for an async function, use RufDB')
  }
  return result
}

// lowdb 7's classes. `update` stores whatever is in `data`, no matter how it got
// there, and the file is up to date as soon as it returns.
export class Low extends RufDB {
  get [WRITES_ALL]() {
    return true
  }

  async write() {
    await this.adapter.write(this.data)
  }

  async update(fn) {
    await fn(this.data)
    await this.write()
  }
}

export class LowSync extends RufDBSync {
  get [WRITES_ALL]() {
    return true
  }

  update(fn) {
    fn(this.data)
    this.write()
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
    const text = this.#stringify(data)
    await (this.#stringify === toJSON ? this.#file.writeJson(text) : this.#file.write(text))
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
    const text = this.#stringify(data)
    if (this.#stringify === toJSON) this.#file.writeJson(text)
    else this.#file.write(text)
  }

  lock() {
    return this.#file.lock()
  }
}

function parseJSON(text, path) {
  try {
    return JSON.parse(text)
  } catch (cause) {
    throw new SyntaxError(`${path} is not valid JSON: ${cause.message}`, { cause })
  }
}

// In the file it is indented by two spaces. Doing that here takes much longer.
function toJSON(data) {
  const text = JSON.stringify(data)
  // The answer for `undefined`, functions and symbols.
  if (text === undefined) throw new TypeError(`rufdb: ${typeof data} cannot be stored as JSON`)
  return text
}

const jsonFormat = path => ({ parse: text => parseJSON(text, toPath(path)), stringify: toJSON })

export class JSONFile extends DataFile {
  #path
  #durable

  constructor(path, options) {
    super(path, { ...options, ...jsonFormat(path) })
    this.#path = toPath(path)
    this.#durable = options?.durable ?? false
  }

  static {
    const before = journalOf
    journalOf = adapter =>
      isObject(adapter) && #path in adapter && hasMethodsOf(adapter, DataFile)
        ? openJournal(adapter.#path, adapter.#durable)
        : before?.(adapter)
  }
}

export class JSONFileSync extends DataFileSync {
  #path
  #durable

  constructor(path, options) {
    super(path, { ...options, ...jsonFormat(path) })
    this.#path = toPath(path)
    this.#durable = options?.durable ?? false
  }

  static {
    const before = journalOf
    journalOf = adapter =>
      isObject(adapter) && #path in adapter && hasMethodsOf(adapter, DataFileSync)
        ? openJournal(adapter.#path, adapter.#durable)
        : before?.(adapter)
  }
}

function openJournal(path, durable) {
  const journal = new native.Journal(path, durable)
  return Object.assign(journal, journal.hot())
}

// One flush at a time. All who come while there is one share the next.
function flush(journal) {
  journal.nextFlush ??= Promise.resolve(journal.flushing)
    .catch(() => {})
    .then(() => {
      journal.nextFlush = undefined
      journal.flushing = journal.flush()
      return journal.flushing
    })
  return journal.nextFlush
}

function hasMethodsOf(adapter, { prototype }) {
  return adapter.read === prototype.read && adapter.write === prototype.write
}

// So that what a program changed is in its JSON files when it ends.
process.on('exit', native.foldAll)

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
