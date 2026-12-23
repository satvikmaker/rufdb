// Finding out what a function changes, while it changes it.
//
// It gets a draft: a view of the data that is used like the data itself. Each
// change is made to the data right away, noted down as a JSON Patch operation
// (RFC 6902), and can be undone.

const TARGET = Symbol('target')

const isContainer = value => typeof value === 'object' && value !== null

const setOwn = (object, key, value) => {
  if (key === '__proto__') {
    Object.defineProperty(object, key, { value, writable: true, enumerable: true, configurable: true })
  } else {
    object[key] = value
  }
}

/** A copy of data that came from JSON. */
export function copy(value) {
  if (!isContainer(value)) return value
  if (Array.isArray(value)) {
    const items = value.slice()
    for (let i = 0; i < items.length; i++) {
      if (isContainer(items[i])) items[i] = copy(items[i])
    }
    return items
  }
  // V8 copies an object as a whole much faster than its members one by one.
  const members = { ...value }
  for (const key in members) {
    const member = members[key]
    if (isContainer(member) && Object.hasOwn(members, key)) setOwn(members, key, copy(member))
  }
  return members
}

const fail = message => {
  throw new TypeError(`rufdb: ${message}`)
}
const refuse = () => fail('only data that JSON can hold can be stored')

const NOT_PLAIN = Symbol('not plain')

/**
 * A copy of data that is the same after it was JSON, which is nearly all that is
 * stored. For all else, JSON has to say what becomes of it.
 */
function copyPlain(value, depth) {
  if (typeof value === 'string' || typeof value === 'boolean' || value === null) return value
  // There is no -0, and NaN is `null`.
  if (typeof value === 'number') return Number.isFinite(value) ? value + 0 : NOT_PLAIN
  if (typeof value !== 'object' || depth === 0) return NOT_PLAIN
  // A draft of the same data: no need to go through it.
  const source = value[TARGET] ?? value
  if (Array.isArray(source)) {
    const items = []
    for (let i = 0; i < source.length; i++) {
      const item = copyPlain(source[i], depth - 1)
      if (item === NOT_PLAIN) return NOT_PLAIN
      items.push(item)
    }
    return typeof source.toJSON === 'function' ? NOT_PLAIN : items
  }
  const prototype = Object.getPrototypeOf(source)
  if (prototype !== Object.prototype && prototype !== null) return NOT_PLAIN
  const members = {}
  for (const key of Object.keys(source)) {
    const member = copyPlain(source[key], depth - 1)
    if (member === NOT_PLAIN || key === '__proto__') return NOT_PLAIN
    members[key] = member
  }
  return members
}

/** The JSON of a value, and what is stored for it, which nobody else has. */
function encode(value) {
  const stored = copyPlain(value, 20)
  if (typeof stored === 'number' || typeof stored === 'boolean') return { json: `${stored}`, stored }
  if (stored !== NOT_PLAIN) return { json: JSON.stringify(stored), stored }
  const json = JSON.stringify(isContainer(value) ? (value[TARGET] ?? value) : value)
  // For what `JSON.stringify` leaves out.
  if (json === undefined) return { json, stored: undefined }
  return { json, stored: JSON.parse(json) }
}

/** An array has `null` for what JSON leaves out of an object. */
function encodeItem(value) {
  const encoded = encode(value)
  return encoded.json === undefined ? { json: 'null', stored: null } : encoded
}

const isWhatIsThere = (value, before) =>
  before === value || (isContainer(before) && isContainer(value) && before === value[TARGET])

// The names in the data are few, and used all the time.
const segments = new Map()
const NONE = ''

/** A step of a path in a JSON Patch: `/` and the name, as in a JSON string. */
function toSegment(key) {
  if (typeof key === 'number') return `/${key}`
  let segment = segments.get(key)
  if (segment === undefined) {
    // It has half of a character. JavaScript can have that, UTF-8 cannot.
    if (!key.isWellFormed()) return NONE
    segment = JSON.stringify(`/${key.replaceAll('~', '~0').replaceAll('/', '~1')}`).slice(1, -1)
    if (segments.size === 1000) segments.clear()
    segments.set(key, segment)
  }
  return segment
}

const fromSegment = part => (part.includes('~') ? part.replaceAll('~1', '/').replaceAll('~0', '~') : part)

const isIndex = key => /^(?:0|[1-9]\d*)$/.test(key)

/** Up to here, looking through a list is faster than a `Map`. */
const FEW = 8

/** What is changed in one update, and the drafts that it is changed through. */
export class Changes {
  constructor(root) {
    // `{ op, path, key, json, stored, container, before, isOrder }`, where `path`
    // leads to `container`, and `json` is what `stored` was at that moment.
    this.operations = []
    /** Whether there was a change that a patch cannot say. */
    this.isRewritten = false
    /** Whether that is the order of the data itself, an array. */
    this.isReordered = false
    this.hasEnded = false
    this.nodes = []
    this.nodeOf = undefined
    this.draft = this.draftOf(root, null, '')
  }

  draftOf(target, parent, key) {
    const { nodes, nodeOf } = this
    let node
    if (nodeOf !== undefined) {
      node = nodeOf.get(target)
    } else {
      for (let i = 0; i < nodes.length; i++) {
        if (nodes[i].target === target) node = nodes[i]
      }
    }
    if (node === undefined) {
      node = Array.isArray(target)
        ? new ArrayDraft(this, target, parent, key)
        : new ObjectDraft(this, target, parent, key)
      if (nodeOf !== undefined) nodeOf.set(target, node)
      else if (nodes.push(node) > FEW) this.nodeOf = new Map(nodes.map(node => [node.target, node]))
    }
    node.key = key
    return node.proxy
  }

  /** The keys that lead to a container. */
  pathOf(node) {
    if (this.hasEnded) fail('the update is over, so its data cannot be changed any more')
    const path = []
    for (; node.parent !== null; node = node.parent) {
      const siblings = node.parent.target
      // An item of an array may have moved since it was read.
      if (siblings[node.key] !== node.target) {
        const at = Array.isArray(siblings) ? siblings.indexOf(node.target) : -1
        if (at < 0) fail('this value was removed or replaced in this update, so changing it does nothing')
        node.key = at
      }
      path.push(node.key)
    }
    return path.reverse()
  }

  /** The changes as a JSON Patch. */
  toPatch() {
    let patch = ''
    for (const { op, path, key, json } of this.operations) {
      patch += patch === '' ? '[{"op":"' : ',{"op":"'
      patch += op
      patch += '","path":"'
      // The Rust side does not go deeper than 128.
      if (path.length > 100) this.isRewritten = true
      for (let i = 0; i <= path.length; i++) {
        const segment = toSegment(i < path.length ? path[i] : key)
        if (segment === NONE) this.isRewritten = true
        patch += segment
      }
      patch += json === undefined ? '"}' : `","value":${json}}`
    }
    return `${patch}]`
  }

  /** Make the same changes to a copy of the data. */
  applyTo(root) {
    const { operations } = this
    // What was stored first can have been changed by what came next.
    if (operations.length === 1 && !operations[0].isOrder) {
      const { op, path, key, stored } = operations[0]
      apply(root, path, op, key, copy(stored))
      return
    }
    for (const { op, path, key, json, stored } of operations) {
      apply(root, path, op, key, isContainer(stored) ? JSON.parse(json) : stored)
    }
  }

  /** Returns whether all is as it was, with the names in the same order. */
  undo() {
    this.hasEnded = true
    let isInOrder = true
    for (let i = this.operations.length - 1; i >= 0; i--) {
      const { op, key, container, before, isOrder } = this.operations[i]
      if (isOrder) before.forEach((value, i) => (container[i] = value))
      else if (op === 'replace') container[key] = before
      else if (Array.isArray(container)) {
        if (op === 'add') container.splice(key, 1)
        else container.splice(key, 0, before)
      } else if (op === 'add') {
        delete container[key]
      } else {
        setOwn(container, key, before)
        isInOrder = false
      }
    }
    return isInOrder
  }

  end() {
    this.hasEnded = true
  }
}

function apply(root, path, op, key, value) {
  let container = root
  for (const part of path) container = container[part]
  if (!Array.isArray(container)) {
    if (op === 'remove') delete container[key]
    else setOwn(container, key, value)
  } else if (op === 'replace') {
    container[key] = value
  } else if (op === 'remove') {
    container.splice(key, 1)
  } else if (Number(key) === container.length) {
    container.push(value)
  } else {
    container.splice(key, 0, value)
  }
}

/** Make the changes of a JSON Patch to the data. */
export function applyPatch(root, patch) {
  for (const { op, path, value } of patch) {
    const keys = path.slice(1).split('/').map(fromSegment)
    const key = keys.pop()
    apply(root, keys, op, key, value)
  }
}

// A draft is a proxy whose handler is one of these.
class Draft {
  constructor(changes, target, parent, key) {
    this.changes = changes
    this.target = target
    this.parent = parent
    this.key = key
    this.proxy = new Proxy(target, this)
  }

  child(value, key) {
    return isContainer(value) ? this.changes.draftOf(value, this, key) : value
  }

  note(op, path, key, json, stored, before) {
    this.changes.operations.push({ op, path, key, json, stored, container: this.target, before, isOrder: false })
  }

  // Without this, a descriptor would give away the data itself.
  getOwnPropertyDescriptor(target, key) {
    const descriptor = Reflect.getOwnPropertyDescriptor(target, key)
    if (descriptor && typeof key === 'string') descriptor.value = this.child(descriptor.value, key)
    return descriptor
  }

  defineProperty() {
    return refuse()
  }

  setPrototypeOf() {
    return refuse()
  }

  preventExtensions() {
    return refuse()
  }
}

class ObjectDraft extends Draft {
  get(target, key) {
    if (key === TARGET) return target
    const value = target[key]
    if (!isContainer(value) || (key === '__proto__' && !Object.hasOwn(target, key))) return value
    return this.changes.draftOf(value, this, key)
  }

  set(target, key, value) {
    if (typeof key === 'symbol' || key === '__proto__') refuse()
    const isThere = Object.hasOwn(target, key)
    const before = target[key]
    if (isThere && isWhatIsThere(value, before)) return true
    const { json, stored } = encode(value)
    // As in an object given to `JSON.stringify`: it is not there.
    if (json === undefined) return this.deleteProperty(target, key)

    const path = this.changes.pathOf(this)
    target[key] = stored
    this.note(isThere ? 'replace' : 'add', path, key, json, stored, before)
    return true
  }

  deleteProperty(target, key) {
    if (typeof key === 'symbol' || !Object.hasOwn(target, key)) return true
    const path = this.changes.pathOf(this)
    const before = target[key]
    delete target[key]
    this.note('remove', path, key, undefined, undefined, before)
    return true
  }
}

class ArrayDraft extends Draft {
  get(target, key) {
    if (key === TARGET) return target
    const value = target[key]
    if (isContainer(value)) return typeof key === 'string' ? this.changes.draftOf(value, this, Number(key)) : value
    if (typeof value === 'function' && Object.hasOwn(METHODS, key)) {
      return (...args) => METHODS[key](this, ...args)
    }
    return value
  }

  set(target, key, value) {
    if (key === 'length') {
      if (!(value <= target.length)) fail('an array cannot be made longer without values')
      this.splice(value, target.length - value, [])
      return true
    }
    if (typeof key === 'symbol' || !isIndex(key)) refuse()
    const at = Number(key)
    if (at > target.length) fail(`index ${key} is past the end of an array of ${target.length}`)
    if (at === target.length) {
      this.splice(at, 0, [value])
      return true
    }
    const before = target[at]
    if (isWhatIsThere(value, before)) return true
    const { json, stored } = encodeItem(value)
    const path = this.changes.pathOf(this)
    target[at] = stored
    this.note('replace', path, at, json, stored, before)
    return true
  }

  deleteProperty() {
    return fail('JSON has no arrays with holes: use splice() to remove an item')
  }

  /** Returns the removed items, which are not in the data any more. */
  splice(start, count, values) {
    const { target } = this
    const path = this.changes.pathOf(this)
    // First, because it can fail.
    const items = values.map(encodeItem)
    const removed = count > 0 ? target.splice(start, count) : []
    // From the last one, so that nothing moves that is removed next.
    for (let i = count - 1; i >= 0; i--) {
      this.note('remove', path, start + i, undefined, undefined, removed[i])
    }
    items.forEach(({ json, stored }, i) => {
      const at = start + i
      if (at === target.length) target.push(stored)
      else target.splice(at, 0, stored)
      this.note('add', path, at, json, stored, undefined)
    })
    return removed
  }

  /** Change the order, which is not worth to be noted in parts. */
  rearrange(change) {
    const { target, changes } = this
    const path = changes.pathOf(this)
    const before = [...target]
    change(target)
    const isRoot = path.length === 0
    if (isRoot) changes.isRewritten = changes.isReordered = true
    changes.operations.push({
      // To all others it is another array.
      op: 'replace',
      path: path.slice(0, -1),
      key: isRoot ? 0 : path.at(-1),
      json: JSON.stringify(target),
      stored: target,
      container: target,
      before,
      isOrder: true
    })
    return this.proxy
  }

  /** Call `visit` with each item and its index, until it returns true. */
  scan(visit) {
    const { target } = this
    const { length } = target
    for (let i = 0; i < length && i < target.length; i++) {
      if (visit(this.child(target[i], i), i)) return
    }
  }
}

const toInteger = value => Math.trunc(Number(value)) || 0

// Those that change the array, and those that would be slow with one call of
// `get` for each item.
const METHODS = {
  push(draft, ...values) {
    draft.splice(draft.target.length, 0, values)
    return draft.target.length
  },

  pop(draft) {
    const { length } = draft.target
    return length > 0 ? copy(draft.splice(length - 1, 1, [])[0]) : undefined
  },

  shift(draft) {
    return draft.target.length > 0 ? copy(draft.splice(0, 1, [])[0]) : undefined
  },

  unshift(draft, ...values) {
    draft.splice(0, 0, values)
    return draft.target.length
  },

  splice(draft, ...args) {
    const { length } = draft.target
    const from = toInteger(args[0])
    const start = from < 0 ? Math.max(length + from, 0) : Math.min(from, length)
    let count = length - start
    if (args.length === 0) count = 0
    else if (args.length > 1) count = Math.min(Math.max(toInteger(args[1]), 0), count)
    return copy(draft.splice(start, count, args.slice(2)))
  },

  sort: (draft, compare) => draft.rearrange(items => items.sort(compare)),
  reverse: draft => draft.rearrange(items => items.reverse()),

  forEach(draft, fn, self) {
    draft.scan((item, i) => void fn.call(self, item, i, draft.proxy))
  },

  map(draft, fn, self) {
    const results = []
    draft.scan((item, i) => void results.push(fn.call(self, item, i, draft.proxy)))
    return results
  },

  filter(draft, fn, self) {
    const results = []
    draft.scan((item, i) => {
      if (fn.call(self, item, i, draft.proxy)) results.push(item)
    })
    return results
  },

  find(draft, fn, self) {
    let found
    draft.scan((item, i) => {
      const isIt = fn.call(self, item, i, draft.proxy)
      if (isIt) found = item
      return isIt
    })
    return found
  },

  findIndex(draft, fn, self) {
    let found = -1
    draft.scan((item, i) => {
      const isIt = fn.call(self, item, i, draft.proxy)
      if (isIt) found = i
      return isIt
    })
    return found
  },

  some: (draft, fn, self) => METHODS.findIndex(draft, fn, self) >= 0,

  every: (draft, fn, self) => !METHODS.some(draft, (...args) => !fn.call(self, ...args))
}
