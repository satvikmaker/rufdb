// One interface over the databases, each used the way its README does.

import fs from 'node:fs'

import { JSONFilePreset, JSONFileSyncPreset } from 'lowdb7/node'
import { open } from 'lowdb8'
import { JSONFile, JSONFileSync, RufDB, RufDBSync } from 'rufdb-js'

const writeJSON = (file, data) => fs.writeFileSync(file, JSON.stringify(data, null, 2))

async function openRufdb(file, options) {
  const db = new RufDB(new JSONFile(file, options), {})
  await db.read()
  return db
}

export const databases = {
  rufdb: {
    extension: 'json',
    create: writeJSON,
    open: file => openRufdb(file)
  },
  'rufdb sync': {
    extension: 'json',
    isSync: true,
    create: writeJSON,
    open(file) {
      const db = new RufDBSync(new JSONFileSync(file), {})
      db.read()
      return db
    }
  },
  // Every update survives a power cut. The others do not offer that.
  'rufdb durable': {
    extension: 'json',
    create: writeJSON,
    open: file => openRufdb(file, { durable: true })
  },
  'lowdb 7': {
    extension: 'json',
    create: writeJSON,
    open: file => JSONFilePreset(file, {}),
    // It has no transactions. To read again right before the update is the best
    // that a program can do about other programs.
    async updateShared(db, fn) {
      await db.read()
      await db.update(fn)
    }
  },
  'lowdb 7 sync': {
    extension: 'json',
    isSync: true,
    create: writeJSON,
    open: file => JSONFileSyncPreset(file, {})
  },
  'lowdb 8': {
    extension: 'jsonl',
    isSync: true,
    create: (file, data) => fs.writeFileSync(file, `${JSON.stringify(data)}\n`),
    open: file => open(file, {})
  }
}
