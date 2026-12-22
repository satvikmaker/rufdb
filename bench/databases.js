// One interface over the three databases, using each the way its README does.

import { JSONFilePreset as openLowdb7 } from 'lowdb7/node'
import { open as openLowdb8 } from 'lowdb8'
import { JSONFilePreset as openRufdb } from 'rufdb'

export const databases = {
  rufdb: {
    extension: 'json',
    async open(file, data) {
      const db = await openRufdb(file, data)
      return { update: fn => db.update(fn), change: fn => db.transaction(fn) }
    }
  },
  'lowdb 7': {
    extension: 'json',
    async open(file, data) {
      const db = await openLowdb7(file, data)
      const update = fn => db.update(fn)
      // lowdb 7 has no transactions. Reading again right before the update is
      // the best that a program can do.
      const change = async fn => {
        await db.read()
        await update(fn)
      }
      return { update, change }
    }
  },
  'lowdb 8': {
    extension: 'jsonl',
    async open(file, data) {
      const db = openLowdb8(file, data)
      const update = async fn => void db.update(draft => void fn(draft))
      return { update, change: update }
    }
  }
}
