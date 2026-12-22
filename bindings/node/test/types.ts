// Compiled, never run: `npm run typecheck`.

import {
  type Adapter,
  DataFile,
  type Format,
  JSONFile,
  JSONFilePreset,
  JSONFileSyncPreset,
  Low,
  Memory,
  type SyncAdapter
} from 'rufdb'
import { TextFile, TextFileSync } from 'rufdb/node'

type Data = { posts: { title: string; views: number }[] }

const db = await JSONFilePreset<Data>('db.json', { posts: [] }, { durable: true })
await db.update(({ posts }) => posts.push({ title: 'Hello', views: 0 }))
const titles: string[] = db.data.posts.map(post => post.title)
const count: number = await db.transaction(async data => data.posts.length)

// @ts-expect-error `veiws` is not a field.
db.data.posts[0].veiws
// @ts-expect-error The default has to match the type.
await JSONFilePreset<Data>('db.json', { posts: 'none' })

const inferred: { n: number } = JSONFileSyncPreset('db.json', { n: 0 }).data
const settings = await JSONFilePreset('db.json', { theme: 'dark', size: 12 })
settings.data = { theme: 'light', size: 14 }
const untyped = await JSONFilePreset('db.json', { posts: [] })
// @ts-expect-error As in lowdb 7, `[]` alone is a `never[]`: pass the type.
untyped.data.posts.push('Hello')
new Low(new JSONFile<Data>('db.json'), { posts: [] }).data.posts.push({ title: 'Hello', views: 0 })

const sync = JSONFileSyncPreset('db.json', { n: 0 })
const next: number = sync.transaction(data => ++data.n)
sync.transaction(data => {
  data.n = next
})
// @ts-expect-error The transaction would end before the function does.
sync.transaction(async data => ++data.n)
// @ts-expect-error The same, when only some of what it returns is a promise.
sync.transaction(data => (data.n ? data.n : Promise.resolve(0)))

const memory: Low<number[]> = new Low(new Memory<number[]>(), [])
const text: Adapter<string> = new TextFile(new URL('file:///tmp/a.txt'))
const lines = new DataFile<string[]>('a.txt', { parse: s => s.split('\n'), stringify: a => a.join('\n') })

const items: string[] | null = await new DataFile('a.txt', { parse: s => s.split('\n'), stringify: a => a.join('\n') }).read()

// @ts-expect-error A text file cannot store a number.
const wide: Adapter<string | number> = new TextFile('a.txt')
// @ts-expect-error
const wideSync: SyncAdapter<string | number> = new TextFileSync('a.txt')
// @ts-expect-error
const wideFormat: Format<string | number> = { parse: s => s, stringify: (s: string) => s }

const custom: Adapter<number> = { read: async () => null, write: async () => {} }
await new Low(custom, 1).transaction(() => {})

export { count, inferred, items, lines, memory, text, titles, wide, wideFormat, wideSync }
